'use strict'

// Keep presentation in the desktop client. Never display a caller-supplied
// string, argument, page title or URL in the input shield.
const operations = new Map([
  ['snapshot', ['review', 'Read the screen']],
  ['find', ['think', 'Find an element']],
  ['extract', ['work', 'Extract information']],
  ['extract.cookies', ['review', 'Inspect cookies']],
  ['extract.requests', ['review', 'Inspect network requests']],
  ['extract.console', ['review', 'Read console messages']],
  ['extract.performance', ['review', 'Inspect page performance']],
  ['act.cookie.set', ['work', 'Set a cookie']],
  ['act.cookie.delete', ['work', 'Delete a cookie']],
  ['act.diagnostics.start', ['work', 'Start recording diagnostics']],
  ['act.diagnostics.start_verbose', ['work', 'Record detailed logs']],
  ['act.diagnostics.clear', ['work', 'Clear recorded diagnostics']],
  ['act.diagnostics.stop', ['work', 'Stop recording diagnostics']],
  ['act.diagnostics.reload_no_cache', ['work', 'Reload without cache']],
  ['act.diagnostics.reload_slow', ['work', 'Test a slow connection']],
  ['act.goto', ['work', 'Open a page']],
  ['act.click', ['work', 'Click an element']],
  ['act.drag', ['work', 'Drag on the page']],
  ['act.fill', ['work', 'Fill a field']],
  ['act.type', ['work', 'Type text']],
  ['act.press', ['work', 'Press a key']],
  ['act.hover', ['think', 'Point at an element']],
  ['act.select', ['work', 'Select an option']],
  ['act.check', ['work', 'Set a checkbox']],
  ['act.upload', ['work', 'Attach a file']],
  ['act.scroll', ['work', 'Scroll the page']],
  ['act.back', ['work', 'Back']],
  ['act.forward', ['work', 'Forward']],
  ['act.reload', ['work', 'Reload']],
  ['act.wait', ['think', 'Wait for a change']],
  ['act.tab.new', ['work', 'New Tab']],
  ['act.tab.focus', ['work', 'Switch tabs']],
  ['act.tab.close', ['work', 'Close Tab']],
  ['act.dialog', ['review', 'Handle a dialog']],
  ['plugin.run', ['work', 'Run a plugin']],
  ['places.search', ['think', 'Search the map']],
  ['places.detail', ['review', 'Read place details']],
  ['products.search', ['think', 'Search for products']],
  ['products.detail', ['review', 'Read product details']]
])

function assistantCue(activity, loading, labels) {
  const entry = operations.get(activity)
  if (!entry) return { pose: loading ? 'work' : 'think' }
  const [pose, label] = entry
  return { pose, tool: activity, label: labels[label] || label }
}

module.exports = { assistantCue }
