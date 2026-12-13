'use strict'
const { test } = require('node:test')
const assert = require('node:assert/strict')
const { EventEmitter } = require('node:events')
const { launchMode, windowSystem, presentation } = require('../../packaging/desktop/app/launch')

function desktop(system, args = [], supportsMinimize = true) {
  const events = []
  const window = Object.assign(new EventEmitter(), {
    visible: false, minimized: false, focused: false, destroyed: false,
    isVisible() { return this.visible },
    isMinimized() { return this.minimized },
    isFocused() { return this.focused },
    isDestroyed() { return this.destroyed },
    setAlwaysOnTop(...args) { events.push(['level', ...args]) },
    showInactive() { events.push('inactive'); this.visible = true },
    restore() { events.push('restore'); this.minimized = false },
    show() { events.push('show'); this.visible = true },
    hide() { events.push('hide'); this.visible = false },
    focus() { events.push('focus'); this.focused = true; this.emit('focus') }
  })
  const app = { setActivationPolicy: value => events.push(value) }
  const launcher = presentation(app, launchMode(args), system, target => {
    assert.equal(target, window)
    events.push('iconic')
    return supportsMinimize
  })
  const start = () => launcher.ready(window)
  const launch = (...args) => launcher.secondInstance({ show: launchMode(args) === 'interactive' })
  return { window, events, start, launch, launcher }
}

test('the icon and --show both open the window on first launch', () => {
  for (const system of ['darwin', 'x11', 'wayland']) {
    for (const args of [[], ['--show']]) {
      const d = desktop(system, args)
      d.start()
      assert.equal(d.window.focused, true)
      assert.equal(d.window.visible, true)
      assert.deepEqual(d.events.slice(-2), ['show', 'focus'])
      d.events.length = 0
      d.start()
      assert.deepEqual(d.events, [], 'reloading the shell cannot raise the window')
    }
  }
})

test('an agent opens a real Mac window behind the user, then Dock activation promotes it once', () => {
  const d = desktop('darwin', ['--background'])
  d.launcher.activate() // the OS can signal initial activation before renderer readiness
  d.start()
  assert.deepEqual(d.events, ['regular', ['level', true, 'normal', -1], 'inactive'])
  assert.equal(d.window.visible, true)
  assert.equal(d.window.focused, false)
  d.events.length = 0
  d.launch('--background')
  d.launch('--show', '--background')
  assert.deepEqual(d.events, [])
  d.launcher.activate()
  assert.deepEqual(d.events, [['level', false], 'show', 'focus'])
  d.events.length = 0
  d.window.minimized = true
  d.launcher.activate()
  assert.deepEqual(d.events, ['restore', 'show', 'focus'])
})

test('directly selecting an agent window restores its normal level without a focus request', () => {
  const d = desktop('darwin', ['--background'])
  d.start()
  d.events.length = 0
  d.window.emit('focus')
  d.window.emit('focus')
  assert.deepEqual(d.events, [['level', false]])
})

test('only deliberate user launches restore existing windows, even during startup', () => {
  for (const system of ['darwin', 'x11', 'wayland']) {
    const d = desktop(system, ['--background'])
    d.launch()
    d.launch('--background')
    d.start()
    assert.equal(d.window.focused, true)
    for (const minimized of [false, true]) {
      d.window.minimized = minimized
      d.window.visible = false
      d.window.focused = false
      d.events.length = 0
      d.launch('--background')
      d.launcher.secondInstance()
      assert.deepEqual(d.events, [])
      d.launch()
      assert.equal(d.window.visible, true)
      assert.equal(d.window.focused, true)
      assert.equal(d.window.minimized, false)
    }
  }
})

test('X11 sets its hint before mapping, native Wayland waits for the first icon click', () => {
  const x = desktop('x11', ['--background'])
  x.start()
  assert.deepEqual(x.events, ['iconic', 'inactive'])
  assert.equal(x.window.visible, true)
  const unsupported = desktop('x11', ['--background'], false)
  unsupported.start()
  assert.deepEqual(unsupported.events, ['iconic'])
  unsupported.launch()
  assert.deepEqual(unsupported.events, ['iconic', 'show', 'focus'])
  const w = desktop('wayland', ['--background'])
  w.start()
  assert.deepEqual(w.events, [])
  w.launch()
  assert.deepEqual(w.events, ['show', 'focus'])
  w.window.focused = false
  w.events.length = 0
  w.launch('--background')
  assert.deepEqual(w.events, [])
  w.launch('--show')
  assert.deepEqual(w.events, ['hide', 'show', 'focus'])
  assert.equal(windowSystem('linux', 'auto', { WAYLAND_DISPLAY: 'wayland-0' }), 'wayland')
  assert.equal(windowSystem('linux', '', { XDG_SESSION_TYPE: 'wayland' }), 'wayland')
  assert.equal(windowSystem('linux', 'x11', { WAYLAND_DISPLAY: 'wayland-0' }), 'x11')
  assert.equal(windowSystem('linux', 'wayland', {}), 'wayland')
  assert.equal(windowSystem('linux', '', { DISPLAY: ':0' }), 'x11')
  assert.equal(windowSystem('darwin', '', { WAYLAND_DISPLAY: 'wayland-0' }), 'darwin')
})

test('isolated QA stays hidden on every invocation, including a stray Dock event', () => {
  const d = desktop('darwin', ['--qa-hidden', '--background'])
  d.start()
  d.launcher.activate()
  d.launch('--show')
  d.launcher.show()
  assert.deepEqual(d.events, [])
})
