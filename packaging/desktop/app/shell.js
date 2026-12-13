'use strict'

// Only this local document gets the shell bridge. The page is a separate WebContentsView.
// No site text, including titles and dialog prompts, is parsed as markup.
const host = window.budeul
const $ = id => document.getElementById(id)
const address = $('address')
const search = $('search')
const menu = $('menu')
const create = $('create')
let state = { selected: '', profiles: [] }
let current, tab, profileBusy, draft, submission, dialogKey, replying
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
const canUse = () => current?.open && !current.error && !profileBusy
const human = () => canUse() && current.control === 'human'
const interactive = () => human() && tab && !current.dialog && !draft
const titleOf = t => t.start ? text('New tab') :
  (!t.title || t.kind === 'untitled' || t.title === t.url) ? text('Untitled tab') : t.title
const actualAddress = () => (tab && !tab.start ? tab.url : '') || ''
const overlays = () => gallery || create.open || menu.open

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
}

const statuses = {
  agent: ['agent', 'Agent in control'], human: ['human', 'You’re in control'],
  help_requested: ['help', 'Help requested'], paused: ['pause', 'Agent paused'],
  closed: ['offline', 'Browser closed'], unavailable: ['warn', 'Unavailable'],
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
  el.dataset.mode = mode
  el.className = 'status ' + mode
  hint(el, label)
  el.replaceChildren(icon(symbol), node('span', 'state-text', label))
}

