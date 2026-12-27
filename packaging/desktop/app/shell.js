'use strict'

// Only this local document gets the shell bridge. The page is a separate WebContentsView.
// No site text, including titles and dialog prompts, is parsed as markup.
const host = window.budeul
const $ = id => document.getElementById(id)
const address = $('address')
const search = $('search')
const boardSearch = $('board-search')
const menu = $('menu')
const create = $('create')
const picker = $('picker')
const browser = $('browser')
const overview = $('overview')
const lastWorkspace = new Map()
let groups = new Map()
let workspaces = new Map()
let creatingIn = null
let state = { selected: '', workspaceRows: [] }
let current, access, tab, profileBusy, draft, submission, dialogKey, replying
let error, dismissed, copied, copyTimer
let gallery, collapsed = false
const painted = {}
let lastLayout

const text = (key, value) => {
  const label = state.ko && Object.hasOwn(state.labels, key) ? state.labels[key] : key
  return value === undefined ? label : label.replace('{0}', () => String(value))
}
const keys = (mac, linux) => state.platform === 'darwin' ? mac : linux
const active = profile => profile?.tabs.find(t => t.active)
// Handing over a document changes who may use it, not the mounted view.
const handoff = () => profileBusy?.profile === state.selected && ['take', 'release'].includes(profileBusy.op)
const canDisplay = () => current?.open && current.generation && !current.error && (!profileBusy || handoff())
const canUse = () => canDisplay() && !profileBusy
const human = () => canUse() && access.canControl && current.control === 'human'
const interactive = () => human() && tab && !current.dialog && !draft
const titleOf = t => t.start ? text('New tab') :
  (!t.title || t.kind === 'untitled' || t.title === t.url) ? text('Untitled tab') : t.title
const actualAddress = () => (tab && !tab.start ? tab.url : '') || ''
const removal = removalDialog({ $, text, node, workspaceName, workspaceCount, perform: command => host.perform(command) })
const overlays = () => gallery || create.open || menu.open || removal.open
// A tab number and a control grant can both be reused after a restart.
const sessionKey = p => JSON.stringify([p?.profile, p?.generation, p?.turn])
const tabKey = () => JSON.stringify([sessionKey(current), tab?.id, tab?.document])

// Effects belong to the trusted shell only. Final layout, visibility and
// focus are synchronous. A new operation always supersedes an older effect.
const reduceMotion = matchMedia('(prefers-reduced-motion: reduce)')
const motion = new Map()
function stopMotion(root) {
  for (const [target, animation] of motion) {
    if (root.contains(target)) {
      motion.delete(target)
      animation.cancel()
    }
  }
}
function enter(target, name, from, duration = 150) {
  if (reduceMotion.matches || !target || !target.isConnected || target.closest('[hidden],dialog:not([open])')) return
  motion.get(target)?.cancel()
  // Popup text must never mix with labels beneath the sheet, even on frame one.
  const opacity = ['picker', 'menu', 'dialog'].includes(name) ? 1 : .7
  const animation = target.animate([
    { transform: from, opacity }, { transform: 'none', opacity: 1 }
  ], { id: 'shell-' + name, duration, easing: 'cubic-bezier(.2,.72,.22,1)' })
  motion.set(target, animation)
  animation.onfinish = animation.oncancel = () => {
    if (motion.get(target) === animation) motion.delete(target)
  }
}
reduceMotion.addEventListener('change', () => {
  if (!reduceMotion.matches) return
  for (const animation of motion.values()) animation.cancel()
  motion.clear()
  settleScreens()
})

// Only the outgoing screen's presentation survives for 90 ms. Keyboard,
// pointer and accessibility ownership move immediately. No web pixels or
// thumbnails are held to create the transition.
const exitTime = 90
const enterTime = 150
let screenEffects = []
let nativeFade = null

function clearBoard() {
  stopMotion($('cards'))
  $('cards').replaceChildren()
}

function cancelFades() {
  for (const effect of screenEffects) {
    effect.onfinish = null
    effect.cancel()
  }
  screenEffects = []
}

function settleScreens() {
  cancelFades()
  nativeFade = null
  overview.hidden = !gallery
  browser.hidden = Boolean(gallery)
  if (!gallery) clearBoard()
}

function preparePageFade(row) {
  nativeFade = row && !reduceMotion.matches && !document.hidden
    ? { profile: row.profile, generation: row.generation } : null
}

function changeScreen() {
  const [from, to] = gallery ? [browser, overview] : [overview, browser]
  const animate = !reduceMotion.matches && !document.hidden
  // A quick reversal picks up the current opacity instead of flashing the
  // interrupted screen at full strength for a frame.
  const leaving = screenEffects.length && !from.hidden ? Number(getComputedStyle(from).opacity) : 1
  const entering = screenEffects.length && !to.hidden ? Number(getComputedStyle(to).opacity) : 0
  cancelFades()
  stopMotion(from)
  if (from.contains(document.activeElement)) document.activeElement.blur()
  from.inert = true
  from.setAttribute('aria-hidden', 'true')
  to.hidden = false
  to.inert = false
  to.removeAttribute('aria-hidden')
  const delay = animate && leaving > 0 ? exitTime : 0
  const finishExit = () => {
    from.hidden = true
    if (from === overview) clearBoard()
  }
  if (delay) {
    const out = from.animate([{ opacity: leaving }, { opacity: 0 }], {
      id: 'shell-' + from.id + '-out', duration: exitTime, easing: 'ease-in', fill: 'forwards'
    })
    out.onfinish = () => {
      if (!screenEffects.includes(out)) return
      finishExit()
      out.cancel()
    }
    screenEffects.push(out)
  } else finishExit()
  if (animate) {
    const entry = to.animate([{ opacity: delay ? 0 : entering }, { opacity: 1 }], {
      id: 'shell-' + to.id + '-in', duration: enterTime, delay, easing: 'ease-out', fill: 'backwards'
    })
    screenEffects.push(entry)
    entry.onfinish = () => {
      if (!screenEffects.includes(entry)) return
      finishExit()
      cancelFades()
    }
  }
}

// A workspace change or a window mode change uses the same live document.
// Fade through the shell background rather than retaining the old workspace.
function fadeInPlace(name) {
  if (reduceMotion.matches || document.hidden || menu.open || create.open) return
  const screen = gallery ? overview : browser
  const opacity = screenEffects.length ? Number(getComputedStyle(screen).opacity) : 1
  settleScreens()
  const duration = exitTime + enterTime
  const effect = screen.animate([
    { opacity, easing: 'ease-in' },
    { opacity: 0, offset: exitTime / duration, easing: 'ease-out' },
    { opacity: 1 }
  ], { id: 'shell-' + name + '-fade', duration })
  screenEffects.push(effect)
  effect.onfinish = () => { if (screenEffects.includes(effect)) cancelFades() }
}

host.onFullscreen?.(() => fadeInPlace('fullscreen'))
if (host.onWindowBlur) host.onWindowBlur(settleScreens)
else window.addEventListener('blur', settleScreens)
// X11 can hide and re-expose the shell in one turn while the native page
// is detached for the board. Only end the fade if the shell stays hidden.
let visibilityCheck
document.addEventListener('visibilitychange', () => {
  clearTimeout(visibilityCheck)
  if (document.hidden) visibilityCheck = setTimeout(() => {
    if (document.hidden) settleScreens()
  }, 0)
})

function node(tag, className, label) {
  const el = document.createElement(tag)
  if (className) el.className = className
  if (label !== undefined) el.textContent = label
  return el
}

function icon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  const use = document.createElementNS(svg.namespaceURI, 'use')
  use.setAttribute('href', '#i-' + name)
  svg.setAttribute('aria-hidden', 'true')
  svg.classList.add('glyph')
  svg.append(use)
  return svg
}

