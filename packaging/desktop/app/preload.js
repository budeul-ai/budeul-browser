'use strict'
const { contextBridge, ipcRenderer } = require('electron')
let revision = 0

// Only the local application chrome gets this preload. Never forward the event
// object, a path, or an arbitrary IPC channel to a renderer.
contextBridge.exposeInMainWorld('budeul', {
  onState(fn) {
    ipcRenderer.on('state', (_, state) => fn(state))
    ipcRenderer.send('ready')
  },
  onFullscreen(fn) {
    ipcRenderer.on('window-fullscreen', () => fn())
  },
  onWindowBlur(fn) {
    ipcRenderer.on('window-blur', () => fn())
  },
  onShortcut(fn) {
    ipcRenderer.on('shortcut', (_, key, current) => {
      if (process.platform === 'darwin') revision = current
      fn(key)
    })
    if (process.platform === 'linux') {
      // The other end of main.js's ordered keyboard path. Run in capture
      // before the next key can reach an unfocused address or search field.
      window.addEventListener('keydown', event => {
        if (!event.ctrlKey || event.metaKey || event.altKey) return
        const action = event.shiftKey ? { KeyA: 'search' }[event.code]
          : { KeyL: 'location', KeyT: 'new', Digit1: 'overview' }[event.code]
        if (!action) return
        event.preventDefault()
        event.stopImmediatePropagation()
        if (!event.repeat) {
          revision++
          fn(action)
        }
      }, true)
    }
  },
  layout(rect) { ipcRenderer.send('layout', { ...rect, revision }) },
  perform(command) { return ipcRenderer.invoke('perform', command) }
})
