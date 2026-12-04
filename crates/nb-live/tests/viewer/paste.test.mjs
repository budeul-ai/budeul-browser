// The viewer's paste path (viewer/paste.js, and the paste in viewer/ime.js's KeySender) with
// the events a browser fires.
// Run: node --test crates/nb-live/tests/viewer/*.test.mjs
//
// A person's Cmd+V comes as keydown Meta, then keydown v with metaKey; the browser then fires
// `paste` on the focused field unless the keydown was prevented. The stand-in for noVNC below
// maps keys as noVNC 1.7.0 does (on a Mac, Meta goes out as Alt_L) and prevents what it takes.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { constants, deflateSync } from 'node:zlib';
import { randomBytes } from 'node:crypto';

import { Composer, KeySender } from '../../viewer/ime.js';
import {
  MAX_PROVIDED,
  Paster,
  forgetWhenProvided,
  isPasteKey,
  providedBytes,
} from '../../viewer/paste.js';

const XK_SHIFT_L = 0xffe1;
const XK_CONTROL_L = 0xffe3;
const XK_ALT_L = 0xffe9;
const XK_V = 0x76;
const KEYSYMS = { Shift: XK_SHIFT_L, Control: XK_CONTROL_L, Meta: XK_ALT_L };

class Field extends EventTarget {
  constructor() {
    super();
    this.value = '';
    this.focused = 0;
    this.blurred = 0;
    const classes = new Set();
    this.classList = {
      add: (name) => classes.add(name),
      remove: (name) => classes.delete(name),
      contains: (name) => classes.has(name),
    };
  }

  focus() {
    this.focused += 1;
  }

  blur() {
    this.blurred += 1;
  }
}

function event(type, properties = {}) {
  return Object.assign(new Event(type, { cancelable: true }), properties);
}

/**
 * A field with a composer, a paster and, after them, a stand-in for noVNC's keyboard. `log`
 * gets each key event sent as [keysym, down] and each announcement as ['announce', text].
 */
function setup({ mac = false, chunk = 16 } = {}) {
  const field = new Field();
  const log = [];
  const later = [];
  const refusals = [];
  const state = { holding: true, now: 0 };
  const sender = new KeySender((keysym, code, down) => log.push([keysym, down]), {
    chunk,
    now: () => state.now,
    later: (fn) => later.push(fn),
  });
  const composer = new Composer(field, sender);
  new Paster(field, sender, composer, {
    mac,
    holding: () => state.holding,
    announce: (text) => log.push(['announce', text]),
    refuse: (message) => refusals.push(message),
  });
  const novnc = [];
  const down = new Map();
  field.addEventListener('keydown', (e) => {
    novnc.push(e.key);
    e.preventDefault();
    const keysym = KEYSYMS[e.key] ?? e.key.codePointAt(0);
    if (mac && e.metaKey && e.key !== 'Meta') {
      sender.key(keysym, e.code, true);
      sender.key(keysym, e.code, false);
      return;
    }
    down.set(e.code, keysym);
    sender.key(keysym, e.code, true);
  });
  field.addEventListener('keyup', (e) => {
    e.preventDefault();
    if (down.has(e.code)) {
      sender.key(down.get(e.code), e.code, false);
      down.delete(e.code);
    }
  });
  // dispatchEvent is false when a listener prevented the event.
  const fire = (type, properties) => field.dispatchEvent(event(type, properties));
  const paste = (text) =>
    fire('paste', {
      clipboardData: text === null ? null : { getData: (type) => (type === 'text/plain' ? text : '') },
    });
  return { field, log, later, refusals, state, sender, composer, novnc, fire, paste };
}

/** The keys the remote holds, as `log` has it, when each V goes down and at the end. */
function remote(log) {
  const pressed = new Set();
  const atV = [];
  for (const [keysym, down] of log) {
    if (keysym === 'announce') {
      continue;
    }
    if (keysym === XK_V && down) {
      atV.push([...pressed].sort());
    }
    if (down) {
      pressed.add(keysym);
    } else {
      pressed.delete(keysym);
    }
  }
  return { atV, end: [...pressed] };
}