function hint(el, label, shortcut) {
  el.setAttribute('aria-label', label)
  el.title = shortcut ? label + ' (' + shortcut + ')' : label
}

function localize() {
  document.documentElement.lang = state.ko ? 'ko' : 'en'
  for (const el of document.querySelectorAll('[data-icon]')) {
    el.prepend(icon(el.dataset.icon))
    if (el.matches('button:not([data-text])')) el.classList.add('square')
  }
  for (const el of document.querySelectorAll('[data-text]')) el.append(node('span', 'label', text(el.dataset.text)))
  for (const el of document.querySelectorAll('[data-label]')) hint(el, text(el.dataset.label))
  for (const el of document.querySelectorAll('[data-hint]')) el.placeholder = text(el.dataset.hint)
  hint($('toggle'), text('Toggle Sidebar'), keys('⌘⇧S', 'Ctrl+Shift+S'))
  hint($('new-tab'), text('New Tab'), keys('⌘T', 'Ctrl+T'))
  hint(search, text('Search tabs'), keys('⌘⇧A', 'Ctrl+Shift+A'))
  hint(address, text('Address'), keys('⌘L', 'Ctrl+L'))
  hint($('back'), text('Back'), keys('⌘[', 'Alt+←'))
  hint($('forward'), text('Forward'), keys('⌘]', 'Alt+→'))
  $('start-sidebar').querySelector('kbd').textContent = keys('⌘⇧S', 'Ctrl+Shift+S')
  $('switch-profile').querySelector('kbd').textContent = keys('⌥S', 'Alt+S')
  $('all-profiles').querySelector('kbd').textContent = keys('⌘1', 'Ctrl+1')
  hint($('show-all'), text('All profiles'), keys('⌘1', 'Ctrl+1'))
  hint($('back-profiles'), text('All profiles'), 'Esc')
}

const statuses = {
  agent: ['agent', 'Agent in control'], human: ['human', 'You’re in control'],
  help_requested: ['help', 'Help requested'], paused: ['pause', 'Agent paused'],
  closed: ['offline', 'Workspace closed'], unavailable: ['warn', 'Unavailable'],
  unknown: ['warn', 'Unknown control state']
}

function statusOf(profile) {
  const mode = profile?.error ? 'unavailable' : !profile?.open ? 'closed' :
    Object.hasOwn(statuses, profile.control) ? profile.control : 'unknown'
  const [symbol, label] = statuses[mode]
  return { mode, symbol, label: text(label) }
}

function statusBadge(el, profile) {
  const { mode, symbol, label } = statusOf(profile)
  if (el.dataset.mode === mode) return
  const changed = el.dataset.mode !== undefined
  el.dataset.mode = mode
  el.className = 'status ' + mode
  hint(el, label)
  el.replaceChildren(icon(symbol), node('span', 'state-text', label))
  if (changed) enter(el, 'status', 'translateY(-3px)')
}

// Send device-independent content coordinates. An overlay must hide the native
// surface before DOM elements can be interactive in the same rectangle.
function layout(focus = false) {
  if (!current) {
    lastLayout = null
    return
  }
  const { x, y, width, height } = $('page').getBoundingClientRect()
  const visible = Boolean(canDisplay() && tab && !tab.start && !draft && !current.dialog && !overlays() && width && height)
  const rect = {
    profile: current.profile, generation: current.generation, turn: current.turn, tab: tab?.id, document: tab?.document,
    x: Math.round(x), y: Math.round(y), width: Math.round(width), height: Math.round(height), visible
  }
  const key = JSON.stringify(rect)
  const requestFocus = Boolean(focus && visible && human() && picker.hidden && !(document.activeElement instanceof HTMLInputElement))
  let fade = false
  if (nativeFade && !profileBusy && current.profile === nativeFade.profile) {
    const valid = !nativeFade.generation || nativeFade.generation === current.generation
    fade = valid && visible && !reduceMotion.matches && !document.hidden
    if (tab || current.error || !valid || !current.open) nativeFade = null
  }
  if (lastLayout !== key || requestFocus || fade) {
    lastLayout = key
    host.layout({ ...rect, focus: requestFocus, fade })
  }
}
new ResizeObserver(() => layout()).observe($('page'))

function report(reason) {
  const message = reason?.message || String(reason || 'Browser operation failed')
  error = message.replace(/^Error invoking remote method 'perform': (?:Error: )?/, '')
  renderError()
  layout()
}

function renderError() {
  const alert = state.error || current?.notice
  const message = error || (alert !== dismissed && alert) || current?.error
  $('dismiss').hidden = !error && !alert
  if (painted.error === message) return
  painted.error = message
  $('error').hidden = !message
  $('error').querySelector('.message').textContent = message ? text(message) : ''
  if (message) enter($('error'), 'error', 'translateY(-4px)')
  else stopMotion($('error'))
}

function request(op, extra = {}) {
  return host.perform({ op, profile: state.selected, generation: current?.generation, turn: current?.turn,
    tab: tab?.id, document: tab?.document, ...extra })
}

function profileAction(op, profile = state.selected, name) {
  // Starting an engine can take a while. Let a later selection supersede this
  // one without letting its late reply move focus or show an unrelated error.
  if (profileBusy && op !== 'open' && op !== 'select') return
  closePicker()
  resetDraft()
  const source = sessionKey(current)
  error = null
  const operation = { op, profile }
  profileBusy = operation
  render()
  const command = op === 'select' ? { op, profile, generation: workspaces.get(profile)?.generation } : { op, profile, name }
  const action = ['take', 'release', 'quit'].includes(op) ? request(op) : host.perform(command)
  action.catch(reason => {
    if (profileBusy === operation) nativeFade = null
    if (profileBusy === operation && (source === sessionKey(current) || (profile === state.selected && !current?.open))) report(reason)
  }).finally(() => {
    if (profileBusy !== operation) return
    profileBusy = null
    render(true)
  })
}

function workspaceAction(row) {
  if (!row) return
  const allowed = workspaceModel.capabilities(row)
  if (allowed.canSelect) return 'select'
  if (allowed.canReopen) return 'open'
}

function choose(target) {
  const profile = workspaces.get(target?.profile)
  const action = workspaceAction(profile)
  if (!action) return
  closePicker()
  if (gallery) leaveGallery(false, profile)
  else if (profile.profile !== state.selected) {
    resetDraft()
    fadeInPlace('workspace')
    preparePageFade(profile)
  }
  if (profile.profile === state.selected && profile.open && !profileBusy) return render(true)
  profileAction(action, profile.profile)
}

function returnOrTake() {
  if (profileBusy) return
  if (access?.canReopen) profileAction('open')
  else if (access?.canControl) profileAction(human() ? 'release' : 'take')
}

function pageAction(op, extra) {
  if (!interactive() || overlays()) return
  const scope = tabKey()
  const id = tab.id
  if (op === 'focus') {
    search.value = ''
    if (document.activeElement === search) search.blur()
    renderTabs()
    if (id === extra.target) return layout(true)
  }
  error = null
  renderError()
  request(op, extra).catch(reason => {
    if (scope === tabKey()) report(reason)
  })
}

function resetDraft() {
  if (draft) clearTimeout(draft.timer)
  draft = null
  submission = null
  address.value = actualAddress()
  address.blur()
}

function focusAddress() {
  if (!human() || current.dialog || overlays()) return
  address.focus()
  address.select()
}

function navigate(value) {
  const url = value.trim()
  if (!url || !interactive() || submission) return
  const submitted = { scope: tabKey() }
  submission = submitted
  const destination = url.includes('://') || url === 'about:blank' ? url : 'https://' + url
  address.blur()
  address.value = destination
  error = null
  renderError()
  request('navigate', { url: destination }).catch(reason => {
    if (submission === submitted && submitted.scope === tabKey()) report(reason)
  }).finally(() => {
    if (submission !== submitted) return
    submission = null
    if (document.activeElement !== address) address.value = actualAddress()
    layout(true)
  })
}

