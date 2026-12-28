'use strict'
// One private, NUL-delimited CDP transport per workspace. Only that
// workspace's web tabs are targets, even when other tabs share its login.
const { WebContentsView, session } = require('electron')
const fs = require('node:fs')
const net = require('node:net')
const path = require('node:path')
const { randomUUID } = require('node:crypto')

const pagePreferences = {
  sandbox: true, contextIsolation: true, nodeIntegration: false, webviewTag: false,
  webSecurity: true, devTools: false, navigateOnDragDrop: false,
  allowRunningInsecureContent: false, spellcheck: false
}
const isWeb = url => /^https?:\/\//i.test(url)
const allowed = url => isWeb(url) || url === 'about:blank'
const configuredSessions = new WeakSet()
const downloadOwners = new WeakMap()

// Chromium normally aligns pointer moves and wheels to a compositor tick.
// A background tab may receive no such tick for seconds. Scope the inspector's
// unbuffered input to this one command. We never start inspection, draw an
// overlay, request a DOM tree, or retry the input. The driver uses backend
// node IDs, so neither domain has to remain enabled between commands.
async function backgroundPointer(wc, send) {
  const d = wc.debugger
  await d.sendCommand('DOM.enable')
  try {
    await d.sendCommand('Overlay.enable')
    return await send()
  } finally {
    // The page can close or detach as a direct consequence of the event.
    if (!wc.isDestroyed()) await d.sendCommand('Overlay.disable').catch(() => {})
    if (!wc.isDestroyed()) await d.sendCommand('DOM.disable').catch(() => {})
  }
}

function privateDir(name) {
  fs.mkdirSync(name, { recursive: true, mode: 0o700 })
  const stat = fs.lstatSync(name)
  if (!stat.isDirectory() || stat.uid !== process.getuid() || (stat.mode & 0o077)) {
    throw new Error('Expected a private profile directory')
  }
  return name
}

function pageSession({ profile_data: profileData, public_search: visitor, storage_id: storageId }) {
  // Electron caches sessions by absolute path for the life of the app.
  // Recreating a profile with the same label must get a fresh cookie jar.
  if (storageId !== undefined && !/^[a-z0-9][a-z0-9_-]{0,39}$/.test(storageId)) {
    throw new Error('Invalid profile storage id')
  }
  const store = storageId ? 'native-profile-' + storageId : 'native-profile'
  const context = visitor
    ? session.fromPartition('visitor-' + randomUUID(), { cache: false })
    : session.fromPath(fs.realpathSync(privateDir(path.join(profileData, store))))
  if (!configuredSessions.has(context)) {
    configuredSessions.add(context)
    context.setPermissionRequestHandler((_page, _permission, respond) => respond(false))
    context.setPermissionCheckHandler(() => false)
    context.setDevicePermissionHandler(() => false)
    context.webRequest.onBeforeRequest((details, done) => {
      const main = details.resourceType === 'mainFrame'
      done({ cancel: main ? !allowed(details.url) : /^(file|devtools|chrome|javascript):/i.test(details.url) })
    })
    // Downloads are session-wide. A listener per workspace could cancel or
    // misroute another workspace's download. Never infer its owner from focus.
    context.on('will-download', (event, item, source) => {
      if (visitor) return event.preventDefault()
      const owner = downloadOwners.get(source)
      if (!owner || owner.closed || owner.context !== context) return event.preventDefault()
      owner.download(event, item, source)
    })
  }
  return context
}

class Targets {
  constructor(host, events) {
    this.events = events
    this.pages = new Map()
    this.pending = new Set()
    this.sessions = new Map()
    this.downloads = privateDir(path.join(host.data, 'downloads'))
    this.context = pageSession(host)
    const socket = this.socket = net.createConnection(path.join(host.run, 'native.sock'))
    socket.on('error', () => socket.destroy())
    socket.on('close', () => this.finish())
    socket.setEncoding('utf8')
    let input = ''
    socket.on('data', part => {
      input += part
      let end
      while ((end = input.indexOf('\0')) !== -1) {
        let command
        try { command = JSON.parse(input.slice(0, end)) } catch { return socket.destroy() }
        input = input.slice(end + 1)
        this.answer(command)
      }
      if (input.length > 32 * 1024 * 1024) socket.destroy()
    })
  }