// Send device-independent content coordinates. An overlay must hide the native
// surface before DOM elements can be interactive in the same rectangle.
function layout(focus = false) {
  if (!current) {
    lastLayout = null
    return
  }
  const { x, y, width, height } = $('page').getBoundingClientRect()
  const visible = Boolean(canUse() && tab && !tab.start && !draft && !current.dialog && !overlays() && width && height)
  const rect = {
    profile: current.profile, tab: tab?.id, document: tab?.document,
    x: Math.round(x), y: Math.round(y), width: Math.round(width), height: Math.round(height), visible
  }
  const key = JSON.stringify(rect)
  const requestFocus = Boolean(focus && visible && human() && !draft && !(document.activeElement instanceof HTMLInputElement))
  if (lastLayout !== key || requestFocus) {
    lastLayout = key
    host.layout({ ...rect, focus: requestFocus })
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
  $('error').hidden = !message
  $('dismiss').hidden = !error && !alert
  $('error').querySelector('.message').textContent = message ? text(message) : ''
}

function request(op, extra = {}) {
  return host.perform({ op, profile: state.selected, tab: tab?.id, document: tab?.document, ...extra })
}

function profileAction(op, profile = state.selected) {
  if (profileBusy) return
  resetDraft()
  error = null
  profileBusy = op
  render()
  host.perform({ op, profile }).catch(report).finally(() => {
    profileBusy = null
    render(true)
  })
}

function choose(profile) {
  if (profileBusy || profile.error) return
  leaveGallery(false)
  if (profile.profile === state.selected && profile.open) return layout(true)
  profileAction(profile.open ? 'select' : 'open', profile.profile)
}

function returnOrTake() {
  if (!current || profileBusy || current.error) return
  profileAction(!current.open ? 'open' : human() ? 'release' : 'take')
}

function pageAction(op, extra) {
  if (!interactive() || overlays()) return
  const profile = current.profile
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
    if (state.selected === profile && tab?.id === id) report(reason)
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
  const submitted = { profile: current.profile, tab: tab.id, document: tab.document }
  submission = submitted
  const destination = url.includes('://') || url === 'about:blank' ? url : 'https://' + url
  address.blur()
  address.value = destination
  error = null
  renderError()
  request('navigate', { url: destination }).catch(reason => {
    if (submission === submitted) report(reason)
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
  if (!human() || !tab || current.dialog || overlays() || draft.profile !== state.selected) return resetDraft()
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
  const opening = { profile: state.selected, source: tab.id }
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
})
address.addEventListener('blur', () => {
  if (draft) {
    resetDraft()
    render()
  } else if (!submission) address.value = actualAddress()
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

function tabRow(t) {
  const row = node('div', 'tab' + (t.active ? ' active' : ''))
  const title = titleOf(t)
  const pick = node('button', 'pick')
  pick.append(t.loading ? node('span', 'spinner') : icon(t.start ? 'new' : 'globe'), node('bdi', 'clip', title))
  hint(pick, t.active ? text('Active tab, {0}', title) : title)
  if (t.active) pick.setAttribute('aria-current', 'true')
  const close = node('button', 'close-tab')
  close.append(icon('close'))
  hint(close, text('Close tab, {0}', title), t.active ? keys('⌘W', 'Ctrl+W') : '')
  pick.disabled = close.disabled = !interactive()
  pick.onclick = () => pageAction('focus', { target: t.id })
  close.onclick = () => pageAction('close', { target: t.id })
  row.append(pick, close)
  return row
}

function matchingTabs() {
  const query = search.value.trim().normalize().toLowerCase()
  return (current?.tabs || []).filter(t => !query || titleOf(t).normalize().toLowerCase().includes(query))
}

function renderTabs() {
  const tabs = matchingTabs()
  const count = current?.tabs.length || 0
  $('tab-count').textContent = String(count)
  $('clear-search').hidden = !search.value
  $('new-tab').disabled = !interactive()
  const key = JSON.stringify([state.selected, search.value, collapsed, Boolean(interactive()),
    tabs.map(t => [t.id, t.active, titleOf(t), t.loading, t.start])])
  if (key === painted.tabs) return
  painted.tabs = key
  const list = $('tabs')
  list.replaceChildren(...tabs.map(tabRow))
  if (!tabs.length) list.append(node('span', 'no-tabs', text(count ? 'No matching tabs' : 'No open tabs')))
  else if (!search.value) revealActiveTab()
  else list.scrollTop = 0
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
}

search.oninput = renderTabs
search.onkeydown = event => {
  if (event.isComposing) return
  if (event.key === 'Enter') {
    const match = matchingTabs()[0]
    if (match) pageAction('focus', { target: match.id })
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

function nextProfile() {
  const opened = state.profiles.filter(p => p.open && !p.error)
  const index = opened.indexOf(current)
  if (opened.length) choose(opened[(index + 1) % opened.length])
}

function profileRow(profile) {
  const status = statusOf(profile)
  const button = node('button', 'profile ' + status.mode)
  const labels = node('span', 'details')
  labels.append(node('bdi', '', profile.profile), node('span', 'state-text', status.label))
  button.append(node('span', 'avatar', profile.profile[0].toUpperCase()), labels, icon(profile.help ? 'help' : 'forward'))
  hint(button, profile.profile + ' · ' + status.label)
  button.disabled = Boolean(profile.error || profileBusy)
  button.onclick = () => choose(profile)
  return button
}

function renderProfiles() {
  const others = state.profiles.filter(p => p !== current)
  const key = JSON.stringify([profileBusy, others.map(p => [p.profile, statusOf(p).mode, Boolean(p.help)])])
  if (key !== painted.profiles) {
    painted.profiles = key
    $('profiles').replaceChildren(...others.map(profileRow))
    $('other').hidden = !others.length
  }
  const count = others.filter(p => p.control === 'help_requested').length
  $('requests').textContent = String(count)
  $('requests').hidden = !count
  const attention = count ? ', ' + text(count === 1 ? '{0} other profile needs help' : '{0} other profiles need help', count) : ''
  hint($('workspace'), text('Workspaces, {0}', current?.profile || '') + attention, keys('⌘1', 'Ctrl+1'))
  $('switch-profile').hidden = !others.some(p => p.open && !p.error)
}

// Thumbnails live only for a single visit to the gallery. Once a profile or
// document changed, even a return to its previous title cannot revive a shot.
function previewKey(profile) {
  const t = active(profile)
  if (!profile.open || profile.error || profile.control === 'human' || !t || t.start || profile.dialog) return null
  return JSON.stringify([t.id, t.document, t.title, profile.control])
}

function showGallery() {
  if (gallery || profileBusy) return
  resetDraft()
  search.value = ''
  const visit = { eligible: new Map(), images: new Map(), loading: true }
  for (const p of state.profiles) {
    const key = previewKey(p)
    if (key) visit.eligible.set(p.profile, key)
  }
  gallery = visit
  $('browser').hidden = true
  $('overview').hidden = false
  $('overview').scrollTop = 0
  layout()
  renderCards()
  $('leave-overview').focus({ preventScroll: true })
  if (!visit.eligible.size) return
  request('overview').then(images => {
    if (gallery !== visit) return
    for (const p of state.profiles) {
      if (!visit.eligible.has(p.profile) || !Object.hasOwn(images, p.profile)) continue
      const image = images[p.profile]
      const t = active(p)
      if (image?.id === t.id && image.title === t.title && typeof image.jpeg === 'string') {
        visit.images.set(p.profile, image.jpeg)
      }
    }
  }).catch(() => {
    // A missing preview must never prevent choosing the workspace.
  }).finally(() => {
    if (gallery !== visit) return
    visit.loading = false
    renderCards()
  })
}

function leaveGallery(focus = true) {
  if (!gallery) return
  gallery = null
  painted.cards = null
  $('cards').replaceChildren()
  $('overview').hidden = true
  $('browser').hidden = false
  // When selecting another profile, its action owns the next layout. Avoid
  // exposing the old page between dismissing the board and selecting the new one.
  if (focus) render(true)
}

function workspaceCard(p) {
  const name = p.profile
  const status = statusOf(p)
  const t = active(p)
  const card = node('button', 'card ' + status.mode)
  const preview = node('span', 'preview art')
  const shot = gallery.images.get(name)
  if (shot) {
    const img = node('img')
    img.alt = ''
    img.src = 'data:image/jpeg;base64,' + shot
    preview.append(img)
    if (status.mode === 'agent') {
      const glow = node('span', 'agent-glow')
      glow.setAttribute('aria-hidden', 'true')
      preview.append(glow)
    }
  } else {
    let message = [status.symbol, status.label]
    if (p.control === 'human') message = ['private', text('Private while you’re in control')]
    else if (t?.start) message = ['new', text('New tab')]
    else if (p.open && !p.error && !p.help) {
      message = ['globe', text(gallery.loading && gallery.eligible.has(name) ? 'Loading preview…' : 'No preview')]
    }
    preview.append(icon(message[0]), node('span', '', message[1]))
  }
  const footer = node('footer')
  const details = node('span', 'details')
  const count = text(p.tabs.length === 1 ? '{0} tab' : '{0} tabs', p.tabs.length)
  const caption = t ? count + ' · ' + titleOf(t) : (p.error ? text(p.error) : text('Open browser'))
  details.append(node('bdi', 'name', name), node('bdi', 'caption', caption))
  const statusNode = node('span')
  statusBadge(statusNode, p)
  footer.append(node('span', 'avatar', name[0].toUpperCase()), details, statusNode)
  card.append(preview, footer)
  if (name === state.selected) card.setAttribute('aria-current', 'true')
  card.title = p.help || caption
  card.disabled = Boolean(p.error || profileBusy)
  card.onclick = () => choose(p)
  return card
}

function renderCards() {
  const list = $('cards')
  for (const name of gallery.eligible.keys()) {
    if (!state.profiles.some(p => p.profile === name)) {
      gallery.eligible.delete(name)
      gallery.images.delete(name)
    }
  }
  const keys = state.profiles.map(p => {
    if (previewKey(p) !== gallery.eligible.get(p.profile)) {
      gallery.eligible.delete(p.profile)
      gallery.images.delete(p.profile)
    }
    return [p.profile, p.open, p.error, p.help, p.control, p.tabs.length, active(p)?.id, active(p)?.title, active(p)?.start]
  })
  const key = JSON.stringify([keys, state.selected, gallery.loading, gallery.images.size])
  if (painted.cards === key) return
  painted.cards = key
  const focused = [...list.children].indexOf(document.activeElement)
  $('total').textContent = String(state.profiles.length)
  const add = node('button', 'card create-card art')
  add.append(icon('plus'), node('span', '', text('New Profile')))
  add.onclick = newProfile
  list.replaceChildren(...state.profiles.map(workspaceCard), add)
  if (focused !== -1) list.children[focused]?.focus({ preventScroll: true })
}

function newProfile() {
  if (create.open || profileBusy) return
  $('profile-id').value = ''
  validateProfile()
  create.showModal()
  layout()
}

function validateProfile() {
  const id = $('profile-id').value
  const valid = /^[a-z0-9][a-z0-9_-]{0,39}$/.test(id)
  const duplicate = valid && state.profiles.some(p => p.profile === id)
  $('rules').textContent = text(duplicate ? 'This profile ID is already in use.' :
    'Use 1–40 lowercase letters, digits, hyphens or underscores.\nStart with a letter or digit.')
  $('rules').classList.toggle('invalid', Boolean(id && (!valid || duplicate)))
  $('confirm').disabled = !valid || duplicate
}

function confirmProfile() {
  validateProfile()
  if ($('confirm').disabled) return
  const id = $('profile-id').value
  create.close()
  leaveGallery(false)
  profileAction('create', id)
}

function showMenu() {
  if (profileBusy) return
  menu.showModal()
  $('more').setAttribute('aria-expanded', 'true')
  layout()
}

async function copyCommand() {
  const profile = current?.profile
  if (!profile || current.error) return
  try {
    await host.perform({ op: 'copy', profile })
    if (profile !== state.selected) return
    copied = profile
    clearTimeout(copyTimer)
    copyTimer = setTimeout(() => {
      copied = null
      renderCopy()
    }, 1800)
    renderCopy()
  } catch (reason) {
    if (profile === state.selected) report(reason)
  }
}

function renderCopy() {
  const success = Boolean(copied && copied === state.selected)
  if (painted.copy === success) return
  painted.copy = success
  $('copy').replaceChildren(icon(success ? 'check' : 'copy'), node('span', '', text(success ? 'Copied' : 'Copy MCP Command')))
  $('more').replaceChildren(icon(success ? 'check' : 'more'))
  hint($('more'), text(success ? 'Copied' : 'Workspace menu'))
}

function siteDialog() {
  const site = $('site')
  const dialog = current?.dialog
  const key = dialog && tab ? JSON.stringify([state.selected, tab.id, tab.document, dialog.id, Boolean(human())]) : null
  site.hidden = !key
  for (const el of [$('response'), $('cancel'), $('accept')]) el.disabled = !human() || replying === key
  if (dialogKey !== key) {
    dialogKey = key
    $('response').value = ''
    $('site-message').textContent = ''
    if (!key) return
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
    if (human() && !overlays()) (dialog.kind === 'prompt' ? $('response') : leave ? $('cancel') : $('accept')).focus()
  }
}

function answer(accept) {
  const dialog = current?.dialog
  if (!human() || !dialog || !dialogKey || replying || overlays()) return
  const key = dialogKey
  replying = key
  const fields = { id: dialog.id, accept }
  if (accept && dialog.kind === 'prompt') fields.text = $('response').value
  siteDialog()
  request('dialog', fields).catch(reason => {
    if (dialogKey === key) report(reason)
  }).finally(() => {
    replying = null
    siteDialog()
  })
}

function renderStart() {
  const start = $('start')
  start.hidden = !(canUse() && tab?.start && !current.dialog)
  $('loading').hidden = Boolean(tab && canUse() && (!draft || tab.start)) || Boolean(current?.dialog)
  $('loading-text').textContent = text(current?.error ? 'Page unavailable' :
    profileBusy || !current ? 'Opening browser…' :
    !current.open ? 'Open the browser to view this workspace.' : 'Loading page…')
  $('loading').firstElementChild.hidden = Boolean(current && !current.open && !profileBusy)
  if (start.hidden) return
  $('start-name').textContent = current.profile
  const button = $('start-action')
  const owner = Boolean(human())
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
  $('name').textContent = current?.profile || text('Workspaces')
  $('toggle').setAttribute('aria-expanded', String(!collapsed))
  $('back').disabled = locked || !tab?.canGoBack
  $('forward').disabled = locked || !tab?.canGoForward
  $('reload').disabled = locked || (tab?.start && !tab?.loading)
  if (painted.loading !== Boolean(tab?.loading)) {
    painted.loading = Boolean(tab?.loading)
    $('reload').replaceChildren(icon(painted.loading ? 'close' : 'reload'))
    hint($('reload'), painted.loading ? (state.ko ? '불러오기 중지' : 'Stop loading') : text('Reload'))
  }
  address.readOnly = !(human() && tab && !current.dialog)
  $('go').disabled = address.readOnly
  if (!draft && !submission && document.activeElement !== address) address.value = actualAddress()
  const port = current?.mcp_port
  $('mcp').hidden = !(canUse() && Number.isInteger(port) && port > 0 && port <= 65535)
  if (!$('mcp').hidden) {
    $('mcp').textContent = 'MCP · ' + port
    hint($('mcp'), text('MCP is available on 127.0.0.1:{0}', port))
  }
  statusBadge($('status'), current)
  $('control').disabled = Boolean(profileBusy || !current || current.error)
  $('control').textContent = text(!current?.open ? 'Open Browser' : human() ? 'Return to Agent' : 'Take Control')
  $('menu-quit').disabled = !canUse()
  $('menu-copy').disabled = Boolean(!current || current.error)
  $('workspace').disabled = $('add-profile').disabled = $('more').disabled = Boolean(profileBusy)
  $('help').hidden = !current?.help
  const helpText = current?.help || ''
  if (painted.help !== helpText) {
    painted.help = helpText
    $('help').querySelector('.message').textContent = helpText
  }
  renderProfiles()
  renderCopy()
  renderTabs()
  renderStart()
  siteDialog()
  if (gallery) renderCards()
  if (create.open) validateProfile()
  if (focus && !overlays() && tab?.start && !draft && human() && document.activeElement !== search) focusAddress()
  layout(focus)
}

function update(next) {
  const before = current
  const last = tab
  state = next
  current = state.profiles.find(p => p.profile === state.selected)
  tab = active(current)
  if (!painted.initialized) {
    painted.initialized = true
    localize()
  }
  if ((state.error || current?.notice) !== dismissed) dismissed = null
  const switched = before?.profile !== current?.profile
  const ownership = before?.control !== current?.control
  const changedTab = last?.id !== tab?.id
  const changedDoc = changedTab || last?.document !== tab?.document || last?.start !== tab?.start
  const wasDrafting = Boolean(draft)
  if (switched || before?.open !== current?.open) {
    search.value = ''
    error = null
    if (menu.open) menu.close()
  }
  if (switched || ownership || current?.error || current?.dialog || (changedTab && !draft)) resetDraft()
  if (changedDoc) submission = null
  render(!wasDrafting && (switched || changedDoc || ownership || Boolean(before?.dialog && !current?.dialog)))
}

$('workspace').onclick = $('show-all').onclick = showGallery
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
$('switch-profile').onclick = nextProfile
$('add-profile').onclick = newProfile
$('copy').onclick = copyCommand
$('more').onclick = showMenu
$('menu-overview').onclick = () => { menu.close(); showGallery() }
$('menu-new').onclick = () => { menu.close(); newProfile() }
$('menu-copy').onclick = () => { menu.close(); copyCommand() }
$('menu-quit').onclick = () => { menu.close(); profileAction('quit') }
menu.onclose = () => {
  $('more').setAttribute('aria-expanded', 'false')
  layout(true)
}
menu.onclick = event => { if (event.target === menu) menu.close() }
menu.onkeydown = event => {
  if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
  event.preventDefault()
  const buttons = [...menu.querySelectorAll('button:enabled')]
  const step = event.key === 'ArrowDown' ? 1 : -1
  buttons[(buttons.indexOf(document.activeElement) + step + buttons.length) % buttons.length].focus()
}
$('profile-id').oninput = validateProfile
$('profile-id').onkeydown = event => {
  if (event.key === 'Enter' && !event.isComposing) confirmProfile()
}
$('confirm').onclick = confirmProfile
$('abort').onclick = () => create.close()
create.onclose = () => layout(true)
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
  if (event.key !== 'Escape' || event.isComposing || menu.open || create.open) return
  if (gallery) leaveGallery()
  else if (current?.dialog && current.dialog.kind !== 'alert' && $('site').contains(event.target)) answer(false)
})
$('tabs').addEventListener('wheel', event => {
  if (collapsed && !event.deltaX && event.deltaY) {
    event.preventDefault()
    $('tabs').scrollLeft += event.deltaY
  }
}, { passive: false })

host.onShortcut(action => {
  if (action === 'escape') {
    if (menu.open) return menu.close()
    if (create.open) return create.close()
    if (gallery) return leaveGallery()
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
  if (menu.open || create.open || profileBusy) return
  if (action === 'overview') return gallery ? leaveGallery() : showGallery()
  if (action === 'nextProfile') return nextProfile()
  if (gallery) return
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
