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
  let update, shortcut
  const calls = [], previews = []
  window.budeul = {
    onState(fn) { update = fn },
    onShortcut(fn) { shortcut = fn },
    layout() {},
    async perform(command) {
      if (command.op === 'overview') return new Promise(resolve => previews.push({ profile: command.profile, resolve }))
      calls.push(command)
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
  async function exercise() {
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
      row('work', 'beta', { name: '회의 준비', control: 'help_requested' })]
    show(rows)
    check(document.activeElement === card('work') && !!card('work').querySelector('.badge'), 'profile focus or help')
    check(find('#overview-count').textContent === '프로필 3개 · 작업 공간 5개' && !previews.length, 'profile totals')
    card('work').click()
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
  window.addEventListener('DOMContentLoaded', async () => {
    try {
      await exercise()
      document.title = 'Overview QA passed'
    } catch (error) { fail(error.message) }
  })
})()
