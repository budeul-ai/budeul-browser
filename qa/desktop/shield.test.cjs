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
  const glow = { hidden: false }
  const parts = { assistant: { dataset: {} }, tool: {}, action: {}, speech: {} }
  const document = {
    getElementById(id) {
      if (id === 'glow') return glow
      if (Object.hasOwn(parts, id)) return parts[id]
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
    ready, motion, glow, parts,
    show(cue) { ipc.emit('agent-control', {}, true, cue) },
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

test('diagnostics use localized operation labels even when a cookie is changed', () => {
  const { assistantCue } = require('../../packaging/desktop/app/assistant')
  const labels = require('../../packaging/desktop/ko.json')
  for (const [kind, label] of [
    ['extract.cookies', '쿠키 확인'], ['extract.console', '콘솔 메시지 확인'],
    ['extract.requests', '네트워크 요청 확인'], ['extract.performance', '페이지 성능 분석'],
    ['act.cookie.set', '쿠키 설정'], ['act.cookie.delete', '쿠키 삭제'],
    ['act.diagnostics.start', '진단 기록 시작'], ['act.diagnostics.stop', '진단 기록 중지'],
    ['act.diagnostics.start_verbose', '상세 기록 시작'], ['act.diagnostics.clear', '진단 기록 지우기'],
    ['act.diagnostics.reload_no_cache', '캐시 없이 새로고침'],
    ['act.diagnostics.reload_slow', '느린 연결로 새로고침']
  ]) {
    assert.equal(assistantCue(kind, false, labels).label, label)
    assert.equal(assistantCue(kind, false, {}).tool, kind)
    assert.equal(assistantCue(kind + '.private', false, labels).label, undefined)
  }
})

test('activity labels never echo unknown text, interfere with a reveal or survive takeover', async () => {
  const { assistantCue } = require('../../packaging/desktop/app/assistant')
  const labels = require('../../packaging/desktop/ko.json')
  const view = shield()
  const reveal = view.start(41)
  view.show(assistantCue('act.click', false, labels))
  assert.equal(view.parts.speech.hidden, false)
  assert.equal(view.parts.action.textContent, '화면 요소 클릭')
  assert.equal(view.parts.tool.textContent, 'act.click')
  assert.equal(view.parts.assistant.dataset.pose, 'work')
  view.frame()
  view.frame()
  view.show(assistantCue('snapshot', false, labels))
  view.ready[0].resolve(true)
  await flush()
  assert.equal(reveal.playState, 'running')
  assert.equal(view.parts.assistant.dataset.pose, 'review')
  view.show(assistantCue('plugin.run', false, labels))
  assert.equal(view.parts.action.textContent, '플러그인 실행')
  assert.equal(view.parts.tool.textContent, 'plugin.run')
  view.show(assistantCue('products.detail', false, labels))
  assert.equal(view.parts.action.textContent, '상품 정보 확인')
  view.show(assistantCue('private_payroll_detail', true, labels))
  assert.equal(view.parts.speech.hidden, true)
  view.show(assistantCue('https://private.invalid/', true, labels))
  assert.equal(view.parts.speech.hidden, true)
  assert.equal(view.parts.action.textContent, '')
  assert.equal(view.parts.tool.textContent, '')
  view.show(assistantCue('find', false, {}))
  assert.equal(view.parts.action.textContent, 'Find an element')
  view.take()
  assert.equal(view.glow.hidden, true)
  assert.equal(view.parts.speech.hidden, true)
  assert.equal(view.parts.tool.textContent, '')
})
