// Typing through an input method (Korean, Japanese, Chinese, dead keys, a phone's keyboard):
// the text it commits goes to the remote browser as the characters it composed.
//
// noVNC turns each key press into a keysym. With a Korean input method that is one jamo per
// key press (ㅎ ㅏ ㄴ instead of 한), and with a Japanese or Chinese one the romanization, since
// the remote browser has no input method of its own. So keys go through a text field (the
// person's browser composes only in an editable element), the key presses that belong to the
// input method stay with it, and what it commits is typed as keysyms: Latin-1 as itself,
// everything else as its Unicode keysym (0x01000000 plus the code point), which Xvnc maps to a
// free key code when it comes.
//
// Xvnc has 19 free key codes for such keysyms and reuses the oldest when they run out; the
// remote browser reads the key map late, so more than 19 new characters in one burst come out
// as later ones (measured: 24 sent at once, 5 wrong). `KeySender` therefore sends at most 16
// keysyms outside the key map per 150 ms, in order with every other key. A paste (paste.js)
// goes through it too, so it lands after the keys typed before it.

const XK_TAB = 0xff09;
const XK_RETURN = 0xff0d;
const XK_CONTROL_L = 0xffe3;
const XK_CONTROL_R = 0xffe4;
const XK_V = 0x0076;
// Shift, Control, Meta, Alt, Super and Hyper on both sides, and the level shifts noVNC sends
// for Option on a Mac: the keys a paste lets go of so that the remote sees a plain Ctrl+V.
const MODIFIERS = new Set([
  0xffe1, 0xffe2, XK_CONTROL_L, XK_CONTROL_R, 0xffe7, 0xffe8, 0xffe9, 0xffea, 0xffeb, 0xffec,
  0xffed, 0xffee, 0xfe03, 0xfe11, 0xff7e,
]);

/** The keysyms that type `text`; control characters other than line break and tab are dropped. */
export function keysymsOf(text) {
  const keysyms = [];
  for (const char of text) {
    const code = char.codePointAt(0);
    if (char === '\n') {
      keysyms.push(XK_RETURN);
    } else if (char === '\t') {
      keysyms.push(XK_TAB);
    } else if (code < 0x20 || (code >= 0x7f && code < 0xa0)) {
      continue;
    } else if (code <= 0xff) {
      keysyms.push(code);
    } else {
      keysyms.push(0x01000000 + code);
    }
  }
  return keysyms;
}

/** Whether Xvnc probably has no key code for `keysym` and maps one for it when it comes. */
function outsideTheKeyMap(keysym) {
  return keysym > 0xff && (keysym < 0xfd00 || keysym > 0xffff);
}

/**
 * Sends key events in the order they came, at most `chunk` presses of keysyms outside the key
 * map per `gap` ms; the rest wait. `send(keysym, code, down)` sends one event. It knows which
 * modifiers the remote has seen go down and not up, for a paste.
 */
export class KeySender {
  constructor(send, options = {}) {
    const {
      chunk = 16,
      gap = 150,
      now = () => performance.now(),
      // Called plainly: a browser refuses setTimeout called on another object.
      later = (fn, ms) => setTimeout(fn, ms),
    } = options;
    this._send = send;
    this._chunk = chunk;
    this._gap = gap;
    this._now = now;
    this._later = later;
    // Key events as [keysym, code, down], and pastes as functions.
    this._queue = [];
    // Modifiers sent down and not up: code to keysym.
    this._held = new Map();
    this._windowStart = -Infinity;
    this._left = 0;
    this._waiting = false;
  }

  /** One key event, as noVNC's keyboard gives it. */
  key(keysym, code, down) {
    this._queue.push([keysym, code, down]);
    this._pump();
  }

  /** `text` typed: each character pressed and released. */
  type(text) {
    for (const keysym of keysymsOf(text)) {
      this._queue.push([keysym, null, true], [keysym, null, false]);
    }
    this._pump();
  }

