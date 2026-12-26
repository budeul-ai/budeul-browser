'use strict'

// The shield never receives page data, profile names or user input.
const { ipcRenderer } = require('electron')
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
let fade
let pending
function stop() {
  fade?.cancel()
  fade = null
  pending = null
}
async function covered(id) {
  return ipcRenderer.invoke('surface-covered', id).catch(() => false)
}
ipcRenderer.on('agent-control', (_, active, cue) => {
  const glow = document.getElementById('glow')
  // An activity change is cosmetic. It must never interrupt a pending cover.
  if (active !== true || glow.hidden) stop()
  glow.hidden = active !== true
  document.getElementById('assistant').dataset.pose = cue?.pose || 'think'
  document.getElementById('tool').textContent = cue?.tool || ''
  document.getElementById('action').textContent = cue?.label || ''
  document.getElementById('speech').hidden = !cue?.label || glow.hidden
})
ipcRenderer.on('workspace-fade', (_, action, id) => {
  stop()
  if (action === 'cancel') return
  if (reduced.matches) {
    if (action === 'reveal') void covered(id)
    return
  }
  const fullscreen = action === 'fullscreen'
  const animation = document.getElementById('surface-fade').animate([
    { opacity: fullscreen ? 0 : 1 }, { opacity: fullscreen ? .35 : 1, offset: .375 }, { opacity: 0 }
  ], { id: 'surface-reveal', duration: 240, easing: 'ease-out' })
  fade = animation
  // A reattached shield's document timeline may still refer to the frame
  // before the board opened. Start on its first fresh compositor frame.
  animation.pause()
  animation.currentTime = 0
  function play() {
    if (fade !== animation || animation.playState === 'idle' || reduced.matches) return
    animation.currentTime = 0
    animation.play()
  }
  if (fullscreen) return requestAnimationFrame(play)
  // Keep the cover opaque for one paint. Only the main process knows
  // whether the same document is still selected underneath this shield.
  pending = id
  requestAnimationFrame(() => requestAnimationFrame(async () => {
    if (fade !== animation || pending !== id) return
    const current = await covered(id)
    if (fade !== animation) return
    pending = null
    if (current) play()
    else stop()
  }))
})
reduced.addEventListener('change', () => {
  if (pending) void covered(pending)
  stop()
})
