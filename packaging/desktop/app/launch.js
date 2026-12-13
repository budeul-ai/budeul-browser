'use strict'

// The OS opens the app bundle with no switches. A CLI/MCP host opts out
// of activation explicitly. Only isolated tests may suppress the window.
function launchMode(args) {
  if (args.includes('--qa-hidden')) return 'hidden'
  return args.includes('--background') ? 'background' : 'interactive'
}

function windowSystem(platform, ozone, env) {
  if (platform !== 'linux') return platform
  if (ozone === 'x11' || ozone === 'wayland') return ozone
  return env.XDG_SESSION_TYPE === 'wayland' || env.WAYLAND_DISPLAY ? 'wayland' : 'x11'
}

// Minimizing after showInactive can briefly cover the user's foreground
// window. Publish the initial state before the first map, once per process.
function requestMinimized(window) {
  const xid = window.getNativeWindowHandle().readUInt32LE()
  const script = require('node:path').join(__dirname, 'x11-start.py')
  const result = require('node:child_process').spawnSync('/usr/bin/python3',
    ['-I', '-B', script, String(xid)], { stdio: 'ignore', timeout: 1500 })
  return result.status === 0
}

function presentation(app, mode, system, minimizeOnMap = requestMinimized) {
  let window
  let requested = mode === 'interactive'
  let lowered = false

  function normalLevel() {
    if (!lowered || window.isDestroyed()) return
    lowered = false
    window.setAlwaysOnTop(false)
  }

  function show() {
    if (mode === 'hidden') return
    requested = true
    if (!window || window.isDestroyed()) return
    normalLevel()
    if (window.isMinimized()) window.restore()
    else if (system === 'wayland' && window.isVisible() && !window.isFocused()) {
      // A compositor can ignore focus() on a mapped but covered surface.
      // Only an explicit user launch may remap the same window.
      window.hide()
    }
    window.show()
    window.focus()
  }

  function ready(created) {
    if (window || mode === 'hidden') return
    if (system === 'darwin') app.setActivationPolicy('regular')
    window = created
    if (requested) return show()
    // Mapping a Wayland surface can take focus even with showInactive().
    // Keep the browser and its tabs live until the first user launch.
    if (system === 'wayland') return
    if (system === 'x11' && !minimizeOnMap(window)) return
    if (system === 'darwin') {
      // On macOS showInactive orders to the front of the window's level.
      // Set a level *below* ordinary windows before the very first paint.
      window.setAlwaysOnTop(true, 'normal', -1)
      lowered = true
      window.once('focus', normalLevel)
    }
    window.showInactive()
  }

  function activate() {
    // The initial macOS activation may precede the local renderer. It is
    // not a request to promote a background launch.
    if (window) show()
  }

  function secondInstance(intent) {
    // A repeat agent launch must not touch minimized, closed or visible windows.
    if (intent?.show === true) show()
  }

  return { ready, show, activate, secondInstance }
}

module.exports = { launchMode, windowSystem, presentation }