test('the paste shortcut: Cmd+V on a Mac, Ctrl+V elsewhere, Shift allowed, by the layout\'s V', () => {
  const key = (properties) => ({ ctrlKey: false, metaKey: false, altKey: false, ...properties });
  assert.ok(isPasteKey(key({ key: 'v', code: 'KeyV', metaKey: true }), true));
  assert.ok(isPasteKey(key({ key: 'V', code: 'KeyV', metaKey: true, shiftKey: true }), true));
  assert.ok(!isPasteKey(key({ key: 'v', code: 'KeyV', ctrlKey: true }), true));
  assert.ok(!isPasteKey(key({ key: 'v', code: 'KeyV', metaKey: true, ctrlKey: true }), true));
  assert.ok(!isPasteKey(key({ key: 'v', code: 'KeyV', metaKey: true, altKey: true }), true));
  assert.ok(isPasteKey(key({ key: 'v', code: 'KeyV', ctrlKey: true }), false));
  assert.ok(!isPasteKey(key({ key: 'v', code: 'KeyV', metaKey: true }), false));
  assert.ok(!isPasteKey(key({ key: 'v', code: 'KeyV' }), false));
  assert.ok(!isPasteKey(key({ key: 'c', code: 'KeyC', ctrlKey: true }), false));
  // Russian and Korean layouts: the key where V is; Dvorak: the V wherever it is.
  assert.ok(isPasteKey(key({ key: 'м', code: 'KeyV', ctrlKey: true }), false));
  assert.ok(isPasteKey(key({ key: 'ㅍ', code: 'KeyV', metaKey: true }), true));
  assert.ok(isPasteKey(key({ key: 'v', code: 'Period', ctrlKey: true }), false));
  assert.ok(!isPasteKey(key({ key: 'k', code: 'KeyV', ctrlKey: true }), false));
});

test('the paste key reaches the person\'s browser unprevented, and not noVNC', () => {
  const mac = setup({ mac: true });
  mac.fire('keydown', { key: 'Meta', code: 'MetaLeft', metaKey: true });
  assert.ok(mac.fire('keydown', { key: 'v', code: 'KeyV', metaKey: true }), 'not prevented');
  mac.fire('keyup', { key: 'v', code: 'KeyV', metaKey: true });
  assert.deepEqual(mac.novnc, ['Meta']);
  assert.deepEqual(mac.log, [[XK_ALT_L, true]], 'no V went out');
  // Ctrl+V on a Mac is no paste there: noVNC's, as before.
  mac.fire('keydown', { key: 'v', code: 'KeyV', ctrlKey: true });
  assert.deepEqual(mac.novnc, ['Meta', 'v']);

  const other = setup();
  other.fire('keydown', { key: 'Control', code: 'ControlLeft', ctrlKey: true });
  assert.ok(other.fire('keydown', { key: 'v', code: 'KeyV', ctrlKey: true }), 'not prevented');
  other.fire('keyup', { key: 'v', code: 'KeyV', ctrlKey: true });
  assert.deepEqual(other.novnc, ['Control']);
  assert.deepEqual(other.log, [[XK_CONTROL_L, true]]);
});

test('Cmd+V on a Mac: announced, then a plain Ctrl+V, and Meta still down for its release', () => {
  const { fire, paste, log } = setup({ mac: true });
  fire('keydown', { key: 'Meta', code: 'MetaLeft', metaKey: true });
  fire('keydown', { key: 'v', code: 'KeyV', metaKey: true });
  assert.ok(!paste('붙여 넣기 text'), 'the paste is prevented: nothing goes into the field');
  fire('keyup', { key: 'Meta', code: 'MetaLeft' });
  assert.deepEqual(log, [
    [XK_ALT_L, true],
    ['announce', '붙여 넣기 text'],
    [XK_CONTROL_L, true],
    [XK_ALT_L, false],
    [XK_V, true],
    [XK_V, false],
    [XK_CONTROL_L, false],
    [XK_ALT_L, true],
    [XK_ALT_L, false],
  ]);
  assert.deepEqual(remote(log), { atV: [[XK_CONTROL_L]], end: [] });
});