// Save text locally starting at the actual key event. The new-tab receipt and the
// first state containing that tab can arrive in either order. Neither alone is
// sufficient to send an address, especially if a popup intervened.
function finishDraft() {
  if (!draft) return
  if (!human() || !tab || current.dialog || overlays() || draft.session !== sessionKey(current)) return resetDraft()
  if (tab.id === draft.source && !draft.seen) return
  if (!tab.start || (draft.seen && draft.seen !== tab.id)) return resetDraft()
  draft.seen = tab.id
  if (!draft.target) return
  if (draft.target !== tab.id) return resetDraft()
  const url = draft.submitted
  clearTimeout(draft.timer)
  draft = null
  if (url && document.activeElement === address) navigate(url)
}

function newTab() {
  if (!interactive() || overlays()) return
  const opening = { session: sessionKey(current), source: tab.id }
  draft = opening
  submission = null
  error = null
  search.value = ''
  address.value = ''
  focusAddress()
  render()
  opening.timer = setTimeout(() => {
    if (draft !== opening) return
    resetDraft()
    report('the new tab did not become ready')
    render()
  }, 15000)
  request('new').then(result => {
    if (draft !== opening) return
    if (!result?.created_tab || result.created_tab === opening.source) throw new Error('the new tab did not become ready')
    opening.target = result.created_tab
    render()
  }).catch(reason => {
    if (draft !== opening) return
    resetDraft()
    report(reason)
    render()
  })
}

function submitAddress() {
  if (draft) draft.submitted = address.value.trim()
  else navigate(address.value)
}

address.addEventListener('input', () => {
  if (draft) draft.submitted = null
  submission = null
  greeting()
})
address.addEventListener('blur', () => {
  if (draft) {
    resetDraft()
    render()
  } else if (!submission) address.value = actualAddress()
  greeting()
})
address.addEventListener('keydown', e => {
  if (e.isComposing) return
  if (e.key === 'Enter') {
    e.preventDefault()
    if (!e.repeat) submitAddress()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    resetDraft()
    render(true)
  }
})
for (const button of [$('go'), $('toggle')]) {
  button.addEventListener('mousedown', e => {
    if (document.activeElement === address) e.preventDefault()
  })
}

// Preserve focused controls and animations when just a title, spinner or
// thumbnail changes. Remove obsolete nodes before inserting replacements.
function syncRows(list, rows) {
  const keep = new Set(rows)
  for (const old of [...list.children]) {
    if (keep.has(old)) continue
    stopMotion(old)
    old.remove()
  }
  rows.forEach((row, i) => {
    if (list.children[i] !== row) list.insertBefore(row, list.children[i] || null)
  })
}

function tabRow({ tab: t, title, host }, existing) {
  const row = existing || node('div', 'tab')
  if (!existing) {
    const pick = node('button', 'pick')
    const close = node('button', 'close-tab')
    row.dataset.id = t.id
    pick.onclick = () => pageAction('focus', { target: t.id })
    close.onclick = () => pageAction('close', { target: t.id })
    close.append(icon('close'))
    row.append(pick, close)
  }
  const [pick, close] = row.children
  const glyph = t.loading ? 'spinner' : t.start ? 'new' : 'globe'
  if (row.dataset.glyph !== glyph) {
    row.dataset.glyph = glyph
    const label = node('span', 'tab-label')
    label.append(node('bdi', 'clip'), node('small', 'clip'))
    pick.replaceChildren(t.loading ? node('span', 'spinner') : icon(glyph), label)
  }
  const [name, site] = pick.lastChild.children
  setLabel(name, title)
  setLabel(site, host)
  site.hidden = !host
  row.classList.toggle('active', t.active)
  const label = host ? title + ' · ' + host : title
  hint(pick, t.active ? text('Active tab, {0}', label) : label)
  if (t.active) pick.setAttribute('aria-current', 'true')
  else pick.removeAttribute('aria-current')
  hint(close, text('Close tab, {0}', title), t.active ? keys('⌘W', 'Ctrl+W') : '')
  pick.disabled = close.disabled = !interactive()
  return row
}

let candidate
function matchingTabs() {
  return workspaceModel.tabMatches(current?.tabs || [], titleOf, search.value)
}

function highlightMatch(matches) {
  const index = matches.findIndex(({ tab }) => tab.id === candidate)
  const list = $('tabs')
  const row = list.children[index]
  list.querySelector('.candidate')?.classList.remove('candidate')
  let message = ''
  if (document.activeElement === search) {
    if (row) {
      row.classList.add('candidate')
      row.scrollIntoView({ block: 'nearest' })
      message = (index + 1) + ' / ' + matches.length + ' · ' + row.firstChild.getAttribute('aria-label')
    } else if (!matches.length) message = list.textContent
  }
  setLabel($('search-status'), message)
}

function renderTabs() {
  const tabs = matchingTabs()
  const count = current?.tabs.length || 0
  const filtering = Boolean(search.value.trim())
  const key = JSON.stringify([sessionKey(current), search.value, count, collapsed, Boolean(interactive()),
    tabs.map(({ tab: t, title, host }) => [t.id, t.active, title, host, t.loading, t.start])])
  if (key === painted.tabs) return
  painted.tabs = key
  setLabel($('tab-count'), filtering ? tabs.length + '/' + count : String(count))
  $('clear-search').hidden = !search.value
  $('new-tab').disabled = !interactive()
  const list = $('tabs')
  const scope = JSON.stringify([state.selected, current?.generation])
  const sameWorkspace = painted.scope === scope
  const previous = sameWorkspace ? painted.tabIds : null
  const nodes = new Map()
  if (sameWorkspace) for (const row of list.children) nodes.set(row.dataset.id, row)
  const rows = tabs.map(match => tabRow(match, nodes.get(match.tab.id)))
  syncRows(list, rows.length ? rows : [node('span', 'no-tabs', text(count ? 'No matching tabs' : 'No open tabs'))])
  if (!sameWorkspace || !tabs.some(({ tab }) => tab.id === candidate)) {
    candidate = filtering ? tabs[0]?.tab.id : undefined
  }
  if (!filtering) {
    candidate = undefined
    revealActiveTab()
  }
  highlightMatch(tabs)
  if (previous?.size && !gallery) {
    for (const row of rows) {
      const id = row.dataset.id
      if (!previous.has(id)) {
        enter(row, 'tab-add', collapsed ? 'translateX(-5px)' : 'translateY(-4px)', 160)
      } else if (tab?.id === id && id !== painted.activeTab && motion.get(row)?.id !== 'shell-tab-add') {
        // Target creation and activation can arrive in consecutive updates.
        // Paint the selection immediately without restarting the arrival.
        enter(row, 'tab-select', 'scale(.975)', 130)
      }
    }
  }
  painted.scope = scope
  painted.activeTab = tab?.id
  painted.tabIds = new Set(current?.tabs.map(t => t.id))
}

function revealActiveTab() {
  if (!gallery && !search.value) {
    $('tabs').querySelector('.active')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }
}
new ResizeObserver(revealActiveTab).observe($('tabs'))

function cycleTab(offset) {
  if (!interactive()) return
  const tabs = current.tabs
  if (tabs.length < 2) return
  const index = tabs.findIndex(t => t.active)
  pageAction('focus', { target: tabs[(index + offset + tabs.length) % tabs.length].id })
}

function toggleSidebar() {
  collapsed = !collapsed
  search.value = ''
  $('browser').classList.toggle('collapsed', collapsed)
  $('toggle').setAttribute('aria-expanded', String(!collapsed))
  renderTabs()
  layout()
  enter($('sidebar'), collapsed ? 'strip' : 'sidebar', collapsed ? 'translateY(-4px)' : 'translateX(-6px)', 170)
}

