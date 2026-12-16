// What the daemon asks of a login page while a person signs in through it. Runs in an
// isolated world of its own: the page's scripts see neither this code nor what it keeps.
// `name` is one of the functions at the end, `args` its arguments.
(name, args) => {
  const KEY = '__budeulSignin';
  const made = globalThis[KEY] || (globalThis[KEY] = (() => {
    // Names this document. A new document has a new world and another name.
    const doc = crypto.randomUUID();
    const flat = (text) => String(text || '').replace(/\s+/g, ' ').trim();
    const trimmed = (path) => path.replace(/\/+$/, '');
    const at = (page) =>
      !!page && location.origin === page.origin && trimmed(location.pathname) === trimmed(page.path);

    const visible = (el) => {
      if (!el.isConnected) return false;
      if (!el.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true })) return false;
      const box = el.getBoundingClientRect();
      return box.width >= 2 && box.height >= 2;
    };
    const label = (el) => {
      const by = (el.getAttribute('aria-labelledby') || '').split(/\s+/).filter(Boolean)
        .map((id) => document.getElementById(id)?.textContent || '').join(' ');
      const named = flat(by) || flat(el.getAttribute('aria-label'));
      if (named) return named;
      if (el instanceof HTMLInputElement && !/^(button|submit|reset|image)$/.test(el.type)) {
        const own = [...(el.labels || [])].map((one) => one.innerText).join(' ');
        return flat(own) || flat(el.placeholder) || flat(el.title);
      }
      return flat(el.innerText) || flat(el.value) || flat(el.title);
    };
    const ROLES = {
      textbox: 'input,textarea,[role="textbox"]',
      button: 'button,input[type="submit"],input[type="button"],input[type="image"],[role="button"]',
      heading: 'h1,h2,h3,h4,h5,h6,[role="heading"]',
    };
    const matches = (candidate) => {
      if (candidate.id) return [...document.querySelectorAll(`[id="${CSS.escape(candidate.id)}"]`)];
      if (candidate.name) return [...document.querySelectorAll(`[name="${CSS.escape(candidate.name)}"]`)];
      const wanted = flat(candidate.label);
      return [...document.querySelectorAll(ROLES[candidate.role])].filter((el) => label(el) === wanted);
    };
    // The visible elements any of the candidates names, each once.
    const found = (candidates) => {
      const all = new Set();
      for (const candidate of candidates || []) {
        for (const el of matches(candidate)) if (visible(el)) all.add(el);
      }
      return [...all];
    };
    const field = (el) => el instanceof HTMLInputElement && !/^(button|submit|reset|image|checkbox|radio|file|hidden)$/.test(el.type);
    const shows = (page) => !(page.shows || []).length || found(page.shows).length > 0;

    // What was typed, by part, until it is cleared: `clear` finds copies of it by value.
    const typed = new Map();
    const parts = new Map();
    let expected = null;
    let strayed = 0;
    let leaked = false;

    // The browser writes the fields of a page to its session file, to restore them after a
    // restart: all but passwords and fields that say no. These say no while they hold what was
    // typed, and their forms for the copies that a site's script keeps in hidden fields.
    const quiet = new Map();
    const hush = (el) => {
      for (const one of [el, el.form]) {
        if (!one || quiet.has(one)) continue;
        quiet.set(one, one.getAttribute('autocomplete'));
        one.setAttribute('autocomplete', 'off');
      }
    };
    const unhush = () => {
      for (const [one, before] of quiet) {
        if (before === null) one.removeAttribute('autocomplete');
        else one.setAttribute('autocomplete', before);
      }
      quiet.clear();
    };

    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const setArea = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value').set;
    const boxes = () => {
      const all = [];
      const walk = (root) => {
        for (const el of root.querySelectorAll('*')) {
          if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) all.push(el);
          if (el.shadowRoot) walk(el.shadowRoot);
        }
      };
      walk(document);
      return all;
    };
    // The fields that hold what was typed into `only` (every part without it).
    const holding = (only) => {
      const wanted = [...typed].filter(([part]) => !only || only.includes(part));
      const values = new Set(wanted.map(([, value]) => value).filter((value) => value.length));
      const own = new Set(wanted.map(([part]) => parts.get(part)).filter(Boolean));
      const all = new Set([...boxes(), ...own]);
      return [...all].filter((el) => el.value && (own.has(el) || values.has(el.value)));
    };
    const blank = (only, tell) => {
      for (const el of holding(only)) {
        (el instanceof HTMLTextAreaElement ? setArea : setValue).call(el, '');
        if (tell) {
          el.dispatchEvent(new Event('input', { bubbles: true }));
          el.dispatchEvent(new Event('change', { bubbles: true }));
        }
      }
    };

    // Keys go to the field they are meant for or nowhere.
    const guard = (event) => {
      if (!expected || !event.isTrusted || event.composedPath()[0] === expected) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      strayed += 1;
    };
    for (const kind of ['keydown', 'keypress', 'beforeinput', 'compositionstart']) {
      window.addEventListener(kind, guard, true);
    }
    // The browser may keep this document for its back button: not with what was typed.
    window.addEventListener('pagehide', () => blank(null, false), true);
    const viaGet = (form, button) =>
      (button?.getAttribute('formmethod') || form.method || 'get').toLowerCase() === 'get';
    // A form without a method sends its fields in the address unless the page's own script
    // stops it. This listener is the last to see the event.
    window.addEventListener('submit', (event) => {
      const form = event.target;
      if (event.defaultPrevented || !(form instanceof HTMLFormElement) || !typed.size) return;
      if (viaGet(form, event.submitter)) {
        event.preventDefault();
        leaked = true;
      }
    });

    const only = (candidates) => {
      const all = found(candidates).filter(field);
      return all.length === 1 ? all[0] : null;
    };
    const usable = (el) => !el.disabled && !el.readOnly && el.getAttribute('aria-disabled') !== 'true';
    const deepest = (x, y) => {
      let el = document.elementFromPoint(x, y);
      while (el?.shadowRoot) {
        const inner = el.shadowRoot.elementFromPoint(x, y);
        if (!inner || inner === el) break;
        el = inner;
      }
      return el;
    };
    const focused = () => {
      let el = document.activeElement;
      while (el?.shadowRoot?.activeElement) el = el.shadowRoot.activeElement;
      return el;
    };
    const point = (el) => {
      el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
      const box = el.getBoundingClientRect();
      const x = box.left + box.width / 2;
      const y = box.top + box.height / 2;
      const hit = deepest(x, y);
      const takes = hit && (hit === el || el.contains(hit) || hit.closest?.('label')?.control === el);
      return takes ? { x, y } : { problem: 'covered' };
    };

    const look = (rule) => {
      const told = { doc, origin: location.origin, path: location.pathname, ready: document.readyState, leaked };
      const screen = (name, problem) => ({ ...told, screen: name, problem: problem || null });
      if (found(rule.person_check).length) return screen('person_check');
      if (at(rule.code) && shows(rule.code)) {
        const all = found(rule.code.field).filter(field);
        if (all.length === 1) return screen('code');
        if (all.length) return screen('other', 'ambiguous');
      }
      if (at(rule.approve) && shows(rule.approve)) return screen('approve');
      if (at(rule.login)) {
        const name = found(rule.login.username).filter(field);
        const word = found(rule.login.password).filter(field);
        const send = found(rule.login.submit);
        if (!name.length && !word.length) return screen('other');
        if (name.length > 1 || word.length > 1 || send.length > 1) return screen('other', 'ambiguous');
        if (!name.length || !word.length || !send.length) return screen('other', 'incomplete');
        if (word[0].type !== 'password') return screen('other', 'not_password');
        const form = word[0].form;
        const method = form?.getAttribute('method')?.trim().toLowerCase();
        if (method === 'get') return screen('other', 'get_form');
        return screen('login');
      }
      return screen('other');
    };

    const part = (rule, which) => {
      const [page, key] = which.split('.');
      return at(rule[page]) ? rule[page][key] : null;
    };
    const gone = { problem: 'gone' };

    return {
      look,
      // Where to click the one field `which` names, such as `login.password`.
      aim: (token, rule, which) => {
        if (token !== doc) return gone;
        const candidates = part(rule, which);
        if (!candidates) return { problem: 'moved' };
        const el = only(candidates);
        if (!el) return { problem: 'unclear' };
        if (which === 'login.password' && el.type !== 'password') return { problem: 'unclear' };
        if (!usable(el)) return { problem: 'disabled' };
        parts.set(which, el);
        return point(el);
      },
      // The field has the focus and whatever it held is selected; keys meant for it can go
      // nowhere else from here on.
      focus: (token, which) => {
        if (token !== doc) return gone;
        const el = parts.get(which);
        if (!el?.isConnected) return { problem: 'moved' };
        if (focused() !== el) el.focus({ preventScroll: true });
        if (focused() !== el) return { problem: 'unclear' };
        el.select();
        expected = el;
        strayed = 0;
        return { filled: el.value.length > 0 };
      },
      // Before the first key: from here the page may hold it.
      note: (token, which, value) => {
        if (token !== doc) return gone;
        const el = parts.get(which);
        if (!el?.isConnected) return { problem: 'moved' };
        hush(el);
        typed.set(which, value);
        return {};
      },
      // Whether the field holds what was typed and nothing went astray.
      holds: (token, which, exactly) => {
        expected = null;
        if (token !== doc) return gone;
        const el = parts.get(which);
        const loose = (text) => text.replace(/[\s-]/g, '').toLowerCase();
        const value = typed.get(which) || '';
        const same = !!el && (exactly ? el.value === value : loose(el.value) === loose(value));
        return same && el.isConnected && !strayed ? {} : { problem: 'mismatch' };
      },
      // The last look before the one click: everything is still what it was, and here is
      // the button.
      arm: (token, rule, page) => {
        if (token !== doc) return gone;
        if (look(rule).screen !== page) return { problem: 'moved' };
        for (const which of typed.keys()) {
          const el = parts.get(which);
          if (which.startsWith(`${page}.`) && (only(part(rule, which)) !== el || !el.value)) return { problem: 'moved' };
        }
        const all = found(rule[page].submit);
        if (all.length !== 1) return { problem: 'unclear' };
        if (!usable(all[0])) return { problem: 'disabled' };
        return point(all[0]);
      },
      // Empties the fields that hold what was typed, and says how many still do.
      clear: (token, which) => {
        expected = null;
        if (token !== doc) return gone;
        blank(which, true);
        return { left: holding(which).length };
      },
      // Whether the page has put it back by now. Forgets what was typed when it has not.
      left: (token, which) => {
        if (token !== doc) return gone;
        const left = holding(which).length;
        if (!left) for (const key of [...typed.keys()]) if (!which || which.includes(key)) typed.delete(key);
        if (!typed.size) unhush();
        return { left };
      },
    };
  })());
  return made[name](...args);
}