test('Ctrl+Shift+V elsewhere: the Control held stays down, Shift is let go of and pressed again', () => {
  const { fire, paste, log } = setup();
  fire('keydown', { key: 'Control', code: 'ControlLeft', ctrlKey: true });
  fire('keydown', { key: 'Shift', code: 'ShiftLeft', ctrlKey: true, shiftKey: true });
  fire('keydown', { key: 'V', code: 'KeyV', ctrlKey: true, shiftKey: true });
  paste('x');
  fire('keyup', { key: 'Shift', code: 'ShiftLeft' });
  fire('keyup', { key: 'Control', code: 'ControlLeft' });
  assert.deepEqual(log, [
    [XK_CONTROL_L, true],
    [XK_SHIFT_L, true],
    ['announce', 'x'],
    [XK_SHIFT_L, false],
    [XK_V, true],
    [XK_V, false],
    [XK_SHIFT_L, true],
    [XK_SHIFT_L, false],
    [XK_CONTROL_L, false],
  ]);
  assert.deepEqual(remote(log), { atV: [[XK_CONTROL_L]], end: [] });
});

test('a paste with no modifier held (the Edit menu) is a Ctrl+V of its own', () => {
  const { fire, paste, log, field } = setup();
  // A Shift pressed and let go of before, and a letter held down, are left alone.
  fire('keydown', { key: 'Shift', code: 'ShiftLeft', shiftKey: true });
  fire('keyup', { key: 'Shift', code: 'ShiftLeft' });
  fire('keydown', { key: 'a', code: 'KeyA' });
  paste('a 64-character random string, or anything');
  fire('keyup', { key: 'a', code: 'KeyA' });
  assert.deepEqual(log, [
    [XK_SHIFT_L, true],
    [XK_SHIFT_L, false],
    [0x61, true],
    ['announce', 'a 64-character random string, or anything'],
    [XK_CONTROL_L, true],
    [XK_V, true],
    [XK_V, false],
    [XK_CONTROL_L, false],
    [0x61, false],
  ]);
  assert.equal(field.value, '');
});

test('the size counts UTF-8 with CRLF line breaks; over the limit is refused with a line', () => {
  assert.equal(providedBytes('a'), 4 + 1 + 1);
  assert.equal(providedBytes('한'), 4 + 3 + 1);
  assert.equal(providedBytes('a\nb\r\nc\rd'), 4 + 10 + 1);

  const fits = setup();
  fits.paste('a'.repeat(MAX_PROVIDED - 5));
  assert.equal(fits.log.length, 5);
  assert.deepEqual(fits.refusals, []);

  // One byte too many, and only because the line break goes as CRLF.
  const over = setup();
  over.paste('a'.repeat(MAX_PROVIDED - 6) + '\n');
  assert.deepEqual(over.log, [], 'nothing announced, no key');
  assert.equal(over.refusals.length, 1);
  assert.match(over.refusals[0], /^Not pasted: the text is 63\.6 KiB; at most 63\.5 KiB can be pasted\.$/);

  const korean = setup();
  korean.paste('한'.repeat(Math.ceil(MAX_PROVIDED / 3)));
  assert.deepEqual(korean.log, []);
  assert.equal(korean.refusals.length, 1);
});

