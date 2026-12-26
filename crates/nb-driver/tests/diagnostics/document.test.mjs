import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

const origin = 'https://lab.example';
const source = name => readFileSync(new URL('../../src/diagnostics/' + name + '.js', import.meta.url), 'utf8');

function documentTiming(visible = true, supported = true, refuse = false) {
  const frames = new Map();
  const timers = new Map();
  const entries = [];
  let sequence = 0;
  const schedule = (queue, fn) => {
    queue.set(++sequence, fn);
    return sequence;
  };
  const tick = queue => {
    const [[id, fn]] = queue;
    queue.delete(id);
    fn();
  };
  const read = runInNewContext('(' + source('timings') + ')', {
    document: {
      readyState: 'complete',
      visibilityState: visible ? 'visible' : 'hidden',
      getElementsByTagName: () => ({length: 10})
    },
    location: {origin},
    PerformanceObserver: class {
      static supportedEntryTypes = supported ? ['long-animation-frame'] : [];
      constructor(callback) { this.callback = callback; }
      observe(options) {
        assert.equal(options.type, 'long-animation-frame');
        if (refuse) throw new Error('unavailable');
        this.id = schedule(frames, this.callback);
      }
      disconnect() { frames.delete(this.id); }
    },
    performance: {getEntriesByType: type => type === 'long-animation-frame' ? entries.slice() : []},
    setTimeout: (fn, delay) => {
      assert.equal(delay, 120);
      return schedule(timers, fn);
    },
    clearTimeout: id => timers.delete(id)
  });
  return {
    read: (recent = true) => read('performance', recent),
    entries,
    publish: () => {
      const [callback] = frames.values();
      callback();
    },
    expire: () => tick(timers),
    pending: () => [frames.size, timers.size]
  };
}

test('the last frame can be published after the page changes', async () => {
  const tab = documentTiming();
  const reading = tab.read();
  assert.deepEqual(tab.pending(), [1, 1]);
  tab.entries.push({
    duration: 131, startTime: 300, renderStart: 420, blockingDuration: 81,
    scripts: [{duration: 8}, {duration: 111, forcedStyleAndLayoutDuration: 23, sourceURL: origin + '/chart.js'}]
  });
  tab.publish();
  const result = await reading;
  assert.equal(result.stalls.rows[0].blocking, 81);
  assert.equal(result.stalls.rows[0].render, 11);
  assert.equal(result.stalls.rows[0].script.forced, 23);
  assert.deepEqual(tab.pending(), [0, 0]);
});

test('a suspended animation does not strand the read or leave an observer', async () => {
  const tab = documentTiming();
  const reading = tab.read();
  tab.expire();
  assert.equal((await reading).stalls.count, 0);
  assert.deepEqual(tab.pending(), [0, 0]);
});

test('an idle tab or refused subscription does not wait', async () => {
  for (const active of [false, true]) {
    const tab = documentTiming(true, true, active);
    const reading = tab.read(active);
    assert.deepEqual(tab.pending(), [0, 0]);
    assert.equal((await reading).stalls.count, 0);
  }
});

test('hidden documents and unavailable metrics skip paint synchronization', async () => {
  for (const supported of [true, false]) {
    const tab = documentTiming(!supported, supported);
    const data = await tab.read();
    assert.equal(data.stalls?.count, supported ? 0 : undefined);
    assert.deepEqual(tab.pending(), [0, 0]);
  }
});

test('a named preference never returns siblings, duplicates or long identifiers', () => {
  const document = {cookie: 'lab_theme=night; other=ignored'};
  const read = runInNewContext('(' + source('preference') + ')', {document, location: {origin}});
  assert.equal(read('lab_theme', origin), 'night');
  assert.equal(read('lab_theme', 'https://other.example'), null);
  for (const cookie of ['other=night', 'lab_theme=night; lab_theme=day',
    'lab_theme=123456', 'lab_theme=longMixedStringWith123', 'lab_theme=night=day']) {
    document.cookie = cookie;
    assert.equal(read('lab_theme', origin), null);
  }
});
