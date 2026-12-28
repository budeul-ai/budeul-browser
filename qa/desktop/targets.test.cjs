'use strict'

const { test } = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const vm = require('node:vm')

// Use the real command dispatcher without opening a profile or a socket.
const shell = { exports: {} }
vm.runInNewContext(fs.readFileSync(require.resolve('../../packaging/desktop/app/targets'), 'utf8'), {
  module: shell, require: name => name === 'electron' ? {} : require(name)
})

const plugin = 'Budeul.capturePluginLayout'
const layout = 'DOMSnapshot.captureSnapshot'
const params = { computedStyles: ['visibility'] }

function setup() {
  const calls = []
  const page = {
    id: 'top', captureEpoch: 7,
    wc: {
      isDestroyed: () => false, getURL: () => 'https://example.org/',
      debugger: { sendCommand(method, args, sub) { calls.push([method, args, sub]) } }
    }
  }
  const target = Object.create(shell.exports.Targets.prototype)
  target.sessions = new Map([['top', page], ['child', page]])
  target.events = { human: () => false, prepareFrame: p => calls.push(p.id) }
  return { target, page, calls }
}

test('a plugin layout prepares just its own page and forwards exactly one ordinary read', async () => {
  const { target, page, calls } = setup()
  await target.pageCommand('top', plugin, params)
  assert.deepEqual(calls, ['top', [layout, params, undefined]])
  assert.equal(page.captureEpoch, 7)
  calls.length = 0
  await target.pageCommand('top', layout, params)
  await target.pageCommand('child', layout, params)
  await assert.rejects(target.pageCommand('child', plugin, params), /top-level/)
  assert.deepEqual(calls, [[layout, params, undefined], [layout, params, 'child']])
})

test('a stale plugin read cannot wake a human, blank, failed, closing or detached tab', async () => {
  for (const change of [
    ({ target }) => { target.events.human = () => true },
    ({ page }) => { page.wc.getURL = () => 'about:blank' },
    ({ page }) => { page.failed = true },
    ({ page }) => { page.closing = true }
  ]) {
    const state = setup()
    change(state)
    await state.target.pageCommand('top', plugin, params)
    assert.deepEqual(state.calls, [[layout, params, undefined]])
  }
  const { target, page, calls } = setup()
  page.wc.isDestroyed = () => true
  await assert.rejects(target.pageCommand('top', plugin, params), /No session/)
  await assert.rejects(target.pageCommand('gone', plugin, params), /No session/)
  assert.deepEqual(calls, [])
})
