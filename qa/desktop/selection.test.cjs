'use strict'

// Exercise the real selection/IPC code without launching Electron. The
// simulated launcher can fail, replace an attachment or finish out of order.
const { test } = require('node:test')
const assert = require('node:assert/strict')
const fs = require('node:fs')
const path = require('node:path')
const vm = require('node:vm')
const app = path.join(__dirname, '../../packaging/desktop/app')
const source = fs.readFileSync(path.join(app, 'profiles.js'), 'utf8')

function setup(hosts = []) {
  const calls = []
  const changes = []
  const module = {}
  vm.runInNewContext(source, {
    __dirname: app, module, process: { defaultApp: true },
    require(name) {
      if (name === 'electron' || name === './targets') return {}
      if (name === 'node:child_process') return {
        execFile(_path, args, _options, done) {
          calls.push([...args])
          done(null, { stdout: args[0] === 'hosts' ? JSON.stringify(hosts) : '{}' })
        }
      }
      return name.startsWith('.') ? require(path.join(app, name)) : require(name)
    }
  })
  const profiles = new module.exports.Profiles({ update() { changes.push(profiles.selected) } })
  function register(key, { visitor = false, open = true } = {}) {
    const [profile, workspace = 'default'] = key.split('/')
    const record = {
      host: { profile, workspace, public_search: visitor },
      state: { profile: key, open, turn: 1, tabs: [], control: open ? 'agent' : null },
      browser: open ? { socket: { destroyed: false } } : null,
      generation: open ? 'generation-' + key : null,
      daemonGeneration: open ? 'daemon' : null
    }
    profiles.records.set(key, record)
    return record
  }
  register('default')
  profiles.sync = async () => {}
  profiles.open = async host => register(host.workspace === 'default' ? host.profile : host.profile + '/' + host.workspace)
  const select = profile => profiles.perform({ op: 'select', profile, generation: 'generation-' + profile })
  return { profiles, register, calls, changes, select }
}

test('a failed open never publishes the closed entry as selected', async () => {
  const { profiles, register, changes } = setup()
  register('work', { open: false })
  profiles.open = async () => { throw new Error('Launch failed') }
  await assert.rejects(profiles.perform({ op: 'open', profile: 'work' }), /Launch failed/)
  assert.equal(profiles.selected, 'default')
  assert.deepEqual(changes, [])
})

test('deletion IPC accepts only reviewed fixed scopes and never closes an open selection', async () => {
  const { profiles, register, calls } = setup()
  register('work')
  register('work/closed', { open: false })
  profiles.refreshCatalog = async () => {}
  const remove = fields => profiles.perform({ op: 'delete', profile: 'work', ...fields })
  for (const bad of [
    { target: 'profile' }, { profile: 'default', target: 'profile' },
    { target: 'workspace', id: 'default' }, { target: 'workspace', id: 'absent' },
    { target: 'workspace', id: '../other' }, { target: 'closed', profile: 'missing' },
    { target: 'closed', confirm: '--yes' }, { target: 'closed', id: 'closed' }
  ]) await assert.rejects(remove(bad))
  assert.equal(calls.length, 0)
  await remove({ target: 'workspace', id: 'closed' })
  const token = 'a'.repeat(64)
  await remove({ target: 'closed', confirm: token })
  assert.deepEqual(calls, [
    ['--json', '--profile', 'work', 'workspace', 'delete', 'closed'],
    ['--json', '--profile', 'work', 'workspace', 'delete-closed', '--confirm', token]
  ])
  assert.equal(profiles.selected, 'default')
})

test('the last selection wins even when an older launch succeeds later', async () => {
  const { profiles, register, changes, select } = setup()
  register('work', { open: false })
  register('study/live')
  let finish
  profiles.open = () => new Promise(resolve => { finish = resolve })
  const slow = profiles.perform({ op: 'open', profile: 'work' })
  assert.equal(profiles.selected, 'default')
  await select('study/live')
  finish(register('work'))
  await slow
  assert.deepEqual(changes, ['study/live'])
  assert.equal(profiles.selected, 'study/live')
})

