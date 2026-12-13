'use strict'

const { app, BrowserWindow, WebContentsView, Menu, Tray, ipcMain, nativeImage } = require('electron')
const path = require('node:path')
const fs = require('node:fs')
const { pathToFileURL } = require('node:url')
const { Profiles } = require('./profiles')
const { privateDir, pagePreferences } = require('./targets')

const mac = process.platform === 'darwin'
const quiet = process.argv.includes('--background')
let requested = !quiet && process.argv.includes('--show')
let wantsStatus = mac && !quiet
let presented = false
let tray
const root = process.env.BUDEUL_BROWSER_DESKTOP_HOME || (mac
  ? path.join(app.getPath('home'), 'Library/Application Support/Budeul Browser')
  : path.join(process.env.XDG_DATA_HOME || path.join(app.getPath('home'), '.local/share'), 'budeul-browser'))
if (!path.isAbsolute(root)) throw new Error('Expected an absolute desktop profile root')
process.env.BUDEUL_BROWSER_DESKTOP_HOME = privateDir(root)
// Electron's sandboxed network service needs the profile directories below
// sessionData. Resolve /tmp and /var symlinks before giving Chromium the root.
const storage = fs.realpathSync(root)
app.setPath('userData', storage)
app.setPath('sessionData', storage)
app.setName('budeul Browser')
app.enableSandbox()
if (!mac) {
  app.setDesktopName('ai.budeul.Browser.desktop')
  app.commandLine.appendSwitch('class', 'ai.budeul.Browser')
}
const html = path.join(__dirname, 'index.html')
const localURL = pathToFileURL(html).href
const shieldFile = path.join(__dirname, 'shield.html')
const shieldURL = pathToFileURL(shieldFile).href
const assets = process.defaultApp ? path.dirname(__dirname) : __dirname
let window, profiles, shield, labels, ko, mounted, layout, lastState
let ready = false
let locked = true
let showingAgent = false
let stopping = false
let exiting = false
let error = null
let focusRevision = 0
let revealSequence = 0
let waitingForCover

function show() {
  requested = true
  if (!ready || stopping || !window || window.isDestroyed()) return
  if (mac && !presented) {
    app.setActivationPolicy('regular')
    tray?.destroy()
    tray = undefined
  }
  presented = true
  if (window.isMinimized()) window.restore()
  window.show()
  window.focus()
}

// A normal macOS launch starts as a menu bar app. An unattended launch
// does not create even a status item. Neither mode activates a window.
function statusItem() {
  if (!wantsStatus || presented || tray || stopping) return
  const icon = nativeImage.createFromPath(path.join(process.resourcesPath, 'status.png'))
  tray = new Tray(icon)
  if (icon.isEmpty()) tray.setTitle('budeul')
  tray.setToolTip('budeul Browser')
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: labels['Show Browser Window'] || 'Show Browser Window', click: show },
    { type: 'separator' },
    { role: 'quit' }
  ]))
}

function shortcut(key) {
  if (!ready || stopping) return
  if (['search', 'location', 'new', 'overview'].includes(key)) {
    // A previously queued page focus (e.g. Esc followed by Ctrl+L) must
    // never redirect the address being typed into a website.
    focusRevision++
    window.webContents.focus()
  }
  window.webContents.send('shortcut', key, focusRevision)
}

