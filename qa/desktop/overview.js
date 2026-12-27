'use strict'

// The fixture runs the packaged renderer in an ordinary, isolated web tab.
// Its bridge records intent. X11 separately exercises real input and IPC.
;(() => {
  const check = (condition, message) => {
    if (!condition) throw new Error(message)
  }
  const fail = reason => { document.title = 'Overview QA failed — ' + reason }
  window.addEventListener('error', event => fail(event.message))
  check(!window.budeul && typeof require === 'undefined', 'unexpected native access')
  let update, shortcut, remove
  const calls = [], previews = []
  window.budeul = {
    onState(fn) { update = fn },
    onShortcut(fn) { shortcut = fn },
    layout() {},
    async perform(command) {
      if (command.op === 'overview') return new Promise(resolve => previews.push({ profile: command.profile, resolve }))
      calls.push(command)
      if (command.op === 'delete') return remove(command)
      return {}
    }
  }
  const find = selector => document.querySelector(selector)
  const count = selector => document.querySelectorAll(selector).length
  const card = key => find('#cards [data-key="' + key + '"]')
  const flush = () => new Promise(resolve => setTimeout(resolve, 0))
  function row(profileId, workspace = 'default', fields = {}) {
    const profile = workspace === 'default' ? profileId : profileId + '/' + workspace
    return {
      profile, profileId, workspace, name: workspace, open: true, control: 'agent',
      generation: 'fixture-' + profile, turn: 1, tabs: [{ id: 't1', active: true, start: true }], ...fields
    }
  }
  function show(workspaceRows, selected = 'default') {
    update({ workspaceRows, selected, labels: fixtureLabels, ko: true, platform: 'linux' })
  }
  function tabSearch() {
    const tabs = [
      { id: 't1', active: true, document: 1, title: '버들', url: 'https://one.example/' },
      { id: 't2', document: 2, title: '버들', url: 'https://two.example/private?q=secret' },
      { id: 't3', document: 3, title: '다른 탭', url: 'https://elsewhere.invalid/' }
    ]
    const current = row('default', 'default', { control: 'human', tabs })
    const other = row('work', 'default', { tabs: [tabs[0]] })
    show([current, other])
    shortcut('search')
    const input = find('#search')
    const type = value => {
      input.value = value
      input.dispatchEvent(new Event('input'))
    }
    const key = (key, init) => input.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, ...init }))
    type('버들 EXAMPLE')
    check(find('#tab-count').textContent === '2/3' && count('#tabs .tab') === 2, 'tab scope or count')
    check(find('#tabs').textContent.includes('two.example') && !find('#tabs').textContent.includes('secret'), 'host label')
    key('ArrowDown')
    key('Enter', { isComposing: true })
    check(!calls.length && find('#tabs .candidate')?.dataset.id === 't2', 'composition or navigation')
    show([{ ...current, tabs: [tabs[1], tabs[0], tabs[2]] }, other])
    check(find('#tabs .candidate')?.dataset.id === 't2', 'selection lost on refresh')
    key('Enter')
    check(!input.value && calls.length === 1 && calls[0].op === 'focus' && calls[0].target === 't2', 'search target')
    calls.length = 0
    show([{ ...current, control: 'agent', turn: 2 }, other])
    shortcut('search')
    type('secret')
    check(!count('#tabs .tab'), 'query leak')
    type('two.example')
    key('Enter')
    check(!calls.length, 'search switched an agent tab')
    key('Escape')
    check(!input.value && count('#tabs .tab') === 3, 'reset search')
    key('Escape')
  }
  async function checkDeletion(local) {
    const closed = { open: false, tabs: [], generation: null, control: null }
    const rows = [local, row('work'), row('work', 'one', { ...closed, name: '<img src=x>' }),
      row('work', 'two', closed), row('work', 'active'), row('visit', 'default', { ...closed, public_search: true })]
    const sheet = find('#removal')
    const confirm = find('#removal-confirm')
    const menu = find('#manage-deletion')
    const cancel = find('#removal-cancel')
    const profile = find('#remove-profile')
    const all = find('#remove-closed')
    const token = 'd'.repeat(64)
    remove = async command => {
      const { profile, target, id } = command
      const entries = rows.filter(r => r.profileId === profile && !r.open && r.workspace !== 'default' &&
        (target !== 'workspace' || r.workspace === id))
      return { profile, count: entries.length, workspaces: entries, deleted: command.confirm === token, confirm: token }
    }
    show(rows)
    shortcut('overview')
    check(menu.hidden, 'no cross-profile deletion')
    card('work').click()
    const input = find('#board-search')
    input.value = 'one'
    input.dispatchEvent(new Event('input'))
    check(count('.card') === 1, 'filter before bulk review')
    menu.click()
    check(sheet.open && count('#removal-items li') === 2 && !find('#removal-items img'), 'closed list and untrusted name')
    check(profile.disabled && document.activeElement === cancel, 'busy profile or unsafe default focus')
    find('#removal-items button').click()
    await flush()
    check(!confirm.hidden && document.activeElement === cancel && count('#removal-items li') === 1, 'review one deletion')
    check(calls[0].id === 'one' && calls[0].profile === 'work' && !calls[0].confirm, 'wrong deletion intent')
    shortcut('escape')
    check(!sheet.open && calls.length === 1 && !find('#overview').hidden, 'cancel did not stay on the board')
    menu.click()
    all.click()
    await flush()
    check(!Object.hasOwn(calls[1], 'id'), 'bulk removal carried a workspace ID')
    check(count('#removal-items li') === 2 && find('#removal-scope').textContent.includes('로그인 정보는 유지'), 'filtered batch')
    show(rows, 'work/active')
    confirm.click()
    confirm.click()
    await flush()
    check(!sheet.open && calls.length === 3 && calls[2].profile === 'work' &&
      calls[2].target === 'closed' && calls[2].confirm === token, 'bulk submit changed target or repeated')
    input.value = ''
    input.dispatchEvent(new Event('input'))
    find('#back-profiles').click()
    card('visit').click()
    menu.click()
    check(!profile.disabled && all.hidden, 'empty visitor profile')
    profile.click()
    await flush()
    check(!Object.hasOwn(calls.at(-1), 'id'), 'profile removal carried a workspace ID')
    check(!confirm.hidden && find('#removal-scope').textContent.includes('사이트 데이터'), 'missing sign-in warning')
    cancel.click()
    shortcut('escape')
    card('default').click()
    menu.click()
    check(find('#removal-profile-action').hidden && all.hidden, 'protected default')
    cancel.click()
    shortcut('escape')
    shortcut('escape')
    calls.length = previews.length = 0
  }

  async function exercise() {
    const logos = document.querySelectorAll('.brand img')
    check(logos.length === 2, 'missing start or overview icon')
    for (const img of logos) {
      check(img.complete && img.getAttribute('src') === 'icon.svg' && img.naturalWidth > 0,
        'brand icon failed to load in ' + img.closest('main').id)
    }
    tabSearch()
    await checkDeletion(row('default'))
    const web = { tabs: [{ id: 't1', active: true, document: 1, title: 'Example', url: 'https://example.invalid/' }] }
    const local = row('default', 'default', web)
    const guest = { public_search: true }
    const closed = { ...guest, open: false, generation: null, control: null, tabs: [] }
    const catalog = [local, row('map', 'default', closed), row('map', 'thread-1', guest),
      row('shop', 'default', closed), row('shop', 'thread-1', closed)]
    show(catalog, 'map/thread-1')
    check(find('#control').disabled && find('#start-action').hidden && find('#menu-workspace').hidden, 'visitor actions')
    find('#workspace').click()
    check(count('#choices .choice') === 1 && find('#add-workspace').hidden, 'visitor picker')
    find('#all-profiles').click()
    check(find('#overview-count').textContent === '프로필 3개 · 작업 공간 3개', 'internal defaults counted')
    check(count('.profile-card') === 3 && !count('.card') && !previews.length, 'root contains workspaces or previews')
    card('map').click()
    check(count('.card') === 1 && !!card('map/thread-1') && find('#gallery-workspace').hidden, 'single visitor workspace')
    check(find('#overview-title').textContent === 'map의 작업 공간' && !calls.length, 'single workspace was auto-selected')
    shortcut('escape')
    check(document.activeElement === card('map'), 'return to visited profile')
    card('shop').click()
    check(card('shop/thread-1').disabled && find('#gallery-workspace').hidden, 'closed guest')
    check(!find('#board-hint').textContent.includes('로그인 정보를 공유'), 'guest scope')
    show(catalog, 'shop/thread-1')
    check(!count('#cards [aria-current]') && find('#current-label').textContent === '마지막 선택', 'closed marked current')
    shortcut('overview')
    check(!count('#cards [aria-current]') && !!card('shop').querySelector('.closed-note'), 'closed profile marked in use')
    shortcut('escape')
    check(find('#reopen').hidden && !find('#launcher-note').hidden && !calls.length && !previews.length, 'visitor reopen')

    const base = [local, row('study'), row('work', 'default', web)]
    show(base)
    shortcut('overview')
    check(!find('#gallery-profile').hidden && find('#gallery-workspace').hidden, 'profile actions')
    check(find('.profile-card[aria-current]').dataset.key === 'default', 'current default')
    card('work').focus()
    const rows = [...base, row('work', 'alpha', { name: '회의 준비' }),
      row('work', 'beta', { name: '회의 준비', control: 'help_requested', help: 'private notice' })]
    show(rows)
    check(document.activeElement === card('work') && !!card('work').querySelector('.badge'), 'profile focus or help')
    check(find('#overview-count').textContent === '프로필 3개 · 작업 공간 5개' && !previews.length, 'profile totals')
    const filter = find('#board-search')
    const key = key => document.activeElement.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }))
    key('/')
    check(document.activeElement === filter, 'board shortcut')
    filter.value = '준비'
    filter.dispatchEvent(new Event('input'))
    check(count('.profile-card') === 1 && card('work'), 'profile filter')
    find('#help-only').click()
    filter.focus()
    key('Enter')
    check(document.activeElement === card('work') && !calls.length && !previews.length, 'filter switched workspace')
    card('work').click()
    check(count('.card') === 1 && card('work/beta') && !previews.length, 'help filter or preview')
    check(card('work/beta').querySelector('.sora')?.dataset.pose === 'review', 'missing help illustration')
    check(!card('work/beta').title.includes('private notice'), 'private message in tooltip')
    check(find('#board-matches').textContent.includes('1/3'), 'filtered count')
    show(rows.map(r => r.control === 'help_requested' ? { ...r, control: 'agent' } : r))
    check(!count('.card') && !find('#empty-list').hidden && !calls.length, 'stale help filter')
    show(rows)
    filter.focus()
    shortcut('escape')
    check(!filter.value && find('#help-only').getAttribute('aria-pressed') === 'false', 'filter clear')
    check(count('.card') === 3 && !count('.profile-card') && !count('.card[aria-current]'), 'mixed levels or selection')
    check(count('.card .workspace-id') === 2 && count('.card.help_requested') === 1, 'duplicate names or help')
    check(find('#gallery-profile').hidden && !find('#gallery-workspace').hidden, 'workspace actions')
    check(previews.length === 1 && previews[0].profile === 'work' && !calls.length, 'preview scope or side effect')
    find('#back-profiles').click()
    card('work').click()
    const image = { generation: 'fixture-work', id: 't1', title: 'Example',
      jpeg: 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aRXsAAAAASUVORK5CYII=' }
    previews[0].resolve({ work: image })
    await flush()
    check(!count('#cards img'), 'late preview from first visit')
    previews[1].resolve({ work: image })
    await flush()
    check(count('#cards img') === 1 && !calls.length, 'current preview missing')
    show(rows.map(r => r.profile === 'work' ? { ...r, control: 'human', turn: 2 } : r))
    check(!count('#cards img'), 'preview survived takeover')
    find('#gallery-workspace').click()
    show(rows, 'study')
    check(find('#create-profile').textContent === 'work' && find('#create-scope').textContent.includes('work'), 'parent label')
    const input = find('#profile-id')
    input.value = '회의 준비'
    input.dispatchEvent(new Event('input'))
    check(!find('#rules').hidden && !find('#create-scope').hidden, 'duplicate warning hid sign-in scope')
    show([local, row('study')], 'study')
    check(find('#confirm').disabled, 'missing parent')
    show(rows, 'study')
    find('#confirm').click()
    check(calls.length === 1 && calls[0].op === 'createWorkspace' && calls[0].profile === 'work', 'creation target')
  }
  window.addEventListener('load', async () => {
    try {
      await exercise()
      document.title = 'Overview QA passed'
    } catch (error) { fail(error.message) }
  })
})()
