'use strict'
// Drive the installed preload's animation and IPC callbacks deterministically.
// The shell and the shield have independent frame clocks.
const { test } = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const { EventEmitter } = require('node:events')
const source = fs.readFileSync(path.join(__dirname, '../../packaging/desktop/app/shield-preload.js'), 'utf8')

function shield() {
  const ipc = new EventEmitter()
  const frames = []
  const ready = []
  const animations = []
  const motion = { matches: false, addEventListener(_name, change) { this.change = change } }
  const surface = {
    animate(keyframes) {
      const animation = {
        firstOpacity: keyframes[0].opacity,
        playState: 'running',
        pause() { this.playState = 'paused' },
        cancel() { this.playState = 'idle' },
        play() { this.playState = 'running' }
      }
      animations.push(animation)
      return animation
    }
  }
  const glow = {}
  const document = {
    getElementById(id) {
      if (id === 'glow') return glow
      assert.equal(id, 'surface-fade')
      return surface
    }
  }
  ipc.invoke = (channel, id) => {
    assert.equal(channel, 'surface-covered')
    return new Promise(resolve => ready.push({ id, resolve }))
  }
  vm.runInNewContext(source, {
    require(name) {
      assert.equal(name, 'electron')
      return { ipcRenderer: ipc }
    },
    document, matchMedia: () => motion, requestAnimationFrame: callback => frames.push(callback)
  })
  return {
    ready, motion, glow,
    frame() { for (const callback of frames.splice(0)) callback() },
    start(id) {
      ipc.emit('workspace-fade', {}, 'reveal', id)
      return animations.at(-1)
    },
    take() { ipc.emit('agent-control', {}, false) }
  }
}

const flush = () => new Promise(resolve => setImmediate(resolve))

test('the cover stays opaque through first paint and while the native process is busy', async () => {
  const view = shield()
  const animation = view.start(12)
  assert.equal(animation.firstOpacity, 1)
  view.frame()
  assert.equal(view.ready.length, 0)
  view.frame()
  assert.equal(view.ready[0].id, 12)
  assert.equal(animation.playState, 'paused')
  view.ready[0].resolve(true)
  await flush()
  assert.equal(animation.playState, 'running')
})

test('a delayed acknowledgment cannot restart the previous card or reveal a stale document', async () => {
  const view = shield()
  const previous = view.start(1)
  view.frame()
  view.frame()
  const next = view.start(2)
  view.ready[0].resolve(true)
  await flush()
  assert.equal(previous.playState, 'idle')
  assert.equal(next.playState, 'paused')
  view.frame()
  view.frame()
  assert.equal(view.ready[1].id, 2)
  view.ready[1].resolve(false)
  await flush()
  assert.equal(next.playState, 'idle')
})

test('human takeover cancels the pending card before its first frame', () => {
  const view = shield()
  const animation = view.start(4)
  view.take()
  view.frame()
  view.frame()
  assert.equal(animation.playState, 'idle')
  assert.equal(view.ready.length, 0)
  assert.equal(view.glow.hidden, true)
})

test('reducing motion tells the host to finish immediately without playing an effect', async () => {
  const view = shield()
  const animation = view.start(5)
  view.motion.matches = true
  view.motion.change()
  view.ready[0].resolve(true)
  await flush()
  assert.equal(animation.playState, 'idle')
  view.start(6)
  view.frame()
  assert.deepEqual(view.ready.map(request => request.id), [5, 6])
})