search.oninput = () => {
  candidate = undefined
  renderTabs()
}
search.onfocus = search.onblur = () => highlightMatch(matchingTabs())
search.onkeydown = event => {
  if (event.isComposing || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault()
    const matches = matchingTabs()
    if (!matches.length) return
    const index = matches.findIndex(({ tab }) => tab.id === candidate)
    const down = event.key === 'ArrowDown'
    const start = index < 0 && !down ? 0 : index
    candidate = matches[(start + (down ? 1 : -1) + matches.length) % matches.length].tab.id
    highlightMatch(matches)
  } else if (event.key === 'Enter') {
    event.preventDefault()
    if (event.repeat) return
    const matches = matchingTabs()
    const match = matches.find(({ tab }) => tab.id === candidate) || matches[0]
    if (match) pageAction('focus', { target: match.tab.id })
  } else if (event.key === 'Escape') {
    event.stopPropagation()
    if (search.value) clearSearch()
    else {
      search.blur()
      layout(true)
    }
  }
}
function clearSearch() {
  search.value = ''
  renderTabs()
  search.focus()
}

// The IPC key is opaque here. Display names and thread IDs never become targets.
function workspaceName(row) {
  if (!row) return text('Workspace')
  if (row.workspace === 'default' && (!row.name || row.name === 'default')) return text('Default')
  return row.name || row.workspace
}

function displayName(row) {
  const name = workspaceName(row)
  return groups.get(row.profileId).duplicates.has(name.normalize()) ? name + ' · ' + row.workspace : name
}

function workspaceDetails(row, caption) {
  const name = workspaceName(row)
  const info = details(name, caption)
  // Do not truncate the distinguishing part of identical names, even for
  // long generated IDs. The compact header also exposes the full ID on hover.
  if (groups.get(row.profileId).duplicates.has(name.normalize())) {
    info.append(node('code', 'workspace-id', 'ID · ' + row.workspace))
  }
  return info
}

function destination(group, openOnly = false) {
  return workspaceModel.destination(group, lastWorkspace.get(group.id), openOnly)
}

function nextProfile() {
  const opened = [...groups.values()].filter(g => destination(g, true))
  const index = opened.findIndex(g => g.id === current?.profileId)
  if (opened.length) choose(destination(opened[(index + 1) % opened.length], true))
}

function avatar(group, element = node('span')) {
  element.className = 'avatar ' + group.color
  element.textContent = group.id[0].toUpperCase()
  element.setAttribute('aria-hidden', 'true')
  return element
}

function details(title, subtitle) {
  const el = node('span', 'details')
  el.append(node('bdi', 'name', title), node('small', 'caption', subtitle))
  return el
}

function showCount(label, count) {
  const before = label.dataset.count
  const value = String(count || 0)
  if (value === before) return
  label.dataset.count = value
  label.hidden = !count
  label.textContent = count ? text('Help {0}', count) : ''
  if (count && before !== undefined) enter(label, 'badge', 'scale(.84)', 140)
  if (!count) stopMotion(label)
}

function tabCount(row) {
  return text(row.tabs.length === 1 ? '{0} tab' : '{0} tabs', row.tabs.length)
}

function workspaceCount(count) {
  return text(count === 1 ? '{0} workspace' : '{0} workspaces', count)
}

function renderSwitches() {
  const group = groups.get(current?.profileId)
  $('account').disabled = $('workspace').disabled = !group
  $('menu-workspace').hidden = !group?.canCreate
  $('add-workspace').disabled = $('add-profile').disabled = Boolean(profileBusy)
  $('switch-profile').hidden = ![...groups.values()].some(g => g !== group && destination(g, true))
  $('name').textContent = workspaceName(current)
  const duplicate = group?.duplicates.has(workspaceName(current).normalize())
  $('key-suffix').hidden = !duplicate
  $('key-suffix').textContent = duplicate ? '#' + current.workspace.slice(-6) : ''
  $('profile-name').textContent = group?.id || text('No profile selected')
  $('profile-description').textContent = group ? text(group.publicSearch ? 'Public search only' : 'Profile') : ''
  if (group && !group.publicSearch) $('profile-description').append(node('span', '', ' · ' + text(group.agent ? 'Agent' : 'Local')))
  const otherHelp = [...groups.values()].reduce((n, p) => n + (p !== group ? p.requests : 0), 0)
  showCount($('requests'), group?.requests)
  showCount($('other-requests'), otherHelp)
  if (group) {
    avatar(group, $('account-avatar'))
    hint($('workspace'), text('Workspace') + ' · ' + displayName(current) + (group.requests ? ' · ' + text('Help {0}', group.requests) : ''))
    hint($('account'), text('Current profile') + ' · ' + group.id + (otherHelp ? ' · ' + text('Help {0}', otherHelp) : ''))
  }
  if (!picker.hidden) renderPicker()
}

function choice(key, info, glyph, selected, activate) {
  const button = node('button', 'choice')
  button.dataset.key = key
  button.setAttribute('role', 'menuitem')
  button.title = [...info.children].map(el => el.textContent).join(' · ')
  button.append(glyph, info)
  if (selected) {
    button.setAttribute('aria-current', 'true')
    button.append(icon('check'))
  }
  button.onclick = activate
  return button
}

function workspaceChoice(row) {
  const caption = row.public_search && !row.open && !row.error ? text('Open this workspace from the launcher with --tools.') :
    tabCount(row) + ' · ' + statusOf(row).label.replaceAll(' ', '\u00a0')
  const option = choice(row.profile, workspaceDetails(row, caption), icon('grid'), row === current && access.canSelect, () => choose(row))
  option.disabled = !workspaceAction(row)
  if (row.control === 'help_requested') {
    const badge = node('span', 'badge')
    badge.append(icon('help'))
    option.append(badge)
  }
  return option
}

function accountChoice(group) {
  const count = workspaceCount(group.rows.length)
  const kind = group.publicSearch ? 'Public search only' : group.agent ? 'Agent' : 'Local'
  const caption = group.requests && !group.publicSearch ? count : text(kind) + ' · ' + count
  const selected = group.id === current.profileId && access.canSelect
  const option = choice(group.id, details(group.id, caption), avatar(group), selected, () => {
    if (selected) closePicker(true)
    else choose(destination(groups.get(group.id)))
  })
  option.disabled = !destination(group)
  if (group.requests) {
    const badge = node('span', 'badge', text('Help {0}', group.requests))
    option.querySelector('.details').after(badge)
  }
  return option
}

function renderPicker() {
  const group = groups.get(current?.profileId)
  if (!group) return closePicker()
  const inProfile = picker.dataset.mode === 'workspace'
  const entries = inProfile ? group.rows : [...groups.values()]
  const key = JSON.stringify([picker.dataset.mode, state.selected, access.canSelect, entries.map(item => inProfile ?
    [item.profile, item.generation, item.name, item.tabs.length, statusOf(item).mode, item.public_search] :
    [item.id, item.agent, item.requests, item.rows.length, destination(item)?.profile, item.publicSearch])])
  if (painted.picker === key) return
  painted.picker = key
  const choices = $('choices')
  const focused = choices.contains(document.activeElement) && document.activeElement.dataset.key
  $('picker-heading').textContent = inProfile ? text('{0} profile · Workspaces', group.id) : text('Switch profile')
  $('add-workspace').hidden = !inProfile || !group.canCreate
  $('add-profile').hidden = inProfile
  choices.replaceChildren(...entries.map(inProfile ? workspaceChoice : accountChoice))
  if (focused) {
    const target = [...choices.children].find(el => el.dataset.key === focused && !el.disabled)
    focusChoice(target)
  }
}