  download(event, item, source) {
    const page = [...this.pages.values()].find(p => p.wc === source)
    if (!page || this.socket.destroyed) return event.preventDefault()
    const filename = path.basename(item.getFilename()).replace(/[\x00-\x1f]/g, '_').slice(0, 150)
    item.setSavePath(path.join(this.downloads, randomUUID() + '-' + filename))
    this.write({ method: 'Browser.downloadWillBegin', params: {
      frameId: page.target, guid: randomUUID(), url: item.getURL(), suggestedFilename: filename
    } })
  }

  write(message) {
    if (this.socket.destroyed || this.socket.writableEnded) return
    if (this.socket.writableLength > 64 * 1024 * 1024) return this.socket.destroy()
    this.socket.write(JSON.stringify(message) + '\0')
  }

  async answer({ id, sessionId, method, params = {} }) {
    try {
      const result = sessionId ? await this.pageCommand(sessionId, method, params)
        : await this.browserCommand(method, params)
      this.write({ id, sessionId, result: result ?? {} })
    } catch (error) {
      this.write({ id, sessionId, error: { code: -32000, message: error.message } })
    }
  }

  async browserCommand(method, params) {
    switch (method) {
      case 'Browser.getVersion': {
        const first = await this.newPage(true)
        return first.wc.debugger.sendCommand(method)
      }
      case 'Browser.getWindowForTarget': return { windowId: 1 }
      case 'Browser.setDownloadBehavior': return {}
      case 'Budeul.blockInput':
        if (!Number.isSafeInteger(params.turn) || params.turn < 1) throw new Error('Invalid control turn')
        this.events.blockInput(params.turn)
        return { blocked: params.turn }
      case 'Browser.close':
        await this.flush()
        setImmediate(() => this.finish())
        return {}
      case 'Target.setAutoAttach':
        this.attached = true
        for (const page of this.pages.values()) this.announce(page)
        return {}
      case 'Target.createTarget': {
        if (params.url !== 'about:blank') throw new Error('A new tab must start blank')
        const created = await this.newPage(this.events.human())
        return { targetId: created.target }
      }
      case 'Target.closeTarget':
      case 'Target.getTargetInfo': {
        const page = this.pages.get(params.targetId)
        if (!page) throw new Error('Tab closed')
        if (method === 'Target.closeTarget') {
          page.closing = true
          page.wc.close({ waitForBeforeUnload: false })
          return { success: true }
        }
        return { targetInfo: this.info(page) }
      }
      default: throw new Error('Unsupported browser command')
    }
  }

  info(page) {
    return { type: 'page', targetId: page.target, attached: true, openerId: page.opener,
      title: page.wc.getTitle(), url: page.wc.getURL() || 'about:blank' }
  }

  announce(page) {
    if (!this.attached || page.announced || this.closed) return
    page.announced = true
    this.write({ method: 'Target.attachedToTarget', params: {
      sessionId: page.id, targetInfo: this.info(page), waitingForDebugger: !!page.opener
    } })
  }

  async pageCommand(id, method, params) {
    const page = this.sessions.get(id)
    if (!page || page.wc.isDestroyed()) throw new Error('No session with given id')
    if (method === 'Page.navigate') {
      if (!allowed(params.url)) throw new Error('Unsupported navigation')
      page.start = false
    }
    if (method === 'Page.bringToFront') {
      // Tab selection is local to the driver. Never ask the window manager
      // to activate the host window on behalf of a background agent.
      this.events.changed()
      return {}
    }
    if (method === 'Budeul.capturePluginLayout') {
      if (page.id !== id) throw new Error('Expected a top-level session')
      // An offscreen panel can still be sliding into place after the input
      // timer expires. Keep the surface alive only while the plugin reads it.
      if (!this.closed && !page.closing && !page.failed && !this.events.human() && isWeb(page.wc.getURL())) {
        this.events.prepareFrame(page)
      }
      return page.wc.debugger.sendCommand('DOMSnapshot.captureSnapshot', params)
    }
    if (method === 'Page.captureScreenshot' &&
        params.format === 'jpeg' && page.id === id && this.events.capture) {
      return this.events.capture(page, params)
    }
    const send = () => page.wc.debugger.sendCommand(method, params, page.id === id ? undefined : id)
    if (method.startsWith('Input.')) {
      page.captureEpoch++
      if (this.events.prepareFrame(page) && method === 'Input.dispatchMouseEvent' &&
          (params.type === 'mouseMoved' || params.type === 'mouseWheel')) {
        return backgroundPointer(page.wc, send)
      }
    }
    return send()
  }

  atLimit() {
    return this.closed || this.pages.size + this.pending.size >= this.events.limit
  }

