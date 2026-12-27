'use strict'

const { clipboard } = require('electron')
const { promisify } = require('node:util')
const { execFile } = require('node:child_process')
const { randomUUID } = require('node:crypto')
const path = require('node:path')
const http = require('node:http')
const fs = require('node:fs')
const { setTimeout: delay } = require('node:timers/promises')
const { Targets } = require('./targets')
const { capabilities } = require('./workspace-model')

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
const validId = id => typeof id === 'string' && /^[a-z0-9][a-z0-9_-]{0,39}$/.test(id)
const keyOf = ({ profile, workspace }) => workspace === 'default' ? profile : profile + '/' + workspace
const argsFor = host => [host.profile, '--workspace', host.workspace]
const inputDeadline = 900
const blank = profile => ({ profile, open: false, error: null, control: null, tabs: [], help: null, dialog: null })

// A workspace key identifies the catalog entry, not a particular lifetime of
// its web contents. Never carry control grants or older requests into a reopen.
function workspaceRecord(host) {
  return { host, generation: null, state: blank(keyOf(host)), revision: 0, timestamp: 0, blockedThrough: 0 }
}

function control(record, action, values) {
  const body = values && JSON.stringify(values)
  const headers = body ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) } : {}
  // Never send an unscoped write or capture. A workspace can be closed and
  // replaced at the very same socket path after the renderer's last update.
  if (action !== 'desktop/native') {
    if (!record.daemonGeneration || !Number.isSafeInteger(record.state.turn)) {
      throw new Error('Workspace unavailable')
    }
    headers['x-budeul-generation'] = record.daemonGeneration
    headers['x-budeul-turn'] = String(record.state.turn)
  }
  return new Promise((resolve, reject) => {
    const request = http.request({
      socketPath: path.join(record.host.run, 'control.sock'), path: '/v1/' + action,
      method: body ? 'POST' : 'GET', headers,
      timeout: body ? 15000 : action === 'desktop/preview' ? 1200 : 900
    }, response => {
      const data = []
      let size = 0
      const limit = action === 'desktop/preview' ? 2 * 1024 * 1024 : 4 * 1024 * 1024
      response.on('data', part => {
        if ((size += part.length) > limit) response.destroy(new Error('Invalid response'))
        else data.push(part)
      })
      response.on('error', reject)
      response.on('end', () => {
        try {
          if (response.statusCode === 204 && (action === 'desktop/quit' || action === 'desktop/preview')) {
            return resolve(null)
          }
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

async function closeWorkspace(record) {
  const socket = path.join(record.host.run, 'control.sock')
  const original = fs.lstatSync(socket, { bigint: true })
  await control(record, 'desktop/quit', {})
  // 204 means shutdown started. Wait for this attachment and its socket,
  // never a newly opened workspace reusing the same directory.
  const deadline = performance.now() + 15000
  for (;;) {
    const current = fs.lstatSync(socket, { bigint: true, throwIfNoEntry: false })
    if (!record.browser && (!current || current.ino !== original.ino || current.dev !== original.dev)) return { open: false }
    if (performance.now() >= deadline) throw new Error('Workspace unavailable')
    await delay(25)
  }
}

// Metadata and input authority travel over the protected control socket. No
// page pixels or user keystrokes pass through this polling loop.
class Profiles {
  constructor(events) {
    this.events = events
    this.selected = 'default'
    this.selection = 0
    this.records = new Map()
    this.live = new Set()
    this.pending = new Map()
  }

  async start() {
    this.timer = setInterval(() => this.discover(), 800)
    this.refresh = setInterval(() => {
      if (this.current?.state.control === 'human' && !this.interactive) this.events.update()
      for (const record of this.live) {
        if (record.state.profile === this.selected || performance.now() - record.timestamp > 450) {
          this.sync(record)
        }
      }
    }, 75)
    await this.open({ profile: 'default', workspace: 'default' })
  }

  discover() {
    if (this.stopping && !this.pending.size) return
    if (!this.discovering) this.discovering = this.readHosts().finally(() => { this.discovering = null })
    return this.discovering
  }

  async refreshCatalog() {
    // A scan started before create/open committed can miss the new entry.
    await this.discovering
    await this.discover()
  }

  async readHosts() {
    try {
      const hosts = await helper('hosts')
      const present = new Set()
      for (const host of hosts) {
        if (!validId(host.profile) || !validId(host.workspace)) continue
        const key = keyOf(host)
        present.add(key)
        if (this.stopping && !this.pending.has(key)) continue
        const existing = this.records.get(key)
        if (existing?.browser) continue
        if (!existing || existing.host.storage_id !== host.storage_id) this.records.set(key, workspaceRecord(host))
        else existing.host = host
        if (fs.existsSync(path.join(host.run, 'native.sock'))) this.attach(host)
      }
      // CLI and owner MCP can delete entries too. Never detach a live
      // workspace or a pending launch because of an incomplete scan.
      for (const [key, record] of this.records) {
        if (present.has(key) || record.browser || this.pending.has(key)) continue
        this.records.delete(key)
        if (this.selected === key) this.selected = 'default'
      }
      this.events.update()
    } catch {
      this.events.report('Cannot read this profile')
    }
  }

  attach(host) {
    const key = keyOf(host)
    const record = workspaceRecord(host)
    this.records.set(key, record)
    try {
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
        prepareFrame: this.events.prepareFrame,
        lost: last => {
          record.notice = last
            ? (host.public_search ? 'Open this workspace from the launcher with --tools.'
              : record.state.mcp_port ? 'Workspace stopped. Reopen with MCP options to share again.'
              : 'Workspace stopped. Reopen this workspace to continue.')
            : 'A tab stopped responding and was closed.'
          this.events.update()
        },
        key: (page, event, key) => this.events.key(page, event, key),
        close: () => {
          this.live.delete(record)
          record.revision++
          record.browser = null
          record.generation = null
          record.daemonGeneration = null
          record.state = blank(key)
          this.events.update()
        }
      })
      record.generation = randomUUID()
      this.live.add(record)
      this.sync(record)
    } catch {
      record.state.error = 'Cannot connect to the browser'
    }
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
      const { generation, ...state } = await control(record, 'desktop/native')
      if (revision !== record.revision || !record.browser) return
      // Pin the daemon's opaque identity for the whole CDP connection. The
      // shell sees only our independent, per-attachment generation.
      if (typeof generation !== 'string' || !/^[!-~]{1,256}$/.test(generation) ||
          (record.daemonGeneration && generation !== record.daemonGeneration) ||
          !Number.isSafeInteger(state.turn) || state.turn < 0) throw new Error('Workspace unavailable')
      record.daemonGeneration = generation
      record.timestamp = started
      record.state = { ...state, profile: keyOf(record.host), open: true, error: null }
    } catch {
      if (revision !== record.revision) return
      record.state = { ...blank(keyOf(record.host)), error: 'Connection interrupted' }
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
      const { profile: profileId, workspace, name, thread_id, agent_instance_id, public_search } = record.host
      return { ...row, profileId, workspace, name, thread_id, agent_instance_id, public_search,
        generation: record.generation, tabs, notice: record.notice }
    }).sort((a, b) => a.profile < b.profile ? -1 : a.profile > b.profile ? 1 : 0)
  }

  async open(host) {
    const id = keyOf(host)
    if (this.pending.has(id)) return this.pending.get(id)
    const opening = this.launch(host).finally(() => this.pending.delete(id))
    this.pending.set(id, opening)
    return opening
  }

  async launch(host) {
    // The daemon cannot become ready until we accept its first CDP exchange.
    const check = setInterval(() => this.discover(), 60)
    try {
      await helper('open', ...argsFor(host))
      await this.refreshCatalog()
      const record = this.records.get(keyOf(host))
      if (!record?.browser) throw new Error('Cannot connect to the browser')
      await this.sync(record)
      return record
    } finally { clearInterval(check) }
  }

  get current() { return this.records.get(this.selected) }
  get active() { return this.current?.state.tabs.find(t => t.active) }
  get currentPage() { return this.current?.browser?.pages.get(this.active?.target) }

  get interactive() {
    const record = this.current
    return !this.stopping && record?.state.control === 'human' && capabilities(record.host, record.state).canControl && !record.changing &&
      record.state.turn > record.blockedThrough && !!record.browser && !record.browser.socket.destroyed &&
      performance.now() - record.timestamp < inputDeadline
  }

  async overview(profileId) {
    if (!validId(profileId)) throw new Error('Invalid profile')
    // A previous incarnation can have the same tab id and document number.
    // Capture only active agent-owned pages, with the same limits as the CLI.
    const eligible = []
    for (const record of this.live) {
      if (record.host.profile !== profileId || !capabilities(record.host, record.state).visible) continue
      const tab = this.previewTab(record)
      if (tab) eligible.push({ record, tab, generation: record.generation, turn: record.state.turn })
      if (eligible.length === 12) break
    }
    const matches = ({ record, tab, generation, turn }) => {
      const active = this.previewTab(record)
      return active && record.generation === generation && record.state.turn === turn &&
        active.target === tab.target && active.document === tab.document && active.title === tab.title
    }
    for (let i = 0; i < eligible.length; i += 4) {
      await Promise.all(eligible.slice(i, i + 4).map(async item => {
        if (matches(item)) item.image = await control(item.record, 'desktop/preview').catch(() => null)
      }))
    }
    const verified = Object.create(null)
    // Another tile may have taken a long time. Recheck every visible result.
    for (const item of eligible) {
      const { record, tab, generation, image } = item
      if (!matches(item) || image?.id !== tab.id || typeof image.jpeg !== 'string') continue
      verified[record.state.profile] = { id: tab.id, title: tab.title, jpeg: image.jpeg, generation }
    }
    return verified
  }

  previewTab(record) {
    const { tabs, control, dialog, turn } = record.state
    if (this.stopping || !record.browser || record.browser.socket.destroyed || record.changing || control !== 'agent' || dialog ||
        !record.daemonGeneration || record.blockedThrough > turn) return
    const tab = tabs.find(t => t.active)
    const page = tab && record.browser.pages.get(tab.target)
    if (page && !page.wc.isDestroyed() && /^https?:\/\//i.test(tab.url)) return tab
  }

  async select(op, profile, name, generation) {
    const selection = ++this.selection
    if (op === 'create') {
      if (!validId(profile)) throw new Error('Invalid profile')
      await helper('create', profile)
      await this.refreshCatalog()
    } else if (op === 'createWorkspace') {
      // Creation targets the explicit group ID, independent of the current
      // selection and of which workspace happens to be first in the group.
      const owner = [...this.records.values()].find(r => r.host.profile === profile)
      if (!owner || !capabilities(owner.host, owner.state).canCreate) throw new Error('Workspace unavailable')
      const parent = owner.host.profile
      const label = typeof name === 'string' ? name.trim() : ''
      if (!label || [...label].length > 80 || /\p{Cc}/u.test(label)) throw new Error('Invalid workspace name')
      const workspace = 'ws-' + randomUUID()
      await helper('create-workspace', parent, workspace, '--name=' + label)
      await this.refreshCatalog()
      profile = keyOf({ profile: parent, workspace })
    }
    if (this.stopping || selection !== this.selection) return
    let record = this.records.get(profile)
    if (!record) throw new Error('Workspace unavailable')
    const allowed = capabilities(record.host, record.state)
    if (op === 'select') {
      if (!allowed.canSelect || !record.browser || generation !== record.generation) throw new Error('Workspace unavailable')
    } else if (!allowed.canReopen) throw new Error('Workspace unavailable')

    // Opening attaches a new record. Keep the previous selection until that
    // exact attachment is ready, even if another choice arrives meanwhile.
    if (!record.browser) record = await this.open(record.host)
    else {
      // A background workspace's cached control state is never a grant of input.
      await record.reading
      await this.sync(record)
    }
    if (this.stopping || selection !== this.selection) return
    if (record !== this.records.get(profile) || !record?.browser || record.browser.socket.destroyed ||
        !capabilities(record.host, record.state).canSelect) {
      throw new Error('Workspace unavailable')
    }
    this.selected = profile
    this.events.update()
  }

  async deletion(profile, kind, id, confirm) {
    const members = [...this.records.values()].filter(r => r.host.profile === profile)
    if (!validId(profile) || !members.length ||
        (confirm !== undefined && (typeof confirm !== 'string' || !/^[a-f0-9]{64}$/.test(confirm)))) {
      throw new Error('Invalid deletion request')
    }
    const busy = r => r.browser || r.state.open || r.state.error || this.pending.has(keyOf(r.host))
    const args = ['--json', '--profile', profile]
    if (kind === 'profile' && profile !== 'default' && id === undefined && !members.some(busy)) {
      args.push('profile', 'delete', profile)
    } else if (kind === 'closed' && id === undefined) {
      args.push('workspace', 'delete-closed')
    } else if (kind === 'workspace' && validId(id) && id !== 'default' &&
        members.some(r => r.host.workspace === id && !busy(r))) {
      args.push('workspace', 'delete', id)
    } else {
      throw new Error('Workspace unavailable')
    }
    if (confirm !== undefined) args.push('--confirm', confirm)
    const env = { ...process.env }
    for (const key of ['WORKSPACE', 'PROFILE', 'RUN_DIR', 'SOCKET', 'TCP', 'TOKEN_FILE']) {
      delete env['BUDEUL_BROWSER_' + key]
    }
    // Only fixed subcommands and validated IDs can reach the bundled CLI.
    try {
      const response = await runFile(path.join(binaryDir, 'budeul-browser'), args,
        { env, timeout: 60000, maxBuffer: 32 * 1024 * 1024 })
      return JSON.parse(response.stdout)
    } finally {
      await this.refreshCatalog()
    }
  }

  async perform({ op, profile, generation, turn, name, tab, document, target, url, id, accept, text, confirm }) {
    if (this.stopping || typeof profile !== 'string') throw new Error('Invalid profile')
    if (op === 'delete') return this.deletion(profile, target, id, confirm)
    if (op === 'overview') return this.overview(profile)
    if (['create', 'createWorkspace', 'select', 'open'].includes(op)) {
      return this.select(op, profile, name, generation)
    }
    const record = this.current
    if (!record || profile !== this.selected) throw new Error('Workspace unavailable')
    if (op === 'copy') {
      const home = process.env.BUDEUL_BROWSER_DESKTOP_HOME
      const prefix = home ? 'BUDEUL_BROWSER_DESKTOP_HOME=' + quote(home) + ' ' : ''
      clipboard.writeText(prefix + quote(path.join(binaryDir, 'budeul-browser')) +
        ' --profile ' + quote(record.host.profile) + ' --workspace ' + quote(record.host.workspace) + ' mcp')
      return
    }
    if (!record.browser || record.browser.socket.destroyed || record.changing || !record.state.open ||
        !record.daemonGeneration || generation !== record.generation || turn !== record.state.turn) {
      throw new Error('Workspace unavailable')
    }
    if (['take', 'release', 'quit'].includes(op)) {
      if (op !== 'quit' && !capabilities(record.host, record.state).canControl) throw new Error('Workspace unavailable')
      record.revision++
      record.changing = true
      this.events.update()
      try {
        if (op === 'quit') return await closeWorkspace(record)
        await control(record, 'control/' + op, { by: 'desktop' })
        return { ok: true }
      } finally {
        record.changing = false
        record.timestamp = 0
        await record.reading
        await this.sync(record)
      }
    }
    if (!this.interactive || !this.active || tab !== this.active.id || document !== this.active.document) {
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
    const selection = this.selection
    const result = await control(record, 'desktop/input', input)
    await this.sync(record)
    if (selection !== this.selection || record !== this.current || generation !== record.generation ||
        turn !== record.state.turn) throw new Error('the workspace no longer shows this tab')
    return result
  }

  async stop() {
    this.stopping = true
    clearInterval(this.timer)
    clearInterval(this.refresh)
    this.events.update()
    // Only application shutdown closes the whole daemon. Close Workspace
    // above uses the individual control socket, even for the built-in default.
    const ids = new Set([...this.pending.keys()].map(key => key.split('/')[0]))
    for (const record of this.live) ids.add(record.host.profile)
    if (this.pending.size) {
      // If quit races a just-spawned launcher, the profile lock may not even
      // exist yet. Let pending opens complete their native handshake without
      // showing the tabs. Reserve 15s of the app's 18s deadline for shutdown.
      let timer
      await Promise.race([
        Promise.allSettled(this.pending.values()),
        new Promise(resolve => { timer = setTimeout(resolve, 2000) })
      ])
      clearTimeout(timer)
    }
    await Promise.allSettled([...ids].map(id => helper('quit', id)))
    for (const record of this.live) record.browser.finish()
  }
}
module.exports = { Profiles }