function focusChoice(target) {
  const selected = target || picker.querySelector('[aria-current]:enabled') || picker.querySelector('button:enabled:not([hidden])')
  selected?.focus({ preventScroll: true })
  selected?.scrollIntoView({ block: 'nearest' })
}

function closePicker(restore = false) {
  if (picker.hidden) return
  const trigger = $(picker.dataset.mode)
  picker.hidden = true
  stopMotion(picker)
  trigger.setAttribute('aria-expanded', 'false')
  if (restore) trigger.focus({ preventScroll: true })
  layout()
}

function openPicker(mode) {
  if (!current || overlays()) return
  if (!picker.hidden && picker.dataset.mode === mode) return closePicker(true)
  closePicker()
  picker.dataset.mode = mode
  $(mode).setAttribute('aria-expanded', 'true')
  picker.hidden = false
  renderPicker()
  focusChoice()
  layout()
  const upward = mode === 'account' && !collapsed
  enter(picker, 'picker', upward ? 'translateY(5px) scale(.985)' : 'translateY(-5px) scale(.985)', 170)
}

function moveFocus(event) {
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing) return
  const horizontal = event.currentTarget === $('cards')
  const next = horizontal ? 'ArrowRight' : 'ArrowDown'
  const previous = horizontal ? 'ArrowLeft' : 'ArrowUp'
  if (![next, previous, 'Home', 'End'].includes(event.key)) return
  event.preventDefault()
  const buttons = [...event.currentTarget.querySelectorAll('button:enabled:not([hidden])')]
  const step = event.key === next ? 1 : -1
  const index = (buttons.indexOf(document.activeElement) + step + buttons.length) % buttons.length
  buttons[event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : index]?.focus()
}

picker.onkeydown = menu.onkeydown = $('cards').onkeydown = moveFocus
document.addEventListener('pointerdown', event => {
  if (!event.target.closest('#workspace, #account, #picker')) closePicker()
})
document.addEventListener('focusin', event => {
  if (!event.target.closest('#workspace, #account, #picker')) closePicker()
})
window.addEventListener('blur', () => closePicker())

// Images belong to one board visit and one grant of control. Suppress all
// personal, pending-help and dialog previews even if the helper returns one.
function previewKey(row) {
  const t = active(row)
  if (!row.generation || !row.open || row.error || row.control !== 'agent' || !t || t.start || row.dialog) return null
  return JSON.stringify([sessionKey(row), t.id, t.document, t.title])
}

function showGallery() {
  if (gallery) return
  closePicker()
  resetDraft()
  search.value = ''
  nativeFade = null
  clearBoard()
  gallery = { detail: null, scrollTop: 0, helpOnly: false }
  // Making the browser inert releases the field editor. Remember the
  // control, never a copy of the user's reply, for this exact dialog only.
  if (dialogKey && human()) {
    const target = $('site').contains(document.activeElement) ? document.activeElement : initialDialogControl()
    gallery.dialog = { key: dialogKey, target }
  }
  changeScreen()
  layout()
  renderCards()
  $('cards').scrollTop = 0
  focusBoard(current?.profileId)
}

function focusBoard(key) {
  if (create.open || removal.open) return
  const cards = [...$('cards').querySelectorAll('button:enabled')]
  const target = cards.find(button => button.dataset.key === key) || cards[0] ||
    (gallery.detail ? $('back-profiles') : $('gallery-profile'))
  target.focus({ preventScroll: true })
  target.scrollIntoView({ block: 'nearest' })
}

// Browsing a profile never selects a workspace. A new visit to the same
// profile must also invalidate the previous visit's pending screenshots.
function browseProfile(id) {
  const group = groups.get(id)
  if (!gallery || gallery.detail || !group) return
  const visit = { id, eligible: new Map(), images: new Map(), loading: true }
  for (const row of group.rows) {
    const key = previewKey(row)
    if (key) visit.eligible.set(row.profile, key)
  }
  gallery.scrollTop = $('cards').scrollTop
  gallery.detail = visit
  clearBoard()
  renderCards()
  $('cards').scrollTop = 0
  focusBoard(destination(group)?.profile)
  enter($('cards'), 'workspaces', 'translateX(6px)')
  if (!gallery.helpOnly) loadPreviews(visit)
}

function loadPreviews(visit) {
  if (visit.requested || !visit.eligible.size) return
  visit.requested = true
  host.perform({ op: 'overview', profile: visit.id }).then(images => {
    if (gallery?.detail !== visit) return
    for (const [key, expected] of visit.eligible) {
      const row = workspaces.get(key)
      if (!row || previewKey(row) !== expected || !Object.hasOwn(images, key)) continue
      const image = images[key]
      const t = active(row)
      if (image?.generation === row.generation && image.id === t.id &&
          image.title === t.title && typeof image.jpeg === 'string') {
        visit.images.set(key, image.jpeg)
      }
    }
  }).catch(() => {
    // A missing preview must never prevent choosing the workspace.
  }).finally(() => {
    if (gallery?.detail !== visit) return
    visit.loading = false
    renderCards()
  })
}

function discardDetail() {
  gallery.detail?.eligible.clear()
  gallery.detail?.images.clear()
  gallery.detail = null
  for (const image of $('cards').querySelectorAll('.preview img')) image.parentElement.replaceChildren()
}

function backToProfiles() {
  const id = gallery?.detail?.id
  if (!id) return
  discardDetail()
  clearBoard()
  renderCards()
  $('cards').scrollTop = gallery.scrollTop
  focusBoard(groups.has(id) ? id : current?.profileId)
  enter($('cards'), 'profiles', 'translateX(-6px)')
}

function backFromGallery() {
  if (document.activeElement === boardSearch && (boardSearch.value || gallery.helpOnly)) {
    gallery.helpOnly = false
    clearBoardSearch()
    return
  }
  if (gallery.detail) backToProfiles()
  else leaveGallery()
}

function leaveGallery(focus = true, destination = current) {
  if (!gallery) return
  const dialog = gallery.dialog
  discardDetail()
  gallery = null
  boardSearch.value = ''
  preparePageFade(destination)
  changeScreen()
  if (focus) render(true)
  if (dialog && destination?.profile === state.selected && dialog.key === dialogKey && human() &&
      !dialog.target.hidden && !dialog.target.disabled && !overlays()) {
    dialog.target.focus({ preventScroll: true })
  }
}

function workspaceCard(p, visit) {
  const status = statusOf(p)
  const t = active(p)
  const card = node('button', 'card ' + status.mode)
  card.dataset.key = p.profile
  const preview = node('span', 'preview')
  const shot = visit.images.get(p.profile)
  if (shot) {
    const img = node('img')
    img.alt = ''
    img.src = 'data:image/jpeg;base64,' + shot
    const glow = node('span', 'agent-glow')
    glow.setAttribute('aria-hidden', 'true')
    preview.append(img, glow)
  } else {
    let message = [status.symbol, status.label]
    if (p.control === 'human') message = ['private', text('Private while in use')]
    else if (p.control === 'help_requested') message = ['help', text('Check requested')]
    else if (p.public_search && !p.open && !p.error) message = ['offline', text('Reopen from the launcher')]
    else if (t?.start) message = ['new', text('New tab')]
    else if (p.open && !p.error && p.control === 'agent') {
      message = ['globe', text(visit.loading && visit.eligible.has(p.profile) ? 'Loading preview…' : 'No preview')]
    }
    if (p.control === 'help_requested') {
      const assistant = node('span', 'sora')
      assistant.dataset.pose = 'review'
      assistant.setAttribute('aria-hidden', 'true')
      preview.append(assistant)
    }
    preview.append(icon(message[0]), node('span', '', message[1]))
  }
  const footer = node('footer')
  const caption = p.profileId + ' · ' + tabCount(p)
  const statusNode = node('span')
  statusBadge(statusNode, p)
  const meta = node('span', 'card-state')
  if (p === current && access.canSelect) {
    card.setAttribute('aria-current', 'true')
    const selected = node('span', 'selected')
    selected.append(icon('check'), text('Current'))
    meta.append(selected)
  }
  meta.append(statusNode)
  footer.append(workspaceDetails(p, tabCount(p)), meta)
  card.append(preview, footer)
  card.setAttribute('aria-label', [p.profileId, displayName(p), tabCount(p), status.label].join(' · '))
  card.title = [displayName(p), caption, status.label].join(' · ')
  card.disabled = !workspaceAction(p)
  card.onclick = () => choose(p)
  return card
}

