'use strict'

const { test } = require('node:test')
const assert = require('node:assert/strict')
const { build, capabilities, destination, tabMatches, boardMatches } = require('../../packaging/desktop/app/workspace-model')

function row(profileId, workspace = 'default', fields = {}) {
  const profile = workspace === 'default' ? profileId : profileId + '/' + workspace
  return { profile, profileId, workspace, name: workspace, open: true, control: 'agent', ...fields }
}
const model = rows => build(rows, item => item.name === 'default' ? '기본' : item.name)

test('a profile contributes one group regardless of its workspace count', () => {
  const base = [row('default'), row('study'), row('work')]
  assert.equal(model(base).workspaces.size, 3)
  const { groups, workspaces } = model([
    row('work', 'research', { name: '자료 조사', control: 'help_requested' }),
    ...base, row('work', 'meeting', { name: '회의 준비' })
  ])
  assert.equal(groups.size, 3)
  assert.equal(workspaces.size, 5)
  const work = groups.get('work')
  assert.deepEqual(work.rows.map(r => r.workspace), ['default', 'meeting', 'research'])
  assert.equal(work.requests, 1)
  assert.equal(groups.get('study').requests, 0)
  assert.equal(work.duplicates.size, 0)
})

test('duplicates use the localized, normalized name within one profile only', () => {
  const { groups } = model([
    row('work'), row('work', 'other', { name: '기본'.normalize('NFD') }),
    row('study'), row('study', 'other', { name: '회의' })
  ])
  assert.deepEqual([...groups.get('work').duplicates], ['기본'])
  assert.equal(groups.get('study').duplicates.size, 0)
})

test('remembered targets are scoped to the group and keyboard cycling uses only live entries', () => {
  const closed = row('work', 'last', { open: false })
  const live = row('work', 'meeting')
  const work = model([row('work', 'default', { error: 'error' }), closed, live]).groups.get('work')
  assert.equal(destination(work, 'work/last'), closed)
  assert.equal(destination(work, 'work/last', true), live)
  assert.equal(destination(work, 'study/meeting'), live)
  assert.equal(destination(work, 'work'), live)
  assert.equal(capabilities(closed).canReopen, true)
  assert.equal(capabilities(work.rows[0]).canReopen, false)
})

test('public defaults never contribute to totals, help, name collisions or destinations', () => {
  const visitor = { public_search: true }
  const named = row('map', 'thread-1', { ...visitor, name: '기본' })
  const { groups, workspaces } = model([
    row('default'), row('map', 'default', { ...visitor, control: 'help_requested' }), named,
    row('shop', 'default', visitor), row('shop', 'thread-1', visitor)
  ])
  assert.equal(groups.size, 3)
  assert.deepEqual([...workspaces.keys()], ['default', 'map/thread-1', 'shop/thread-1'])
  const map = groups.get('map')
  assert.equal(map.requests, 0)
  assert.equal(map.duplicates.size, 0)
  assert.equal(map.canCreate, false)
  assert.equal(destination(map, 'map'), named)
  assert.equal(capabilities(named).canControl, false)
})

test('empty and stopped visitor profiles remain listed but cannot be opened', () => {
  const visitor = { public_search: true, open: false }
  const named = row('shop', 'thread-1', visitor)
  const { groups, workspaces } = model([row('map', 'default', visitor), named])
  assert.equal(groups.get('map').rows.length, 0)
  assert.equal(workspaces.size, 1)
  assert.equal(destination(groups.get('map')), undefined)
  assert.equal(destination(groups.get('shop'), named.profile), undefined)
  assert.equal(capabilities(named).canReopen, false)
})

test('tab search combines normalized title words and a host without indexing private URL parts', () => {
  const tabs = [
    { id: 't1', title: '버들 Docs', url: 'https://user:secret@guide.example/path?query#fragment' },
    { id: 't2', title: '버들', url: 'https://shop.example/' },
    { id: 't3', title: 'New tab', start: true, url: 'https://start.example/' },
    { id: 't4', title: 'Archive', url: 'file://private/archive' },
    { id: 't5', title: 'Loading', url: 'invalid' }
  ]
  const search = input => tabMatches(tabs, tab => tab.title, input)
  assert.deepEqual(search('  GUIDE   버들  '.normalize('NFD')), [
    { tab: tabs[0], title: '버들 Docs', host: 'guide.example' }
  ])
  assert.deepEqual(search('example').map(m => m.tab.id), ['t1', 't2'])
  assert.equal(search('Loading').length, 1)
  for (const term of ['user', 'secret', 'path', 'query', 'fragment', 'start', 'private', 'invalid']) {
    assert.deepEqual(search(term), [], term)
  }
})

test('the workspace filter uses only catalog names, ids and the matching row’s help state', () => {
  const regular = row('work', 'seoul', { name: '숙소 찾기', thread_id: 'hidden-thread' })
  const pending = row('work', 'busan', {
    name: '좌석 찾기', control: 'help_requested', help: 'hidden-message',
    tabs: [{ title: 'hidden-title', url: 'https://hidden.example/' }]
  })
  const { groups } = model([regular, pending, row('visitor', 'default', { public_search: true })])
  const matches = (query, help = false, profile = 'work') =>
    boardMatches(groups.get(profile), query, help, r => r.name)
  assert.deepEqual(matches('WORK  찾기'.normalize('NFD'), true).rows, [pending])
  assert.deepEqual(matches('seoul').rows, [regular])
  assert.equal(matches('숙소', true).visible, false)
  assert.equal(matches('hidden').visible, false)
  assert.equal(matches('visitor', false, 'visitor').visible, true)
  assert.equal(matches('default', false, 'visitor').visible, false)
})