function key(page, event, key, shell = false) {
  if (page && (locked || page !== mounted || !profiles.interactive)) {
    // Native input is consumed by the overlay. CDP-driven keys belong to
    // the daemon and must not invoke an application shortcut.
    return
  }
  // macOS supplies the native Window menu accelerator. Linux has no menu.
  if (!mac && key.code === 'F11' && !key.alt && !key.meta && !key.control && !key.shift) {
    event.preventDefault()
    if (key.type === 'keyDown' && !key.isAutoRepeat && ready && !stopping) {
      window.setFullScreen(!window.isFullScreen())
    }
    return
  }
  const primary = mac ? key.meta && !key.control : key.control && !key.meta
  let action
  if (primary && !key.alt) {
    if (key.shift) action = { KeyS: 'sidebar', KeyA: 'search' }[key.code]
    else action = { Digit1: 'overview', KeyL: 'location', KeyW: 'close', KeyT: 'new', KeyR: 'reload',
      BracketLeft: 'back', BracketRight: 'forward' }[key.code]
  }
  if (key.control && !key.alt && !key.meta && key.code === 'Tab') action = key.shift ? 'prevTab' : 'nextTab'
  if (key.alt && !key.meta && !key.control && !key.shift) {
    // macOS text services can mark ordinary Latin text as Option-modified.
    // Let the native menu distinguish its Option+S accelerator from text.
    action = { KeyS: mac ? undefined : 'nextProfile', ArrowLeft: 'back', ArrowRight: 'forward' }[key.code]
  }
  // Linux can deliver DOM input before an earlier IPC message. Send only
  // the four chrome shortcuts through the shell's native keyboard queue,
  // ahead of any typing or Escape. Never forward page text or IME events.
  if (!mac && ['location', 'new', 'overview', 'search'].includes(action)) {
    const pressed = key.type === 'keyDown' && !key.isAutoRepeat
    if (shell) {
      if (pressed) focusRevision++
      return
    }
    event.preventDefault()
    if (pressed && ready && !stopping) {
      const contents = window.webContents
      contents.focus()
      contents.sendInputEvent({
        type: 'keyDown', keyCode: key.code.slice(-1),
        modifiers: key.shift ? ['control', 'shift'] : ['control']
      })
    }
    return
  }
  if (mac && !page && key.code === 'Escape' && !key.isComposing && !key.control && !key.meta && !key.alt) {
    action = 'escape'
  }
  if (action) {
    event.preventDefault()
    if (key.type === 'keyDown' && !key.isAutoRepeat) shortcut(action)
  }
}

function menus() {
  const t = name => labels[name] || name
  const actions = [
    ['Open Location…', 'CmdOrCtrl+L', 'location'], ['New Tab', 'CmdOrCtrl+T', 'new'],
    ['Close Tab', 'CmdOrCtrl+W', 'close'], ['Reload', 'CmdOrCtrl+R', 'reload'],
    ['Back', mac ? 'Command+[' : 'Alt+Left', 'back'], ['Forward', mac ? 'Command+]' : 'Alt+Right', 'forward'],
    ['Show Workspaces', 'CmdOrCtrl+1', 'overview'], ['Next Open Profile', 'Alt+S', 'nextProfile'],
    ['Toggle Sidebar', 'CmdOrCtrl+Shift+S', 'sidebar'], ['Search tabs', 'CmdOrCtrl+Shift+A', 'search']
  ]
  const items = [
    ...(mac ? [{ role: 'appMenu' }] : []),
    { role: 'editMenu' },
    { label: t('Browser'), submenu: actions.map(([name, accelerator, action]) =>
      ({ label: t(name), accelerator, click: () => shortcut(action) })) },
    { label: t('Window'), role: 'windowMenu', submenu: [
      { role: 'minimize' }, { role: 'zoom' }, { role: 'togglefullscreen' },
      { label: t('Close Window'), accelerator: 'CmdOrCtrl+Shift+W', click: () => window.close() },
      { type: 'separator' }, { label: t('Show Browser Window'), click: show }
    ] }
  ]
  // A hidden Linux menu would consume Alt when switching between profiles.
  Menu.setApplicationMenu(mac ? Menu.buildFromTemplate(items) : null)
}

// A detached view can wait five seconds for the next compositor frame before
// acknowledging mouseMoved. Give only a working page a surface outside the
// viewport. Never focus it or change which workspace is displayed.
function attachBackground(page) {
  const root = window.contentView
  if (!root.children.includes(page.view)) {
    const { width, height } = page.view.getBounds()
    page.view.setBounds({ x: -width, y: 0, width, height })
    root.addChildView(page.view, 0)
  }
}

