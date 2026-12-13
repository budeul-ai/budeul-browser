'use strict'

// Receive only a display flag on the local input shield. No page bridge.
require('electron').ipcRenderer.on('agent-control', (_, active) => {
  document.getElementById('glow').hidden = active !== true
})
