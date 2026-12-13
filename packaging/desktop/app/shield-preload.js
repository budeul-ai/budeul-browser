'use strict'

// The shield never receives page data, profile names or user input.
const { ipcRenderer } = require('electron')
const reduced = matchMedia('(prefers-reduced-motion: reduce)')
let fade
ipcRenderer.on('agent-control', (_, active) => {
  fade?.cancel()
  document.getElementById('glow').hidden = active !== true
})
ipcRenderer.on('workspace-fade', (_, action) => {
  fade?.cancel()
  if (reduced.matches || action === 'cancel') return
  const fullscreen = action === 'fullscreen'
  const animation = document.getElementById('surface-fade').animate([
    { opacity: fullscreen ? 0 : 1 }, { opacity: fullscreen ? .35 : 1, offset: .375 }, { opacity: 0 }
  ], { id: 'surface-reveal', duration: 240, easing: 'ease-out' })
  fade = animation
  // A reattached shield's document timeline may still refer to the frame
  // before the board opened. Start on its first fresh compositor frame.
  animation.pause()
  animation.currentTime = 0
  requestAnimationFrame(() => {
    if (fade !== animation || animation.playState === 'idle' || reduced.matches) return
    animation.currentTime = 0
    animation.play()
  })
})
reduced.addEventListener('change', () => fade?.cancel())