function detachBackground(page) {
  if (mounted === page || page.captures || page.frameTimer || window.isDestroyed()) return
  const root = window.contentView
  if (root.children.includes(page.view)) root.removeChildView(page.view)
}

function prepareFrame(page) {
  if (stopping || window.isDestroyed() || page.wc.isDestroyed()) return
  if (mounted === page && !waitingForCover && window.isVisible() && !window.isMinimized() && window.isFocused()) return
  attachBackground(page)
  page.wc.setBackgroundThrottling(false)
  // Cover a burst of input and the resulting page update, then let idle
  // background tabs sleep again. Do not keep an interval per workspace.
  clearTimeout(page.frameTimer)
  page.frameTimer = setTimeout(() => {
    page.frameTimer = null
    if (!page.wc.isDestroyed()) page.wc.setBackgroundThrottling(true)
    detachBackground(page)
  }, 750)
  return true
}

// Explicit Linux captures share the surface, never the input or focus.
async function capture(page, params) {
  if (mounted === page && !waitingForCover) return page.wc.debugger.sendCommand('Page.captureScreenshot', params)
  attachBackground(page)
  page.captures = (page.captures || 0) + 1
  try {
    const image = await page.wc.capturePage(undefined, { stayHidden: true, stayAwake: false })
    if (image.isEmpty()) throw new Error('No page picture')
    return { data: image.toJPEG(params.quality).toString('base64') }
  } finally {
    page.captures--
    detachBackground(page)
  }
}

// The app and the input shield are separate renderers. A slow shield must
// never paint its cover on top of a page that has already appeared.
function cancelReveal() {
  clearTimeout(waitingForCover?.timer)
  waitingForCover = null
  if (!shield.webContents.isDestroyed()) shield.webContents.send('workspace-fade', 'cancel')
}

function waitForCover(page) {
  const id = ++revealSequence
  const timer = setTimeout(() => {
    if (waitingForCover?.id !== id) return
    cancelReveal()
    display()
  }, 1000)
  waitingForCover = { id, timer, page, document: layout.document, turn: layout.turn }
  return id
}

