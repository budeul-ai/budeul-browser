'use strict'

const { test } = require('node:test')
const assert = require('node:assert/strict')
const vm = require('node:vm')
const { backgroundPicture } = require('../../packaging/desktop/app/capture')

const params = { format: 'jpeg', quality: 50 }

function background() {
  const frames = []
  const calls = []
  const wc = {
    debugger: {
      async sendCommand(method, args) {
        assert.equal(method, 'Page.captureScreenshot')
        assert.equal(args, params)
        calls.push('cdp')
        return { data: 'fallback' }
      }
    },
    isDestroyed: () => false,
    executeJavaScriptInIsolatedWorld(world, scripts, gesture) {
      assert.ok(world !== 0 && world !== 999)
      assert.ok(!gesture)
      assert.equal(scripts.length, 1)
      return vm.runInNewContext(scripts[0].code, {
        requestAnimationFrame: callback => frames.push(callback)
      })
    },
    async capturePage(rect, options) {
      assert.equal(rect, undefined)
      assert.deepEqual(options, { stayHidden: true, stayAwake: false })
      calls.push('copy')
      return {
        isEmpty: () => false,
        toJPEG(quality) {
          assert.equal(quality, params.quality)
          return Buffer.from('pixels')
        }
      }
    }
  }
  return { page: { wc, frameTimer: 1, captureEpoch: 0 }, frames, calls }
}

test('a background JPEG follows the paint opportunity between two frames', async () => {
  const { page, frames, calls } = background()
  const picture = backgroundPicture(page, params)
  frames.shift()()
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(calls, [])
  frames.shift()()
  assert.equal((await picture).data, Buffer.from('pixels').toString('base64'))
  assert.deepEqual(calls, ['copy'])
})

test('a suspended renderer falls back once and a late frame cannot start another capture', async () => {
  const { page, frames, calls } = background()
  assert.equal((await backgroundPicture(page, params)).data, 'fallback')
  frames.shift()()
  frames.shift()()
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(calls, ['cdp'])
})

test('a new input or navigation invalidates a pending background image', async () => {
  const { page, frames, calls } = background()
  const picture = backgroundPicture(page, params)
  frames.shift()()
  page.captureEpoch++
  frames.shift()()
  await assert.rejects(picture, /Page changed/)
  assert.deepEqual(calls, [])
})

test('an idle surface stays idle and a closed page returns no pixels', async () => {
  const { page, frames, calls } = background()
  page.frameTimer = null
  const picture = backgroundPicture(page, params)
  page.closing = true
  await assert.rejects(picture, /Page changed/)
  assert.deepEqual(frames, [])
  assert.deepEqual(calls, ['copy'])
})
