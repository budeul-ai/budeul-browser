'use strict'

const { clipboard } = require('electron')
const { promisify } = require('node:util')
const { execFile } = require('node:child_process')
const path = require('node:path')
const http = require('node:http')
const fs = require('node:fs')
const { Targets } = require('./targets')

const binaryDir = process.defaultApp ? path.resolve(__dirname, '../../../target/debug')
  : process.platform === 'darwin' ? path.join(process.resourcesPath, '../MacOS')
    : path.resolve(process.resourcesPath, '../..')
const runFile = promisify(execFile)
const helper = async (...args) => {
  const result = await runFile(path.join(binaryDir, 'budeul-browser-desktop'), args, {
    timeout: 60000, maxBuffer: 32 * 1024 * 1024
  }).catch(e => { throw new Error(e.stderr?.trim() || 'Browser operation failed') })
  return JSON.parse(result.stdout)
}
const quote = s => "'" + s.replaceAll("'", "'\\''") + "'"
const profileId = /^[a-z0-9][a-z0-9_-]{0,39}$/
const inputDeadline = 900
const blank = profile => ({ profile, open: false, error: null, control: null, tabs: [], help: null, dialog: null })

function control(host, action, values) {
  const body = values && JSON.stringify(values)
  return new Promise((resolve, reject) => {
    const request = http.request({
      socketPath: path.join(host.run, 'control.sock'), path: '/v1/' + action,
      method: body ? 'POST' : 'GET',
      headers: body ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) } : {},
      timeout: body ? 15000 : 900
    }, response => {
      const data = []
      let size = 0
      response.on('data', part => {
        if ((size += part.length) > 4 * 1024 * 1024) response.destroy(new Error('Invalid response'))
        else data.push(part)
      })
      response.on('error', reject)
      response.on('end', () => {
        try {
          const result = JSON.parse(Buffer.concat(data).toString())
          if (response.statusCode !== 200) throw new Error(result.error?.message || 'Workspace unavailable')
          resolve(result)
        } catch (e) { reject(e) }
      })
    })
    request.on('error', reject)
    request.on('timeout', () => request.destroy(new Error('Profile did not respond')))
    request.end(body)
  })
}

// Metadata and input authority travel over the protected control socket. No
// page pixels or user keystrokes pass through this polling loop.
class Profiles {
  constructor(events) {
    this.events = events
    this.selected = 'default'
    this.records = new Map()
    this.pending = new Map()
  }

  async start() {
    this.timer = setInterval(() => this.discover(), 800)
    this.refresh = setInterval(() => {
      if (this.current?.state.control === 'human' && !this.interactive) this.events.update()
      for (const record of this.records.values()) {
        if (record.browser && (record.host.profile === this.selected || performance.now() - record.timestamp > 450)) {
          this.sync(record)
        }
      }
    }, 75)
    await this.open('default')
  }

  async discover() {
    if (this.stopping || this.discovering) return
    this.discovering = true
    try {
      const hosts = await helper('hosts')
      if (this.stopping) return
      for (const host of hosts) {
        if (!this.records.has(host.profile)) {
          this.records.set(host.profile, { host, state: blank(host.profile), timestamp: 0, revision: 0 })
        }
        const record = this.records.get(host.profile)
        if (record.browser || !fs.existsSync(path.join(host.run, 'native.sock'))) continue
        record.host = host
        try {
          record.blockedThrough = 0
          record.notice = null
          record.browser = new Targets(host, {
            limit: Number(process.env.BUDEUL_BROWSER_TAB_LIMIT) || 8,
            changed: () => this.sync(record),
            human: () => record.state.control === 'human',
            // The daemon waits for this synchronous display update before
            // handing the tab back, including releases made by the CLI.
            blockInput: turn => {
              record.blockedThrough = Math.max(record.blockedThrough, turn)
              this.events.update()
            },
            capture: this.events.capture,
            lost: last => {
              record.notice = last
                ? (record.state.mcp_port ? 'Browser stopped. Reopen with MCP options to share again.'
                  : 'Browser stopped. Reopen this profile to continue.')
                : 'A tab stopped responding and was closed.'
              this.events.update()
            },
            key: (page, event, key) => this.events.key(page, event, key),
            close: () => {
              record.revision++
              record.browser = null
              record.state = blank(host.profile)
              this.events.update()
            }
          })
          this.sync(record)
        } catch {
          record.state.error = 'Cannot connect to the browser'
        }
      }
      this.events.update()
    } catch {
      this.events.report('Cannot read this profile')
    } finally { this.discovering = false }
  }

  async sync(record) {
    if (this.stopping || !record.browser || record.changing) return
    if (record.reading) { record.dirty = true; return record.reading }
    record.reading = this.read(record)
    try { await record.reading } finally {
      record.reading = null
      this.events.update()
      if (record.dirty) {
        record.dirty = false
        setImmediate(() => this.sync(record))
      }
    }
  }