// Only the selected page is in the viewport. The trusted local renderer supplies
// geometry, never a WebContents id. A reopened workspace may reuse tab and
// document numbers, so bounds must match the live attachment as well.
function display() {
  if (!window || window.isDestroyed() || !shield) return
  const active = profiles.active
  const page = profiles.currentPage
  const currentTurn = layout?.turn === profiles.current?.state.turn
  // A handoff of the same document must not tear down its native surface.
  // Until the new layout arrives, keep the shield in front and focus outside.
  const visible = ready && !stopping && layout?.visible && active && page && !page.wc.isDestroyed() &&
    layout.profile === profiles.selected && layout.generation === profiles.current.generation &&
    (currentTurn || mounted === page) &&
    layout.tab === active.id && layout.document === active.document &&
    !profiles.current.state.dialog && !(page.start && active.url === 'about:blank')
  const root = window.contentView
  const next = visible ? page : null
  const changed = mounted !== next
  const blocked = !visible || !currentTurn || !profiles.interactive
  const reveal = layout?.fade === true && changed && visible && currentTurn && blocked
  if (layout) layout.fade = false
  // Paused and help-requested tabs also block input. Only the agent owns
  // the edge highlight, and the shield never needs any page or profile data.
  const agent = Boolean(visible && profiles.current.state.control === 'agent')
  if (changed || (waitingForCover && (!agent || !currentTurn || layout.turn !== waitingForCover.turn ||
      layout.document !== waitingForCover.document))) cancelReveal()
  if (agent !== showingAgent) {
    showingAgent = agent
    shield.webContents.send('agent-control', agent)
  }
  if (changed) {
    if (root.children.includes(shield)) root.removeChildView(shield)
    if (mounted && root.children.includes(mounted.view)) root.removeChildView(mounted.view)
    mounted = next
  }
  if (mounted) {
    const coverId = reveal && agent && window.isVisible() ? waitForCover(mounted) : null
    const [w, h] = window.getContentSize()
    const { x, y, width, height } = layout
    const rect = { x, y, width: Math.max(0, Math.min(w - x, width)), height: Math.max(0, Math.min(h - y, height)) }
    const surface = waitingForCover ? { ...rect, x: -rect.width } : rect
    const prior = mounted.view.getBounds()
    if (changed || Object.keys(surface).some(k => surface[k] !== prior[k])) mounted.view.setBounds(surface)
    if (changed) root.addChildView(mounted.view)
    const previousShield = shield.getBounds()
    if (changed || Object.keys(rect).some(k => rect[k] !== previousShield[k])) shield.setBounds(rect)
    if (blocked) {
      if (!root.children.includes(shield)) root.addChildView(shield)
      if (coverId) shield.webContents.send('workspace-fade', 'reveal', coverId)
      // Replacing or hiding a view on Linux can leave no focused contents.
      // Keep shortcuts available even when the old view has already blurred.
      if (window.isFocused() && !window.webContents.isFocused()) window.webContents.focus()
    } else {
      if (root.children.includes(shield)) root.removeChildView(shield)
      if (layout.focus && layout.revision === focusRevision && window.isFocused()) {
        const page = mounted
        const revision = focusRevision
        page.wc.focus()
        if (!mac) setImmediate(() => {
          if (focusRevision === revision && mounted === page && !locked && window.isFocused() &&
              !page.wc.isDestroyed() && !page.wc.isFocused()) {
            page.wc.focus()
          }
        })
      }
    }
    layout.focus = false
  }
  // In particular, an HTML confirm/prompt replaces the focused native view.
  // Focus its local UI so Escape/Enter work before the first mouse click.
  if (changed && !mounted && window.isFocused() && !window.webContents.isFocused()) window.webContents.focus()
  locked = blocked
}

function update() {
  if (!profiles || !ready || stopping || window.isDestroyed()) return
  display()
  const state = { platform: process.platform, ko, labels, selected: profiles.selected, profiles: profiles.rows(), error }
  const serialized = JSON.stringify(state)
  if (serialized !== lastState) {
    lastState = serialized
    window.webContents.send('state', state)
  }
}

function report(message) {
  error = labels[message] || message
  update()
}

function trusted(event) {
  return !stopping && !window.isDestroyed() && event.sender === window.webContents &&
    event.senderFrame === window.webContents.mainFrame && event.senderFrame.url === localURL
}

function chromeIPC() {
  ipcMain.handle('surface-covered', (event, id) => {
    const request = waitingForCover
    if (stopping || !request || request.id !== id || event.sender !== shield.webContents ||
        event.senderFrame !== shield.webContents.mainFrame || event.senderFrame.url !== shieldURL) return false
    clearTimeout(request.timer)
    waitingForCover = null
    // Revalidate the live selection and control grant before changing bounds.
    display()
    return mounted === request.page && showingAgent && locked &&
      request.document === profiles.active?.document && request.turn === profiles.current?.state.turn
  })
  ipcMain.on('ready', event => {
    if (!trusted(event)) return
    focusRevision = 0
    lastState = null
    ready = true
    update()
    if (requested && !presented) show()
    else statusItem()
  })
  ipcMain.on('layout', (event, rect) => {
    if (!trusted(event) || !rect) return
    const current = profiles.current
    if (!current || rect.profile !== profiles.selected || rect.generation !== current.generation ||
        rect.turn !== current.state.turn) return
    if (![rect.x, rect.y, rect.width, rect.height].every(v => Number.isFinite(v) && v >= 0 && v < 65536)) return
    layout = { ...rect, x: Math.round(rect.x), y: Math.round(rect.y),
      width: Math.round(rect.width), height: Math.round(rect.height) }
    display()
  })
  ipcMain.handle('perform', async (event, command) => {
    if (!trusted(event)) throw new Error('Invalid sender')
    error = null
    return profiles.perform(command)
  })
}

