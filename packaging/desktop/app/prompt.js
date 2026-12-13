'use strict'

const { randomUUID } = require('node:crypto')

// Electron replaces window.prompt with a throwing function. Blink's prompt
// still exists in an isolated page world and uses the ordinary CDP dialog flow.
// A FocusEvent carries a DOM reference across worlds synchronously. The field
// is never mounted and neither world gets a preload, Node or an IPC channel.
function listen(name) {
  const ask = window.prompt.bind(window)
  window.addEventListener(name, event => {
    event.stopImmediatePropagation()
    const field = event.relatedTarget
    if (!(field instanceof HTMLTextAreaElement) || field.ownerDocument !== document || field.isConnected) return
    const answer = ask(field.title, field.value)
    if (answer !== null) field.setAttribute('answer', answer)
  }, true)
}

function install(name) {
  const dispatch = window.dispatchEvent.bind(window)
  const create = document.createElement.bind(document)
  const Relay = FocusEvent
  window.prompt = function prompt(message = '', initial = '') {
    const field = create('textarea')
    field.title = String(message)
    field.value = String(initial)
    dispatch(new Relay(name, { relatedTarget: field }))
    return field.getAttribute('answer') // null on cancel, including a distinct empty answer on OK
  }
}

module.exports = async function attachPrompt(debuggerClient) {
  // Only the generated event name enters the source, never site text or answers.
  const name = JSON.stringify(randomUUID())
  for (const [fn, worldName] of [[listen, 'budeul-dialog'], [install, undefined]]) {
    await debuggerClient.sendCommand('Page.addScriptToEvaluateOnNewDocument', {
      source: '(' + fn + ')(' + name + ')', worldName, runImmediately: true
    })
  }
}