test('the largest text allowed, deflated as noVNC does, stays within the relay\'s 64 KiB', () => {
  // Random bytes do not compress: the worst case. noVNC's pako is a port of zlib.
  const deflated = deflateSync(randomBytes(MAX_PROVIDED), { finishFlush: constants.Z_FULL_FLUSH });
  assert.ok(4 + deflated.length <= 64 * 1024, String(deflated.length));
});

test('an empty clipboard, or one without text, does nothing', () => {
  const { paste, log, refusals } = setup();
  assert.ok(!paste(''));
  assert.ok(!paste(null));
  assert.deepEqual(log, []);
  assert.deepEqual(refusals, []);
});

test('without input held (a viewer, or a controller who has not taken it) nothing is announced', () => {
  const { paste, fire, log, state } = setup();
  state.holding = false;
  assert.ok(!paste('secret'), 'still prevented');
  fire('keydown', { key: 'v', code: 'KeyV', ctrlKey: true });
  assert.deepEqual(log, []);
});

test('a paste while a composition runs types the composition first', () => {
  const { fire, paste, log, field } = setup();
  fire('keydown', { key: 'Process', keyCode: 229 });
  fire('compositionstart', { data: '' });
  fire('compositionupdate', { data: '한' });
  // Cmd+V or Ctrl+V during the composition: the composer keeps it from noVNC.
  fire('keydown', { key: 'v', code: 'KeyV', ctrlKey: true, isComposing: true });
  paste('x');
  // The compositionend that the commit brings types nothing more.
  fire('compositionend', { data: '한' });
  assert.deepEqual(log, [
    [0x0100d55c, true],
    [0x0100d55c, false],
    ['announce', 'x'],
    [XK_CONTROL_L, true],
    [XK_V, true],
    [XK_V, false],
    [XK_CONTROL_L, false],
  ]);
  assert.equal(field.blurred, 1);
});

test('a paste waits behind keys still held back, and the keys typed after it wait for it', () => {
  const { sender, paste, log, later, state } = setup({ chunk: 2 });
  sender.type('가나다');
  paste('x');
  sender.type('b');
  assert.deepEqual(log.map(([keysym]) => keysym), [0x0100ac00, 0x0100ac00, 0x0100b098, 0x0100b098]);
  state.now = 150;
  later.shift()();
  assert.deepEqual(
    log.slice(4).map(([keysym]) => keysym),
    [0x0100b2e4, 0x0100b2e4, 'announce', XK_CONTROL_L, XK_V, XK_V, XK_CONTROL_L, 0x62, 0x62],
  );
});

test('a hand-back forgets the modifiers held, so a later paste presses nothing again', () => {
  const { fire, paste, log, sender } = setup({ mac: true });
  fire('keydown', { key: 'Meta', code: 'MetaLeft', metaKey: true });
  sender.clear();
  paste('x');
  assert.deepEqual(log.slice(1), [
    ['announce', 'x'],
    [XK_CONTROL_L, true],
    [XK_V, true],
    [XK_V, false],
    [XK_CONTROL_L, false],
  ]);
});

test('a lone surrogate becomes U+FFFD (noVNC\'s UTF-8 encoder would throw on it)', () => {
  const { paste, log } = setup();
  paste('\ud800a');
  assert.deepEqual(log[0], ['announce', '�a']);
});

test('the page forgets the text once noVNC has provided it, also when that throws', () => {
  const calls = [];
  const messages = {
    extendedClipboardProvide(sock, formats, data) {
      calls.push(['provide', this === messages, sock, formats, data]);
      if (data[0] === 'bad') {
        throw new URIError('malformed');
      }
    },
  };
  forgetWhenProvided(messages, () => calls.push(['forget']));
  messages.extendedClipboardProvide('sock', [1], ['text']);
  assert.throws(() => messages.extendedClipboardProvide('sock', [1], ['bad']), URIError);
  assert.deepEqual(calls, [
    ['provide', true, 'sock', [1], ['text']],
    ['forget'],
    ['provide', true, 'sock', [1], ['bad']],
    ['forget'],
  ]);
});
