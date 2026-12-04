// The viewer's input-method path (viewer/ime.js) with the events a browser fires.
// Run: node --test crates/nb-live/tests/viewer/*.test.mjs
//
// The sequences follow what Chrome fires for a text area: the key that starts a composition
// comes as keyCode 229 before compositionstart, keys during a composition come with
// isComposing, and for Korean on macOS the Enter that ends a syllable comes twice, once
// inside the composition (229) and once after compositionend as a plain Enter. They are
// Chrome's sequences as documented and as CDP `Input.imeSetComposition` fires them, not ones
// recorded from an operating system's input method.
import assert from 'node:assert/strict';
import { test } from 'node:test';

import { Composer, KeySender, keysymsOf } from '../../viewer/ime.js';

const XK_RETURN = 0xff0d;
const XK_CONTROL_L = 0xffe3;
const unicode = (text) => [...text].map((char) => 0x01000000 + char.codePointAt(0));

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

/** A field with a composer and, after it, a stand-in for noVNC's keyboard handler. */
function setup() {
  const field = new Field();
  const sent = [];
  const later = [];
  const sender = new KeySender((keysym, code, down) => sent.push([keysym, down]), {
    now: () => 0,
    later: (fn) => later.push(fn),
  });
  const composer = new Composer(field, sender);
  const novnc = [];
  field.addEventListener('keydown', (e) => {
    novnc.push(e.key);
    // As noVNC does: the key goes out at once (only the keys these tests press).
    const keysym = { Enter: XK_RETURN, Control: XK_CONTROL_L }[e.key] ?? e.key.codePointAt(0);
    sender.key(keysym, e.code, true);
  });
  const fire = (type, properties) => field.dispatchEvent(event(type, properties));
  const presses = () => sent.filter(([, down]) => down).map(([keysym]) => keysym);
  return { field, sent, later, sender, composer, novnc, fire, presses };
}

/** One syllable or word composed from `steps`; the key that ends it is the caller's. */
function compose(fire, steps, { first = true } = {}) {
  if (first) {
    fire('keydown', { key: 'Process', keyCode: 229, isComposing: false });
  }
  fire('compositionstart', { data: '' });
  for (const [index, text] of steps.entries()) {
    if (index > 0) {
      fire('keydown', { key: 'Process', keyCode: 229, isComposing: true });
    }
    fire('compositionupdate', { data: text });
    fire('input', { inputType: 'insertCompositionText', data: text, isComposing: true });
  }
}

test('keysyms: Latin-1 as itself, the rest as Unicode keysyms, line break and tab as keys', () => {
  assert.deepEqual(keysymsOf('aé'), [0x61, 0xe9]);
  assert.deepEqual(keysymsOf('한'), [0x0100d55c]);
  assert.deepEqual(keysymsOf('\u{1f600}'), [0x0101f600]);
  assert.deepEqual(keysymsOf('a\nb\tc'), [0x61, 0xff0d, 0x62, 0xff09, 0x63]);
  assert.deepEqual(keysymsOf('\u0007\r\u0085x'), [0x78]);
});

test('Korean: each syllable goes out once composed, and the Enter after the last one', () => {
  const { fire, presses, novnc, field } = setup();
  compose(fire, ['ㅎ', '하', '한']);
  assert.ok(field.classList.contains('composing'));
  // ㄱ starts the next syllable: the input method ends this one first.
  fire('keydown', { key: 'Process', keyCode: 229, isComposing: true });
  fire('compositionend', { data: '한' });
  compose(fire, ['ㄱ', '그', '글'], { first: false });
  // Enter inside the composition, then again after it (Chrome on macOS).
  fire('keydown', { key: 'Enter', keyCode: 229, isComposing: true });
  fire('compositionend', { data: '글' });
  fire('keydown', { key: 'Enter', keyCode: 13, isComposing: false });
  assert.deepEqual(presses(), [...unicode('한글'), XK_RETURN]);
  assert.deepEqual(novnc, ['Enter'], 'noVNC saw no key of the input method');
  assert.equal(field.value, '');
  assert.ok(!field.classList.contains('composing'));
});

