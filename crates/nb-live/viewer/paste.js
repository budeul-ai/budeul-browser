// Pasting the person's clipboard text into the remote browser.
//
// The paste shortcut (Cmd+V on a Mac, Ctrl+V elsewhere) is left to the person's browser, which
// then fires a `paste` event on the focused field with the clipboard's text; reading the text
// there needs no permission. The key that caused it is kept from noVNC's keyboard, so it does
// not also go to the remote. The text goes to Xvnc as RFB's extended clipboard (the viewer
// announces it; Xvnc asks for it when the remote browser reads its clipboard), and a plain
// Ctrl+V goes after it through the `KeySender`, in order with the keys typed before.
//
// Nothing comes back: Xvnc runs with -SendCutText=0, so text copied in the remote browser never
// reaches this page.

// The relay ends a connection whose ClientCutText is longer than 64 KiB (MAX_CUT_TEXT in
// filter.rs). noVNC sends the text deflated, after 4 bytes of flags; deflate makes a text that
// does not compress at most a few dozen bytes longer, so one whose inflated form keeps 512
// bytes under 64 KiB always passes.
export const MAX_PROVIDED = 64 * 1024 - 512;

const encoder = new TextEncoder();

/**
 * The length of what noVNC deflates for `text`: a 4-byte length, then the UTF-8 of the text
 * with every line break made CRLF, and a NUL.
 */
export function providedBytes(text) {
  return 4 + encoder.encode(text.replace(/\r\n|\r|\n/g, '\r\n')).length + 1;
}

/** Whether `event` is the platform's paste shortcut, Shift allowed (paste as plain text). */
export function isPasteKey(event, mac) {
  const command = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  if (!command || event.altKey) {
    return false;
  }
  // The V of the layout, or the key where V is when the layout gives no Latin letter there
  // (Korean, Russian): the shortcut a browser takes.
  return /^v$/i.test(event.key) || (event.code === 'KeyV' && !/^[a-z]$/i.test(event.key));
}

/**
 * Pastes into the remote what the person pastes into `field`, while `holding()` says they hold
 * input. Build it before noVNC's keyboard handler is added to `field`, so that it keeps the
 * paste shortcut from it.
 *
 * `announce(text)` gives the text to noVNC; `refuse(message)` shows why a paste was refused;
 * `mac` says which shortcut pastes.
 */
export class Paster {
  constructor(field, sender, composer, options) {
    const { mac, holding, announce, refuse } = options;
    this._sender = sender;
    this._composer = composer;
    this._mac = mac;
    this._holding = holding;
    this._announce = announce;
    this._refuse = refuse;
    field.addEventListener('keydown', (event) => this._keydown(event));
    field.addEventListener('paste', (event) => this._paste(event));
  }

  _keydown(event) {
    // Not prevented: the person's browser pastes and fires the paste event.
    if (isPasteKey(event, this._mac)) {
      event.stopImmediatePropagation();
    }
  }

  _paste(event) {
    // The text goes to the remote, never into the field.
    event.preventDefault();
    if (!this._holding()) {
      return;
    }
    const data = event.clipboardData ? event.clipboardData.getData('text/plain') : '';
    // A lone surrogate would make noVNC's UTF-8 encoder throw; it becomes U+FFFD.
    const text = typeof data.toWellFormed === 'function' ? data.toWellFormed() : data;
    if (!text) {
      return;
    }
    const size = providedBytes(text);
    if (size > MAX_PROVIDED) {
      this._refuse(
        'Not pasted: the text is ' + kib(size, Math.ceil) + ' KiB; at most ' +
          kib(MAX_PROVIDED, Math.floor) + ' KiB can be pasted.',
      );
      return;
    }
    this._composer.commit();
    this._sender.paste(() => this._announce(text));
  }
}

/**
 * Calls `forget()` each time noVNC has given the pasted text to the server (`messages` is
 * noVNC's `RFB.messages`). Xvnc keeps what it was given and answers the remote's later reads
 * itself, asking again only after a new announcement, so the page need not keep it.
 */
export function forgetWhenProvided(messages, forget) {
  const provide = messages.extendedClipboardProvide;
  messages.extendedClipboardProvide = function (...args) {
    try {
      return provide.apply(this, args);
    } finally {
      forget();
    }
  };
}

function kib(bytes, round) {
  return (round((bytes / 1024) * 10) / 10).toFixed(1);
}
