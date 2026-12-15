'use strict'

// This fixture runs in an ordinary, isolated web tab. Its bridge records
// intent only. The X11 test separately exercises real keyboard input and IPC.
;(() => {
  const check = (condition, message) => {
    if (!condition) throw new Error(message)
  }
  const fail = reason => { document.title = 'Overview QA failed — ' + reason }
  window.addEventListener('error', event => fail(event.message))
  check(!window.budeul && typeof require === 'undefined', 'unexpected native access')
  let update, shortcut
  const calls = []
  window.budeul = {
    onState(fn) { update = fn },
    onShortcut(fn) { shortcut = fn },
    layout() {},
    async perform(command) { calls.push(command); return {} }
  }
  const find = selector => document.querySelector(selector)
  const count = selector => document.querySelectorAll(selector).length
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
  function exercise() {
    const local = row('default')
    const visitor = { public_search: true }
    const closed = { ...visitor, open: false, generation: null, control: null, tabs: [] }
    const catalog = [local, row('map', 'default', closed), row('map', 'thread-1', visitor),
      row('shop', 'default', closed), row('shop', 'thread-1', closed)]
    show(catalog, 'map/thread-1')
    check(find('#control').disabled && find('#start-action').hidden && find('#menu-workspace').hidden, 'visitor actions')
    find('#workspace').click()
    check(count('#choices .choice') === 1 && find('#add-workspace').hidden, 'visitor picker')
    find('#all-workspaces').click()
    check(find('#overview-count').textContent === '프로필 3개 · 작업 공간 3개', 'internal defaults counted')
    check(count('.card') === 3 && count('.group-add:not([hidden])') === 1, 'visitor groups')
    find('#filters [data-key="shop"]').click()
    check(count('.group-add:not([hidden])') === 0, 'workspace action in visitor filter')
    check(find('#board-hint').textContent === fixtureLabels['Public search uses a separate guest session.'], 'guest scope')
    const stopped = find('.card[data-key="shop/thread-1"]')
    check(stopped.disabled, 'closed visitor card')
    stopped.click()
    shortcut('escape')
    show(catalog, 'shop/thread-1')
    check(find('#reopen').hidden && !find('#launcher-note').hidden && !calls.length, 'visitor reopen')

    const base = [local, row('study'), row('work')]
    show(base)
    shortcut('overview')
    check(count('.profile-group') === 3 && count('.card .workspace-id') === 0, 'defaults across profiles')
    check(find('.card[aria-current]').dataset.key === 'default', 'current default')
    const work = find('#filters [data-key="work"]')
    work.focus()
    work.click()
    const rows = [...base, row('work', 'alpha', { name: '회의 준비' }),
      row('work', 'beta', { name: '회의 준비', control: 'help_requested' })]
    show(rows)
    check(document.activeElement === work && work.getAttribute('aria-pressed') === 'true', 'filter focus')
    check(find('#overview-count').textContent === '프로필 3개 · 작업 공간 5개', 'filtered totals')
    check(count('.profile-group') === 1 && count('.card') === 3, 'filtered group')
    check(count('.card .workspace-id') === 2 && count('.card[aria-current]') === 0, 'duplicate or current marker')
    check(count('.card.help_requested') === 1 && !find('.profile-group .badge').hidden, 'help')
    // The native X11 test creates from the filtered list. Check the same
    // action from All profiles while a different profile is selected.
    find('#filters [data-key=""]').click()
    check(count('.card') === 5 && find('.card[aria-current]').dataset.key === 'default', 'filter changed selection')
    find('.profile-group[data-key="work"] .group-add').click()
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
  window.addEventListener('DOMContentLoaded', () => {
    try {
      exercise()
      document.title = 'Overview QA passed'
    } catch (error) { fail(error.message) }
  })
})()
