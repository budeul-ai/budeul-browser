'use strict'

// A detached Mac view can delay a CDP screenshot until the *next* input.
// capturePage can instead copy the previous frame when the DOM just changed.
// Only an already running background view gets a paint barrier. The isolated
// script has no arguments, no access to app IPC and returns no page data.
const FRAME_WORLD = 1010
const drawn = `new Promise(resolve =>
  requestAnimationFrame(() => requestAnimationFrame(() => resolve(true))))`

async function painted(wc) {
  // A renderer can be paused before the script even starts. Bound the wait
  // here, independent of page timers, within the driver's 150 ms before shot.
  let timer
  try {
    return await Promise.race([
      wc.executeJavaScriptInIsolatedWorld(FRAME_WORLD, [{ code: drawn }]),
      new Promise(resolve => { timer = setTimeout(resolve, 100, false) })
    ])
  } finally {
    clearTimeout(timer)
  }
}

async function backgroundPicture(page, params) {
  const { wc, captureEpoch } = page
  function check() {
    if (wc.isDestroyed() || page.closing || page.captureEpoch !== captureEpoch) {
      throw new Error('Page changed during capture')
    }
  }
  if (page.frameTimer) {
    const ready = await painted(wc)
    check()
    if (!ready) {
      const picture = await wc.debugger.sendCommand('Page.captureScreenshot', params)
      check()
      return picture
    }
  }
  const image = await wc.capturePage(undefined, { stayHidden: true, stayAwake: false })
  check()
  if (image.isEmpty()) throw new Error('No page picture')
  return { data: image.toJPEG(params.quality).toString('base64') }
}

module.exports = { backgroundPicture }
