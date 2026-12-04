// The built-in live viewer: the browser's screen through the daemon's RFB relay, who drives,
// and, for a controller token, taking control and handing it back.
//
// The token comes from the URL fragment (/live/#token=...), which a browser never sends to a
// server. It is taken off the address at once and kept in memory only, so a reload needs the
// link again. It goes to the daemon as a WebSocket subprotocol beside 'binary' (the one the
// daemon answers), and as a bearer token; never in an address, which proxies log.
//
// Keys go through a hidden text field rather than noVNC's canvas, so that the person's input
// method composes (see ime.js) and their browser pastes into it (see paste.js); noVNC's own
// keyboard handler reads the field's keys.
import Keyboard from './novnc/core/input/keyboard.js';
import RFB from './novnc/core/rfb.js';
import { isIOS, isMac } from './novnc/core/util/browser.js';
import { Composer, KeySender } from './ime.js';
import { Paster, forgetWhenProvided } from './paste.js';

const token = new URLSearchParams(location.hash.slice(1)).get('token');
history.replaceState(null, '', location.pathname + location.search);

const element = (id) => document.getElementById(id);
const connection = element('connection');
const driver = element('driver');
const help = element('help');
const take = element('take');
const release = element('release');
const reconnect = element('reconnect');
const you = element('you');
const notice = element('notice');
const area = element('screen');
const field = element('ime');

let rfb = null;
let view = null;
let polling = null;

const sender = new KeySender((keysym, code, down) => {
  if (rfb) {
    rfb.sendKey(keysym, code, down);
  }
});
let typing = false;
// Before the keyboard: they keep the input method's key presses and the paste shortcut from it.
const composer = new Composer(field, sender);
new Paster(field, sender, composer, {
  mac: isMac() || isIOS(),
  holding: () => typing,
  announce: (text) => {
    if (rfb) {
      rfb.clipboardPasteFrom(text);
    }
  },
  refuse: (message) => {
    notice.textContent = message;
  },
});
const keyboard = new Keyboard(field);
keyboard.onkeyevent = (keysym, code, down) => sender.key(keysym, code, down);

/**
 * Drops the pasted text noVNC keeps (in a field of its own, as of the vendored 1.7.0) to answer
 * Xvnc's request for it: once given, at hand-back and when the connection ends.
 */
function forgetPaste() {
  if (rfb) {
    rfb._clipboardText = null;
  }
}
forgetWhenProvided(RFB.messages, forgetPaste);

/** Keys go out only while this person holds input; noVNC drops them otherwise too. */
function holdKeys(holding) {
  if (holding === typing) {
    return;
  }
  typing = holding;
  if (holding) {
    keyboard.grab();
    field.focus({ preventScroll: true });
  } else {
    composer.cancel();
    keyboard.ungrab();
    sender.clear();
    forgetPaste();
    field.blur();
  }
}

// A press on the screen: what is being composed goes first, then the click; the field moves
// to the pointer, where the input method shows its candidates, and keeps the focus.
area.addEventListener(
  'mousedown',
  (event) => {
    composer.commit();
    const box = area.getBoundingClientRect();
    field.style.left = event.clientX - box.left + 'px';
    field.style.top = event.clientY - box.top + 'px';
    if (typing) {
      field.focus({ preventScroll: true });
    }
  },
  true,
);

function connect() {
  const url = new URL('../v1/live', location.href);
  url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
  url.search = '';
  rfb = new RFB(element('screen'), url.href, {
    shared: true,
    wsProtocols: ['binary', 'live-token.' + token],
  });
  rfb.scaleViewport = true;
  rfb.focusOnClick = false;
  rfb.viewOnly = !(view && view.holds_input);
  rfb.addEventListener('connect', () => {
    connection.textContent = 'Connected';
    reconnect.hidden = true;
  });
  rfb.addEventListener('disconnect', (event) => {
    connection.textContent = event.detail.clean ? 'Disconnected' : 'Connection lost';
    reconnect.hidden = false;
    forgetPaste();
    rfb = null;
  });
  connection.textContent = 'Connecting';
}

function render() {
  const who = view.holder || 'a person';
  const states = {
    agent: 'The agent drives; your input is not sent.',
    help_requested: 'The agent asks for a person.',
    human: view.holds_input
      ? 'You hold control: your keys and clicks go to the browser.'
      : who + ' holds control.',
    paused: 'Paused by ' + who + '.',
  };
  driver.textContent = states[view.control] || view.control;
  help.hidden = !view.help;
  help.textContent = view.help ? 'Request: ' + view.help.message : '';
  you.textContent = view.label + ' (' + view.role + ')';
  take.hidden = view.role !== 'controller' || view.holds_input;
  release.hidden = !view.holds_input;
  holdKeys(view.holds_input);
  if (rfb) {
    rfb.viewOnly = !view.holds_input;
  }
}

async function poll() {
  try {
    const response = await fetch('../v1/live/state', {
      headers: { Authorization: 'Bearer ' + token },
      cache: 'no-store',
    });
    if (response.status === 401) {
      clearInterval(polling);
      holdKeys(false);
      driver.textContent = 'This link is unknown or has expired; ask for a new one.';
      take.hidden = true;
      release.hidden = true;
      return;
    }
    if (!response.ok) {
      throw new Error('HTTP ' + response.status);
    }
    view = await response.json();
    render();
  } catch (error) {
    driver.textContent = 'Cannot read the state: ' + error.message;
  }
}

async function control(action) {
  notice.textContent = '';
  try {
    const response = await fetch('../v1/control/' + action, {
      method: 'POST',
      headers: { Authorization: 'Bearer ' + token, 'Content-Type': 'application/json' },
      body: JSON.stringify(view ? { by: view.label } : {}),
      cache: 'no-store',
    });
    if (!response.ok) {
      const body = await response.json().catch(() => null);
      notice.textContent =
        body && body.error ? body.error.message : 'Refused: HTTP ' + response.status;
    }
  } catch (error) {
    notice.textContent = 'Cannot reach the browser: ' + error.message;
  }
  await poll();
  if (typing) {
    field.focus({ preventScroll: true });
  }
}

if (!token) {
  connection.textContent = 'No token';
  driver.textContent = 'Open this page with the link you were given (it ends in #token=...).';
} else {
  take.addEventListener('click', () => control('take'));
  release.addEventListener('click', () => control('release'));
  reconnect.addEventListener('click', connect);
  polling = setInterval(poll, 1000);
  poll().then(connect);
}