function profileCard(group, inUse, closed) {
  const id = group.id
  const card = node('button', 'profile-card')
  card.dataset.key = id
  const top = node('span', 'profile-top')
  top.append(avatar(group))
  if (inUse) {
    card.setAttribute('aria-current', 'true')
    const marker = node('span', 'in-use')
    marker.append(icon('check'), text('In use'))
    top.append(marker)
  }
  top.append(icon('forward'))
  const kind = group.publicSearch ? 'Public search only' : group.agent ? 'Agent profile' : 'Regular profile'
  const summary = node('span', 'profile-summary')
  summary.append(node('span', '', workspaceCount(group.rows.length)))
  if (group.requests) {
    const count = text(group.requests === 1 ? '{0} help request' : '{0} help requests', group.requests)
    summary.append(node('span', 'badge', count))
  } else if (closed) summary.append(node('span', 'closed-note', text('All closed')))
  card.append(top, details(id, text(kind)), summary)
  card.onclick = () => browseProfile(id)
  return card
}

function setLabel(el, value) {
  if (el.textContent !== value) el.textContent = value
}

function renderBoardHeader(group) {
  $('overview-brand').hidden = Boolean(group)
  $('back-profiles').hidden = !group
  $('gallery-profile').hidden = Boolean(group)
  $('gallery-workspace').hidden = !group?.canCreate
  $('manage-deletion').hidden = !group
  $('manage-deletion').disabled = Boolean(profileBusy)
  $('gallery-profile').disabled = $('gallery-workspace').disabled = Boolean(profileBusy)
  $('leave-overview').querySelector('kbd').hidden = Boolean(group)
  setLabel($('overview-title'), group ? text('Workspaces in {0}', group.id) : text('All profiles'))
  const count = group ? workspaceCount(group.rows.length) :
    text(groups.size === 1 ? '{0} profile' : '{0} profiles', groups.size) + ' · ' + workspaceCount(workspaces.size)
  setLabel($('overview-count'), count)
  const scope = group?.publicSearch ? text('Public search only') + ' · ' + text('Guest session') :
    text('Workspaces in the same profile share sign-ins.')
  setLabel($('board-hint'), group ? scope : '')
  $('overview-current').hidden = !current
  if (current) {
    setLabel($('current-label'), text(access.canSelect ? 'Current workspace' : 'Last selection'))
    const location = current.profileId + '  ›  ' + displayName(current)
    setLabel($('current-location'), location)
    $('current-location').title = location
    statusBadge($('current-status'), current)
  }
}

const cardKeys = new WeakMap()
function renderCards() {
  const visit = gallery.detail
  const group = groups.get(visit?.id)
  if (visit && !group) return backToProfiles()
  const list = $('cards')
  const focused = list.contains(document.activeElement) && document.activeElement
  renderBoardHeader(group)
  const existing = new Map([...list.children].map(el => [el.dataset.key, el]))
  function reuse(key, fields, make) {
    const version = JSON.stringify(fields)
    const prior = existing.get(key)
    if (prior && cardKeys.get(prior) === version) return prior
    const card = make()
    cardKeys.set(card, version)
    return card
  }
  const query = boardSearch.value.trim()
  const filtered = Boolean(query || gallery.helpOnly)
  const matches = g => workspaceModel.boardMatches(g, query, gallery.helpOnly, workspaceName)
  $('clear-board').hidden = !boardSearch.value
  $('help-only').setAttribute('aria-pressed', String(gallery.helpOnly))
  if (!visit) {
    const shown = [...groups.values()].filter(g => !filtered || matches(g).visible)
    syncRows(list, shown.map(g => {
      const inUse = current?.profileId === g.id && access.canSelect
      const closed = g.rows.length > 0 && g.rows.every(row => !row.open && !row.error)
      return reuse(g.id, [g.color, g.agent, g.publicSearch, g.rows.length, g.requests, inUse, closed],
        () => profileCard(g, inUse, closed))
    }))
  } else {
    for (const [key, expected] of visit.eligible) {
      const row = workspaces.get(key)
      if (!row || previewKey(row) !== expected) {
        visit.eligible.delete(key)
        visit.images.delete(key)
      }
    }
    const rows = filtered ? matches(group).rows : group.rows
    syncRows(list, rows.map(p => {
      const t = active(p)
      return reuse(p.profile, [sessionKey(p), displayName(p), p.open, p.error, p.control, p.tabs.length,
        t?.id, t?.start, p === current, p.public_search,
        visit.loading && visit.eligible.has(p.profile), visit.images.has(p.profile)], () => workspaceCard(p, visit))
    }))
  }
  const count = list.childElementCount
  const total = group ? group.rows.length : groups.size
  setLabel($('board-matches'), filtered ? text('{0} shown', count + '/' + total) : '')
  $('empty-list').hidden = count > 0
  if (!count) {
    const empty = group ? 'No workspaces yet' : 'No profiles yet'
    const missing = group ? 'No matching workspaces' : 'No matching profiles'
    setLabel($('empty-list').querySelector('p'), text(filtered ? missing : empty))
  }
  if (focused && focused !== document.activeElement) {
    if (count) focusBoard(focused.dataset.key)
    else boardSearch.focus()
  }
}

function filterBoard() {
  if (!gallery) return
  renderCards()
  $('cards').scrollTop = 0
  if (gallery.detail && !gallery.helpOnly) loadPreviews(gallery.detail)
}

function clearBoardSearch() {
  boardSearch.value = ''
  boardSearch.focus()
  filterBoard()
}

boardSearch.oninput = filterBoard
$('clear-board').onclick = clearBoardSearch
$('help-only').onclick = () => {
  gallery.helpOnly = !gallery.helpOnly
  filterBoard()
}
overview.addEventListener('keydown', event => {
  if (!gallery || event.isComposing || event.repeat || event.altKey || event.metaKey || event.ctrlKey) return
  if (event.target === boardSearch) {
    if (event.key === 'ArrowDown' || event.key === 'Enter') {
      event.preventDefault()
      $('cards').querySelector('button:enabled')?.focus()
    }
  } else if (event.key === '/') {
    event.preventDefault()
    boardSearch.focus()
    boardSearch.select()
  }
})

// A missing profile ID must never default to the active workspace's parent.
function newEntry(profileId) {
  if (create.open || profileBusy) return
  const workspace = profileId !== null
  const group = groups.get(profileId)
  if (workspace && !group?.canCreate) return
  closePicker()
  creatingIn = profileId
  $('create-title').textContent = text(workspace ? 'New Workspace' : 'New Profile')
  $('create-parent').hidden = !workspace
  if (workspace) {
    avatar(group, $('create-avatar'))
    $('create-profile').textContent = profileId
  }
  $('create-label').textContent = text(workspace ? 'Workspace name' : 'Profile ID')
  $('create-scope').textContent = workspace ? text('Shares sign-ins with {0}. Tabs and control stay separate.', profileId) :
    text('This profile keeps sign-ins and site data separate.')
  $('profile-id').placeholder = text(workspace ? 'Workspace name' : 'Profile ID, e.g. work')
  $('profile-id').value = ''
  validateEntry()
  create.showModal()
  layout()
  enter(create, 'dialog', 'translateY(5px) scale(.985)', 170)
}