  /**
   * At its turn, `announce()` (the viewer tells the server about the text), then a plain
   * Ctrl+V: a Control the remote holds stays down, or Control_L goes down and up around the V,
   * and every other modifier it holds (Meta on a Mac, which noVNC sends as Alt_L) is let go of
   * while Control is down and pressed again after, so that its release, still to come from
   * noVNC, finds it down.
   */
  paste(announce) {
    this._queue.push(() => {
      announce();
      const others = [...this._held].filter(([, keysym]) => !isControl(keysym));
      const pressControl = others.length === this._held.size;
      if (pressControl) {
        this._send(XK_CONTROL_L, 'ControlLeft', true);
      }
      for (const [code, keysym] of others) {
        this._send(keysym, code, false);
      }
      this._send(XK_V, 'KeyV', true);
      this._send(XK_V, 'KeyV', false);
      if (pressControl) {
        this._send(XK_CONTROL_L, 'ControlLeft', false);
      }
      for (const [code, keysym] of others) {
        this._send(keysym, code, true);
      }
    });
    this._pump();
  }

  /**
   * Forgets what waits and which modifiers are down (for example when the person no longer
   * holds input; the relay lets go of the keys then).
   */
  clear() {
    this._queue = [];
    this._held.clear();
  }

  _pump() {
    while (this._queue.length > 0 && !this._waiting) {
      if (typeof this._queue[0] === 'function') {
        this._queue.shift()();
        continue;
      }
      const [keysym, code, down] = this._queue[0];
      if (down && outsideTheKeyMap(keysym)) {
        const now = this._now();
        if (now - this._windowStart >= this._gap) {
          this._windowStart = now;
          this._left = this._chunk;
        }
        if (this._left === 0) {
          this._later(() => {
            this._waiting = false;
            this._pump();
          }, this._gap - (now - this._windowStart));
          // Only once the timer is set: if setting it failed, keys are not held for ever.
          this._waiting = true;
          return;
        }
        this._left -= 1;
      }
      this._queue.shift();
      if (!down) {
        this._held.delete(code);
      } else if (code && MODIFIERS.has(keysym)) {
        this._held.set(code, keysym);
      }
      this._send(keysym, code, down);
    }
  }
}

function isControl(keysym) {
  return keysym === XK_CONTROL_L || keysym === XK_CONTROL_R;
}

/**
 * Watches `field`, the text area that has the focus while the person holds input, and types
 * what the input method commits through `sender`. Key presses that belong to the input method
 * are kept from the key handlers added to `field` after this one (noVNC's keyboard), so build
 * this first. What is being composed shows in `field`, which gets the class `composing`.
 */
export class Composer {
  constructor(field, sender) {
    this._field = field;
    this._sender = sender;
    // The text being composed, or null when no composition runs.
    this._composing = null;
    field.addEventListener('keydown', (event) => this._keydown(event));
    field.addEventListener('compositionstart', () => this._start());
    field.addEventListener('compositionupdate', (event) => {
      if (this._composing !== null) {
        this._composing = event.data;
      }
    });
    field.addEventListener('compositionend', (event) => this._end(event.data));
    field.addEventListener('input', (event) => this._input(event));
  }

  /** Whether a composition runs. */
  get composing() {
    return this._composing !== null;
  }

  /**
   * Types what is being composed now and ends the composition, before a click goes out: the
   * click must not reach the page before the text the person sees as typed.
   */
  commit() {
    if (this._composing === null) {
      return;
    }
    const text = this._composing;
    this._composing = null;
    this._field.classList.remove('composing');
    this._sender.type(text);
    // Moving the focus ends the composition in the person's input method; the compositionend
    // that follows types nothing more.
    this._field.blur();
    this._field.focus({ preventScroll: true });
    this._field.value = '';
  }

  /** Drops what is being composed, typing nothing (the person no longer holds input). */
  cancel() {
    this._composing = null;
    this._field.classList.remove('composing');
    this._field.value = '';
  }

  _keydown(event) {
    // keyCode 229 ('Process') is a key the input method takes, also the first one of a
    // composition; while it composes, every key is its own (Enter commits, Space converts).
    if (event.isComposing || event.keyCode === 229 || event.key === 'Process' || this.composing) {
      event.stopImmediatePropagation();
    }
  }

  _start() {
    this._composing = '';
    this._field.classList.add('composing');
  }

  _end(data) {
    const running = this._composing !== null;
    this._composing = null;
    this._field.classList.remove('composing');
    if (running && data) {
      this._sender.type(data);
    }
    this._field.value = '';
  }

  _input(event) {
    if (event.isComposing || this.composing) {
      return;
    }
    // Text put in without a composition: a phone's keyboard, an emoji picker, dictation.
    // Keys that noVNC handled never get here (it cancels them).
    const inserted = ['insertText', 'insertReplacementText'].includes(event.inputType);
    if (inserted && event.data) {
      this._sender.type(event.data);
    }
    this._field.value = '';
  }
}