test('catalog refresh removes externally deleted records but preserves live and starting siblings', async () => {
  const { profiles, register } = setup()
  const active = register('work/live')
  register('work/closed', { open: false })
  register('work/starting', { open: false })
  profiles.pending.set('work/starting', Promise.resolve())
  profiles.selected = 'work/live'
  await profiles.readHosts()
  assert.equal(profiles.records.has('work/closed'), false)
  assert.equal(profiles.records.has('work/starting'), true)
  assert.equal(profiles.current, active)
  assert.equal(profiles.selected, 'work/live')
})

test('stale, disconnected and replaced attachments cannot steal the selection', async () => {
  const { profiles, register, select, changes } = setup()
  const first = register('work')
  await assert.rejects(profiles.perform({ op: 'select', profile: 'work', generation: 'stale' }), /unavailable/)
  profiles.sync = async () => { first.state.error = 'Connection interrupted' }
  await assert.rejects(select('work'), /unavailable/)
  register('work')
  profiles.sync = async () => { register('work') }
  await assert.rejects(select('work'), /unavailable/)
  assert.deepEqual(changes, [])
})

test('create uses the named parent even without a default record and commits the fresh attachment', async () => {
  const { profiles, register, calls, changes } = setup()
  register('work/first')
  profiles.refreshCatalog = async () => { register('work/' + calls[0][2], { open: false }) }
  await profiles.perform({ op: 'createWorkspace', profile: 'work', name: '회의 준비' })
  const [[op, parent, id, name]] = calls
  assert.deepEqual([op, parent, name], ['create-workspace', 'work', '--name=회의 준비'])
  assert.match(id, /^ws-/)
  assert.deepEqual(changes, ['work/' + id])
  await assert.rejects(profiles.perform({ op: 'createWorkspace', profile: 'missing', name: 'x' }), /unavailable/)
  assert.equal(calls.length, 1)
})

test('visitor metadata survives IPC and only a running named workspace can be selected', async () => {
  const { profiles, register, select, calls, changes } = setup()
  register('public', { visitor: true, open: false })
  const live = register('public/search', { visitor: true })
  assert.equal(profiles.rows().find(r => r.profile === 'public/search').public_search, true)
  await assert.rejects(profiles.perform({ op: 'createWorkspace', profile: 'public', name: 'extra' }), /unavailable/)
  await assert.rejects(profiles.perform({ op: 'open', profile: 'public' }), /unavailable/)
  await select('public/search')
  await assert.rejects(profiles.perform({
    op: 'take', profile: 'public/search', generation: live.generation, turn: 1
  }), /unavailable/)
  await select('default')
  register('public/search', { visitor: true, open: false })
  await assert.rejects(profiles.perform({ op: 'open', profile: 'public/search' }), /unavailable/)
  await assert.rejects(select('public/search'), /unavailable/)
  assert.deepEqual(calls, [])
  assert.deepEqual(changes, ['public/search', 'default'])
})

test('overview considers only the browsed profile even when another profile has many live tabs', async () => {
  const { profiles, register, changes } = setup()
  for (let i = 0; i < 15; i++) profiles.live.add(register('other/item-' + i))
  profiles.live.add(register('work'))
  profiles.live.add(register('work/alpha'))
  profiles.live.add(register('search', { visitor: true }))
  profiles.live.add(register('search/alpha', { visitor: true }))
  const seen = []
  profiles.previewTab = record => { seen.push(record.state.profile) }
  await profiles.perform({ op: 'overview', profile: 'work' })
  assert.deepEqual(seen, ['work', 'work/alpha'])
  seen.length = 0
  await profiles.perform({ op: 'overview', profile: 'search' })
  assert.deepEqual(seen, ['search/alpha'])
  await assert.rejects(profiles.perform({ op: 'overview', profile: 'work/alpha' }), /Invalid profile/)
  assert.equal(profiles.selected, 'default')
  assert.deepEqual(changes, [])
})