  async read(record) {
    const revision = record.revision
    const started = performance.now()
    try {
      const state = await control(record.host, 'desktop/native')
      if (revision !== record.revision || !record.browser) return
      record.timestamp = started
      record.state = { ...state, profile: record.host.profile, open: true, error: null }
    } catch {
      if (revision !== record.revision) return
      record.state = { ...blank(record.host.profile), error: 'Connection interrupted' }
    }
  }

  rows() {
    return [...this.records.values()].map(record => {
      const row = record.state
      const tabs = row.tabs.map(({ target, ...tab }) => {
        const page = record.browser?.pages.get(target)
        const wc = page?.wc
        const start = !!page?.start && tab.url === 'about:blank'
        return {
          ...tab, start,
          url: start ? '' : tab.url,
          title: start ? '' : tab.title,
          loading: !!wc?.isLoadingMainFrame(),
          canGoBack: !!wc?.navigationHistory.canGoBack(),
          canGoForward: !!wc?.navigationHistory.canGoForward()
        }
      })
      return { ...row, tabs, notice: record.notice }
    }).sort((a, b) => a.profile < b.profile ? -1 : a.profile > b.profile ? 1 : 0)
  }

  async open(id) {
    if (this.pending.has(id)) return this.pending.get(id)
    const opening = this.launch(id).finally(() => this.pending.delete(id))
    this.pending.set(id, opening)
    return opening
  }

  async launch(id) {
    // The daemon cannot become ready until we accept its first CDP exchange.
    const check = setInterval(() => this.discover(), 60)
    try {
      await helper('open', id)
      await this.discover()
      const record = this.records.get(id)
      if (!record?.browser) throw new Error('Cannot connect to the browser')
      await this.sync(record)
    } finally { clearInterval(check) }
  }

  get current() { return this.records.get(this.selected) }
  get active() { return this.current?.state.tabs.find(t => t.active) }
  get currentPage() { return this.current?.browser?.pages.get(this.active?.target) }

  get interactive() {
    const record = this.current
    return !this.stopping && record?.state.control === 'human' && !record.changing &&
      record.state.turn > record.blockedThrough && !!record.browser && !record.browser.socket.destroyed &&
      performance.now() - record.timestamp < inputDeadline
  }

  async perform({ op, profile, tab, document, target, url, id, accept, text }) {
    if (this.stopping || !profileId.test(profile) || typeof profile !== 'string') throw new Error('Invalid profile')
    if (op === 'overview') return helper('overview')
    if (op === 'create') {
      await helper('create', profile)
      await this.discover()
    }
    if (['create', 'select', 'open'].includes(op)) {
      const record = this.records.get(profile)
      if (op === 'select' && !record) throw new Error('Unavailable')
      // A background profile's cached control state is never a grant of input.
      if (record?.browser) {
        await record.reading
        await this.sync(record)
      }
      this.selected = profile
      this.events.update()
      if (!record?.browser) await this.open(profile)
      return
    }
    const record = this.current
    if (!record || profile !== this.selected) throw new Error('Workspace unavailable')
    if (op === 'copy') {
      const home = process.env.BUDEUL_BROWSER_DESKTOP_HOME
      const prefix = home ? 'BUDEUL_BROWSER_DESKTOP_HOME=' + quote(home) + ' ' : ''
      clipboard.writeText(prefix + quote(path.join(binaryDir, 'budeul-browser')) + ' --profile ' + quote(profile) + ' mcp')
      return
    }
    if (!record.browser || record.changing) throw new Error('Workspace unavailable')
    if (['take', 'release', 'quit'].includes(op)) {
      record.revision++
      record.changing = true
      this.events.update()
      try { return await helper(op, profile) } finally {
        record.changing = false
        record.timestamp = 0
        await record.reading
        await this.sync(record)
      }
    }
    if (!this.interactive || tab !== this.active?.id || document !== this.active.document) {
      throw new Error('the workspace no longer shows this tab')
    }
    if (op === 'stop') {
      this.currentPage?.wc.stop()
      return
    }
    const input = { op, tab, document }
    switch (op) {
      case 'navigate': input.url = url; break
      case 'focus': case 'close': input.target = target; break
      case 'dialog': Object.assign(input, { id, accept, text }); break
      case 'new': case 'reload': case 'back': case 'forward': break
      default: throw new Error('Invalid workspace command')
    }
    const result = await control(record.host, 'desktop/input', input)
    await this.sync(record)
    return result
  }

  async stop() {
    this.stopping = true
    clearInterval(this.timer)
    clearInterval(this.refresh)
    this.events.update()
    const ids = new Set(this.pending.keys())
    for (const [id, record] of this.records) {
      if (record.browser) ids.add(id)
    }
    await Promise.allSettled([...ids].map(id => helper('quit', id)))
    for (const record of this.records.values()) record.browser?.finish()
  }
}
module.exports = { Profiles }