  create(start, opener, popup) {
    if (this.atLimit()) throw new Error('Tab limit reached')
    // A popup already has a renderer and opener. Adopting it preserves POST
    // navigation and postMessage without opening a second top-level window.
    const view = new WebContentsView({ ...(popup?.webContents ? { webContents: popup.webContents } : {}), webPreferences: {
      ...popup?.webPreferences, ...pagePreferences, session: this.context
    } })
    const wc = view.webContents
    // In the pinned Electron runtime the default modal handler answers
    // independently of CDP. Only the daemon may answer a page dialog.
    wc.removeAllListeners('-run-dialog')
    const page = { id: randomUUID(), view, wc, start, opener, announced: false, captureEpoch: 0 }
    // Reserve the slot before a popup can open another popup. Attaching the
    // debugger and reading the target id are asynchronous.
    this.pending.add(page)
    view.setBounds({ x: 0, y: 0, width: 1280, height: 800 })
    wc.on('will-navigate', (event, url) => { if (!allowed(url)) event.preventDefault() })
    wc.on('will-attach-webview', event => event.preventDefault())
    wc.on('before-input-event', (event, key) => this.events.key(page, event, key))
    wc.setWindowOpenHandler(({ url }) => {
      if (this.atLimit() || !allowed(url || 'about:blank')) {
        return { action: 'deny' }
      }
      return { action: 'allow', createWindow: options => {
        const child = this.create(false, page.target, options)
        this.attach(child).catch(() => { if (!child.wc.isDestroyed()) child.wc.close() })
        return child.wc
      } }
    })
    wc.on('did-start-navigation', (_e, _url, _inPage, main) => {
      if (main) page.captureEpoch++
      if (main && page.target) page.start = false
    })
    wc.on('did-navigate', (_event, url) => {
      if (isWeb(url) && !this.closed && !this.events.human()) this.events.prepareFrame(page)
    })
    for (const name of ['did-start-loading', 'did-stop-loading', 'did-navigate', 'page-title-updated']) {
      wc.on(name, () => this.events.changed())
    }
    page.lost = () => {
      if (this.closed || wc.isDestroyed() || page.failed || page.closing) return
      page.failed = true
      this.events.lost(this.pending.size + this.pages.size === 1)
      wc.close()
    }
    wc.on('render-process-gone', page.lost)
    wc.on('destroyed', () => {
      downloadOwners.delete(wc)
      this.pending.delete(page)
      if (!page.target) return
      this.pages.delete(page.target)
      for (const [id, owner] of this.sessions) if (owner === page) this.sessions.delete(id)
      if (!this.closed && page.announced) {
        this.write({ method: 'Target.detachedFromTarget', params: { sessionId: page.id, targetId: page.target } })
      }
      this.events.changed()
    })
    return page
  }

  async newPage(start) {
    const page = this.create(start)
    try {
      await page.wc.loadURL('about:blank')
      return await this.attach(page)
    } catch (e) {
      if (!page.wc.isDestroyed()) page.wc.close()
      throw e
    }
  }

  async attach(page) {
    const d = page.wc.debugger
    d.attach('1.3')
    await require('./prompt')(d)
    const { targetInfo } = await d.sendCommand('Target.getTargetInfo')
    if (this.closed || page.wc.isDestroyed()) throw new Error('Session ended')
    page.target = targetInfo.targetId
    this.pending.delete(page)
    this.pages.set(page.target, page)
    downloadOwners.set(page.wc, this)
    this.sessions.set(page.id, page)
    d.on('message', (_, method, params, sub) => {
      if (this.closed || !page.announced) return
      if (method === 'Target.attachedToTarget') this.sessions.set(params.sessionId, page)
      if (method === 'Target.detachedFromTarget') this.sessions.delete(params.sessionId)
      this.write({ sessionId: sub || page.id, method, params })
      if (method === 'Page.javascriptDialogOpening' || method === 'Page.javascriptDialogClosed') {
        this.events.changed()
      }
    })
    d.on('detach', (_, reason) => {
      if (reason !== 'target closed') page.lost()
    })
    this.announce(page)
    this.events.changed()
    return page
  }

  async flush() {
    this.context.flushStorageData()
    await this.context.cookies.flushStore()
  }

  finish() {
    if (this.closed) return
    this.closed = true
    this.events.close()
    for (const { wc } of this.pending) if (!wc.isDestroyed()) wc.close()
    this.pending.clear()
    for (const { wc } of this.pages.values()) if (!wc.isDestroyed()) wc.close()
    this.pages.clear()
    this.sessions.clear()
    this.socket.end()
  }
}

module.exports = { Targets, privateDir, pagePreferences }