async function start() {
  ko = app.getLocale().toLowerCase().startsWith('ko') || /^ko\b/i.test(process.env.LANGUAGE || '')
  labels = ko ? JSON.parse(fs.readFileSync(path.join(assets, 'ko.json'), 'utf8')) : {}
  window = new BrowserWindow({
    width: 1180, height: 832, minWidth: 780, minHeight: 520,
    title: 'budeul Browser — Workspaces', show: false, autoHideMenuBar: !mac,
    backgroundColor: '#f4f8f6',
    webPreferences: { ...pagePreferences, preload: path.join(__dirname, 'preload.js') }
  })
  profiles = new Profiles({ key, update, report, capture, prepareFrame })
  const shell = window.webContents
  shell.setWindowOpenHandler(() => ({ action: 'deny' }))
  shell.on('will-navigate', e => e.preventDefault())
  shell.on('before-input-event', (e, input) => key(null, e, input, true))
  shell.on('render-process-gone', () => app.quit())
  shell.on('did-start-loading', () => { ready = false; layout = null; display() })
  for (const event of ['enter-full-screen', 'leave-full-screen']) window.on(event, () => {
    if (waitingForCover) { cancelReveal(); display() }
    if (ready && !stopping && !shell.isDestroyed()) shell.send('window-fullscreen')
    if (ready && !stopping && mounted && locked) shield.webContents.send('workspace-fade', 'fullscreen')
  })
  window.on('blur', () => {
    if (ready && !stopping && !shell.isDestroyed()) shell.send('window-blur')
    if (ready && !stopping && mounted && locked) { cancelReveal(); display() }
  })
  window.on('focus', display)
  window.on('close', e => {
    if (exiting) return
    e.preventDefault()
    if (mac) window.hide()
    else app.quit()
  })
  shield = new WebContentsView({
    webPreferences: { ...pagePreferences, preload: path.join(__dirname, 'shield-preload.js') }
  })
  shield.setBackgroundColor('#00000000')
  shield.webContents.on('before-input-event', (e, input) => key(null, e, input))
  chromeIPC()
  menus()
  await shield.webContents.loadFile(shieldFile)
  await window.loadFile(html)
  await profiles.start().catch(e => report(e.message))
}

// Once a user has opened the window, the Dock can reopen it after Close.
// Initial activation and duplicate background launches are not show requests.
app.on('activate', () => {
  if (presented && !stopping && !window.isDestroyed() && !window.isVisible()) show()
})
app.on('before-quit', event => {
  if (exiting) return
  event.preventDefault()
  if (stopping) return
  stopping = true
  tray?.destroy()
  tray = undefined
  display()
  const finish = () => {
    exiting = true
    if (shield && !shield.webContents.isDestroyed()) shield.webContents.close()
    app.exit()
  }
  const timeout = setTimeout(finish, 18000)
  Promise.resolve(profiles?.stop()).finally(() => { clearTimeout(timeout); finish() })
})
process.on('SIGTERM', () => app.quit())
if (!app.requestSingleInstanceLock({ show: requested, status: wantsStatus })) app.exit()
else {
  app.on('second-instance', (_event, _argv, _cwd, intent) => {
    if (intent?.show === true) show()
    else if (mac && intent?.status === true) {
      wantsStatus = true
      if (ready) statusItem()
    }
  })
  app.whenReady().then(start).catch(e => {
    console.error('Desktop startup failed:', e.message)
    app.quit()
  })
}