test('Japanese and Chinese: the converted text goes out at the commit, no romanization', () => {
  const japanese = setup();
  compose(japanese.fire, ['n', 'に', 'にh', 'にほ', 'にほn', 'にほん', '日本']);
  // Space converted (above, as a 229 key); Enter commits and is the input method's own.
  japanese.fire('keydown', { key: 'Enter', keyCode: 229, isComposing: true });
  japanese.fire('compositionend', { data: '日本' });
  assert.deepEqual(japanese.presses(), unicode('日本'));
  assert.deepEqual(japanese.novnc, []);

  const chinese = setup();
  compose(chinese.fire, ['z', 'zh', 'zhong', 'zhong g', 'zhong guo', '中国']);
  chinese.fire('keydown', { key: ' ', keyCode: 229, isComposing: true });
  chinese.fire('compositionend', { data: '中国' });
  assert.deepEqual(chinese.presses(), unicode('中国'));
  assert.deepEqual(chinese.novnc, []);
});

test('plain keys and shortcuts are noVNC\'s as before', () => {
  const { fire, presses, novnc } = setup();
  fire('keydown', { key: 'a', code: 'KeyA', keyCode: 65 });
  fire('keydown', { key: 'Control', code: 'ControlLeft', keyCode: 17 });
  fire('keydown', { key: 'c', code: 'KeyC', keyCode: 67, ctrlKey: true });
  assert.deepEqual(novnc, ['a', 'Control', 'c']);
  assert.deepEqual(presses(), [0x61, XK_CONTROL_L, 0x63]);
});

test('a press on the screen types what is being composed first, once', () => {
  const { fire, presses, composer, field } = setup();
  compose(fire, ['ㄱ', '가']);
  composer.commit();
  assert.deepEqual(presses(), unicode('가'));
  assert.equal(field.blurred, 1, 'the composition is ended in the input method');
  assert.equal(field.focused, 1, 'and the field keeps the focus');
  // The compositionend that the blur brings types nothing more.
  fire('compositionend', { data: '가' });
  assert.deepEqual(presses(), unicode('가'));
  composer.commit();
  assert.deepEqual(presses(), unicode('가'), 'nothing composed, nothing typed');
});

test('a composition dropped at hand-back types nothing', () => {
  const { fire, presses, composer } = setup();
  compose(fire, ['ㄴ', '나']);
  composer.cancel();
  fire('compositionend', { data: '나' });
  assert.deepEqual(presses(), []);
});

test('text put in without a composition goes out; a composition\'s input event not again', () => {
  const { fire, presses } = setup();
  fire('input', { inputType: 'insertText', data: '\u{1f600}', isComposing: false });
  compose(fire, ['ㄷ', '다']);
  fire('compositionend', { data: '다' });
  // Firefox fires the last input event after compositionend.
  fire('input', { inputType: 'insertCompositionText', data: '다', isComposing: false });
  fire('input', { inputType: 'deleteContentBackward', data: null, isComposing: false });
  assert.deepEqual(presses(), unicode('\u{1f600}다'));
});

test('at most 16 new characters per window go out; the rest and later keys wait in order', () => {
  let now = 0;
  const later = [];
  const sent = [];
  const sender = new KeySender((keysym, code, down) => sent.push([keysym, down]), {
    now: () => now,
    later: (fn, ms) => later.push([fn, ms]),
  });
  const text = Array.from({ length: 40 }, (_, i) => String.fromCodePoint(0xac00 + i)).join('');
  sender.type(text);
  sender.key(XK_RETURN, 'Enter', true);
  sender.type('ab');
  const presses = () => sent.filter(([, down]) => down).map(([keysym]) => keysym);
  assert.deepEqual(presses(), unicode(text.slice(0, 16)));
  assert.equal(sent.at(-1)[1], false, 'the last press sent is released before the wait');
  assert.equal(later.length, 1);
  assert.equal(later[0][1], 150);
  now = 150;
  later.shift()[0]();
  assert.deepEqual(presses(), unicode(text.slice(0, 32)));
  now = 300;
  later.shift()[0]();
  assert.deepEqual(presses(), [...unicode(text), XK_RETURN, 0x61, 0x62]);
  assert.equal(later.length, 0);
  // Latin-1 and keys on the key map are never held back.
  sender.type('x'.repeat(100));
  assert.equal(presses().length, 43 + 100);
});

test('the wait calls the page\'s timer plainly (a browser refuses it on another object)', () => {
  const real = globalThis.setTimeout;
  const calls = [];
  globalThis.setTimeout = function (fn, ms) {
    calls.push([this, ms]);
    return 0;
  };
  try {
    const sender = new KeySender(() => {});
    sender.type(Array.from({ length: 17 }, (_, i) => String.fromCodePoint(0xac00 + i)).join(''));
    assert.equal(calls.length, 1);
    assert.ok(calls[0][0] === undefined || calls[0][0] === globalThis, 'called on the sender');
  } finally {
    globalThis.setTimeout = real;
  }
});