function validateEntry() {
  const value = $('profile-id').value
  const group = groups.get(creatingIn)
  let valid, duplicate, label
  if (creatingIn !== null) {
    const name = value.trim()
    valid = group?.canCreate && name && [...name].length <= 80 && !/\p{Cc}/u.test(name)
    label = !group?.canCreate ? 'Workspace unavailable' : valid && group.names.has(name.normalize()) ? 'Identical names are distinguished by workspace ID.' :
      value && !valid ? 'Invalid workspace name' : ''
  } else {
    valid = /^[a-z0-9][a-z0-9_-]{0,39}$/.test(value)
    duplicate = valid && groups.has(value)
    label = duplicate ? 'This profile ID is already in use.' :
      'Use 1–40 lowercase letters, digits, hyphens or underscores.\nStart with a letter or digit.'
  }
  $('rules').textContent = text(label)
  $('rules').hidden = !label
  $('rules').classList.toggle('invalid', Boolean(value && (!valid || duplicate)))
  $('confirm').disabled = !valid || duplicate
}

function confirmEntry() {
  validateEntry()
  if ($('confirm').disabled) return
  const name = $('profile-id').value.trim()
  const group = groups.get(creatingIn)
  create.close()
  leaveGallery(false, null)
  if (group) profileAction('createWorkspace', group.id, name)
  else if (creatingIn === null) profileAction('create', name)
}

function showMenu() {
  if (profileBusy) return
  menu.showModal()
  $('more').setAttribute('aria-expanded', 'true')
  layout()
  enter(menu, 'menu', 'translateY(-4px) scale(.985)', 150)
}

async function copyCommand() {
  const profile = current?.profile
  if (!profile || current.error) return
  const scope = sessionKey(current)
  try {
    await host.perform({ op: 'copy', profile })
    if (scope !== sessionKey(current)) return
    copied = scope
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copied = null
      renderCopy()
    }, 1800)
    renderCopy()
  } catch (reason) {
    if (scope === sessionKey(current)) report(reason)
  }
}

function renderCopy() {
  const success = copied === sessionKey(current)
  if (painted.copy === success) return
  painted.copy = success
  greeting()
  $('copy').replaceChildren(icon(success ? 'check' : 'copy'), node('span', '', text(success ? 'Copied' : 'Copy MCP Command')))
  $('more').replaceChildren(icon(success ? 'check' : 'more'))
  hint($('more'), text(success ? 'Copied' : 'Workspace menu'))
  if (success) {
    const button = $('start').hidden ? $('more') : $('copy')
    enter(button.querySelector('.glyph'), 'copy', 'rotate(-12deg) scale(.65)', 180)
  }
}

function initialDialogControl() {
  const kind = current.dialog.kind
  return kind === 'prompt' ? $('response') : kind === 'beforeunload' ? $('cancel') : $('accept')
}

function siteDialog() {
  const site = $('site')
  const dialog = current?.dialog
  const key = dialog && tab ? JSON.stringify([tabKey(), dialog.id, Boolean(human())]) : null
  const opened = site.hidden && key
  site.hidden = !key
  for (const el of [$('response'), $('cancel'), $('accept')]) el.disabled = !human() || replying === key
  if (dialogKey !== key) {
    dialogKey = key
    $('response').value = ''
    $('site-message').textContent = ''
    if (!key) return stopMotion(site)
    $('site-message').textContent = dialog.message
    $('site-message').hidden = !dialog.message
    const leave = dialog.kind === 'beforeunload'
    $('site-title').textContent = text('Website dialog')
    $('leave').hidden = !leave
    $('site-help').hidden = human()
    $('accept').textContent = text(leave ? 'Leave page' : 'OK')
    $('cancel').textContent = text(leave ? 'Stay on page' : 'Cancel')
    $('response').hidden = !human() || dialog.kind !== 'prompt'
    $('accept').hidden = !human()
    $('cancel').hidden = !human() || dialog.kind === 'alert'
    if (human() && !overlays() && picker.hidden) initialDialogControl().focus()
    if (opened) enter(site, 'dialog', 'translateY(4px) scale(.99)', 170)
  }
}

function answer(accept) {
  const dialog = current?.dialog
  if (!human() || !dialog || !dialogKey || replying === dialogKey || overlays()) return
  const key = dialogKey
  replying = key
  const fields = { id: dialog.id, accept }
  if (accept && dialog.kind === 'prompt') fields.text = $('response').value
  siteDialog()
  request('dialog', fields).catch(reason => {
    if (dialogKey === key) report(reason)
  }).finally(() => {
    if (replying !== key) return
    replying = null
    siteDialog()
  })
}

function greeting() {
  const art = $('greeting')
  const typing = document.activeElement === address && address.value.length > 0
  const pose = copied === sessionKey(current) ? 'done' : typing ? 'listen' : 'hello'
  if (art.dataset.pose !== pose) art.dataset.pose = pose
}

function renderStart() {
  const start = $('start')
  start.hidden = !(canDisplay() && tab?.start && !current.dialog)
  const closed = current && !current.open && !current.error && !profileBusy
  $('closed').hidden = !closed
  $('reopen').hidden = !closed || !access.canReopen
  $('launcher-note').hidden = !closed || !current.public_search
  $('closed-name').textContent = closed ? current.profileId + ' · ' + displayName(current) : ''
  $('loading').hidden = closed || Boolean(tab && canDisplay() && (!draft || tab.start)) || Boolean(current?.dialog)
  $('loading-text').textContent = text(current?.error ? 'Page unavailable' :
    profileBusy || !current ? 'Opening workspace…' : 'Loading page…')
  $('loading').firstElementChild.hidden = Boolean(current?.error)
  if (start.hidden) return
  greeting()
  $('start-name').textContent = current.profileId + ' · ' + displayName(current)
  const button = $('start-action')
  button.hidden = !access.canControl
  $('visitor-note').hidden = !current.public_search
  button.disabled = !canUse()
  const owner = current.control === 'human'
  if (painted.start === owner) return
  painted.start = owner
  button.classList.toggle('entry', owner)
  button.classList.toggle('primary', !owner)
  button.replaceChildren(icon(owner ? 'globe' : 'mouse'), node('span', '', text(owner ? 'Enter a web address' : 'Take Control')))
  if (owner) button.append(node('kbd', '', keys('⌘L', 'Ctrl+L')))
}

function render(focus = false) {
  finishDraft()
  renderError()
  const locked = !interactive()
  $('toggle').setAttribute('aria-expanded', String(!collapsed))
  $('back').disabled = locked || !tab?.canGoBack
  $('forward').disabled = locked || !tab?.canGoForward
  $('reload').disabled = locked || (tab?.start && !tab?.loading)
  if (painted.loading !== Boolean(tab?.loading)) {
    painted.loading = Boolean(tab?.loading)
    $('reload').replaceChildren(icon(painted.loading ? 'close' : 'reload'))
    hint($('reload'), text(painted.loading ? 'Stop loading' : 'Reload'))
  }
  address.readOnly = !(human() && tab && !current.dialog)
  $('go').disabled = address.readOnly
  if (!draft && !submission && document.activeElement !== address) address.value = actualAddress()
  const port = current?.mcp_port
  $('mcp').hidden = !(canDisplay() && Number.isInteger(port) && port > 0 && port <= 65535)
  if (!$('mcp').hidden) {
    $('mcp').textContent = 'MCP · ' + port
    hint($('mcp'), text('MCP is available on 127.0.0.1:{0}', port))
  }
  statusBadge($('status'), current)
  $('control').disabled = Boolean(profileBusy || !(access?.canControl || access?.canReopen))
  $('control').textContent = text(!current?.open ? 'Open Workspace' : current.control === 'human' ? 'Return to Agent' : 'Take Control')
  if (current?.public_search) $('control').textContent = text('Public search only')
  $('menu-quit').disabled = !canUse()
  $('menu-copy').disabled = Boolean(!current || current.error)
  $('more').disabled = Boolean(profileBusy)
  $('menu-workspace').disabled = $('menu-profiles').disabled = !current
  $('help').hidden = !current?.help
  const helpText = current?.help || ''
  if (painted.help !== helpText) {
    painted.help = helpText
    $('help').querySelector('.message').textContent = helpText
    if (helpText) enter($('help'), 'help', 'translateY(-4px)')
    else stopMotion($('help'))
  }
  renderSwitches()
  renderCopy()
  renderTabs()
  renderStart()
  siteDialog()
  if (gallery) renderCards()
  if (create.open) validateEntry()
  if (focus && !overlays() && picker.hidden && tab?.start && !draft && human() && document.activeElement !== search) focusAddress()
  layout(focus)
}

function update(next) {
  const before = current
  const last = tab
  state = next
  const catalog = workspaceModel.build(state.workspaceRows, workspaceName)
  groups = catalog.groups
  workspaces = catalog.workspaces
  for (const [id, key] of lastWorkspace) {
    if (!workspaces.has(key)) lastWorkspace.delete(id)
  }
  current = workspaces.get(state.selected)
  access = current && workspaceModel.capabilities(current)
  tab = active(current)
  if (current?.open && !current.error) lastWorkspace.set(current.profileId, current.profile)
  if (!painted.initialized) {
    painted.initialized = true
    localize()
  }
  if ((state.error || current?.notice) !== dismissed) dismissed = null
  const switched = before?.profile !== current?.profile || before?.generation !== current?.generation
  const ownership = before?.control !== current?.control || before?.turn !== current?.turn
  const changedTab = last?.id !== tab?.id
  const changedDoc = changedTab || last?.document !== tab?.document || last?.start !== tab?.start
  const wasDrafting = Boolean(draft)
  if (switched || before?.open !== current?.open) {
    search.value = ''
    search.blur()
    closePicker()
    dismissed = null
    painted.help = null
    error = null
    if (menu.open) menu.close()
  }
  if (switched || ownership || current?.error || current?.dialog || (changedTab && !draft)) resetDraft()
  if (changedDoc) submission = null
  render(!wasDrafting && (switched || changedDoc || ownership || Boolean(before?.dialog && !current?.dialog)))
  if (before && current && before.profile !== current.profile) {
    enter($('workspace').querySelector('.details'), 'workspace', 'translateX(-4px)')
    if (before.profileId !== current.profileId) enter($('account-avatar'), 'profile', 'scale(.85)', 170)
  }
}

$('workspace').onclick = () => openPicker('workspace')
$('account').onclick = () => openPicker('account')
$('all-profiles').onclick = $('show-all').onclick = showGallery
$('gallery-profile').onclick = $('add-profile').onclick = () => newEntry(null)
$('gallery-workspace').onclick = () => newEntry(gallery?.detail?.id)
$('manage-deletion').onclick = () => removal.show(groups.get(gallery?.detail?.id))
$('back-profiles').onclick = backToProfiles
$('add-workspace').onclick = () => newEntry(current?.profileId)
$('leave-overview').onclick = () => leaveGallery()
$('toggle').onclick = $('start-sidebar').onclick = toggleSidebar
$('clear-search').onclick = clearSearch
$('back').onclick = () => pageAction('back')
$('forward').onclick = () => pageAction('forward')
$('reload').onclick = () => pageAction(tab?.loading ? 'stop' : 'reload')
$('go').onclick = submitAddress
$('new-tab').onclick = newTab
$('start-action').onclick = () => human() ? focusAddress() : returnOrTake()
$('control').onclick = returnOrTake
$('reopen').onclick = () => {
  if (access?.canReopen) profileAction('open')
}
$('switch-profile').onclick = nextProfile
$('copy').onclick = copyCommand
$('more').onclick = showMenu
$('menu-overview').onclick = () => { menu.close(); showGallery() }
$('menu-workspace').onclick = () => { menu.close(); newEntry(current?.profileId) }
$('menu-profiles').onclick = () => { menu.close(); openPicker('account') }
$('menu-new').onclick = () => { menu.close(); newEntry(null) }
$('menu-copy').onclick = () => { menu.close(); copyCommand() }
$('menu-quit').onclick = () => { menu.close(); profileAction('quit') }
menu.onclose = () => {
  if (menu.open) return
  stopMotion(menu)
  $('more').setAttribute('aria-expanded', 'false')
  layout(true)
}
menu.onclick = event => { if (event.target === menu) menu.close() }
$('profile-id').oninput = validateEntry
$('profile-id').onkeydown = event => {
  if (event.key === 'Enter' && !event.isComposing && !event.repeat) {
    event.preventDefault()
    confirmEntry()
  }
}
$('confirm').onclick = confirmEntry
$('abort').onclick = () => create.close()
create.onclose = () => {
  if (create.open) return
  stopMotion(create)
  if (gallery && !overview.contains(document.activeElement)) focusBoard(gallery.detail ? current?.profile : current?.profileId)
  layout(true)
}
$('dismiss').onclick = () => {
  error = null
  dismissed = state.error || current?.notice
  render(true)
}
$('cancel').onclick = () => answer(false)
$('accept').onclick = () => answer(true)
$('response').onkeydown = e => {
  if (e.key === 'Enter' && !e.isComposing && !e.repeat) answer(true)
}
document.addEventListener('keydown', event => {
  if (event.key !== 'Escape' || event.isComposing || menu.open || create.open || removal.open) return
  if (event.repeat) return
  if (!picker.hidden) closePicker(true)
  else if (gallery) backFromGallery()
  else if (current?.dialog && current.dialog.kind !== 'alert' && $('site').contains(event.target)) answer(false)
})
$('tabs').addEventListener('wheel', event => {
  if (collapsed && !event.deltaX && event.deltaY) {
    event.preventDefault()
    $('tabs').scrollLeft += event.deltaY
  }
}, { passive: false })

host.onShortcut(action => {
  if (removal.open) {
    if (action === 'escape') removal.close()
    return
  }
  if (action === 'escape') {
    if (menu.open) return menu.close()
    if (create.open) return create.close()
    if (!picker.hidden) return closePicker(true)
    if (gallery) return backFromGallery()
    if (document.activeElement === address) {
      resetDraft()
      return render(true)
    }
    if (document.activeElement === search) {
      if (search.value) return clearSearch()
      search.blur()
      return layout(true)
    }
    if (current?.dialog && current.dialog.kind !== 'alert' && $('site').contains(document.activeElement)) answer(false)
    return
  }
  if (menu.open || create.open) return
  closePicker()
  if (action === 'overview') return gallery ? backFromGallery() : showGallery()
  if (action === 'nextProfile') return nextProfile()
  if (gallery || profileBusy) return
  switch (action) {
    case 'location': return focusAddress()
    case 'new': return newTab()
    case 'close': if (tab) pageAction('close', { target: tab.id }); break
    case 'back': if (tab?.canGoBack) pageAction('back'); break
    case 'forward': if (tab?.canGoForward) pageAction('forward'); break
    case 'reload': if (!tab?.start) pageAction('reload'); break
    case 'sidebar': return toggleSidebar()
    case 'search':
      if (collapsed) toggleSidebar()
      search.focus()
      search.select()
      break
    case 'nextTab': return cycleTab(1)
    case 'prevTab': return cycleTab(-1)
  }
})
host.onState(update)
