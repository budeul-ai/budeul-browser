(() => {
  if (globalThis.__budeulBrowser) return;

  // ---- What the driver asks about elements, in this world of the driver's own ----------
  const flat = (text) => text.replace(/\s+/g, ' ').trim();
  // One line of at most `max` characters: the start of a longer text. A long text is cut
  // before it is looked through, because a row or an article can hold a whole page.
  const squash = (value, max = 80) => {
    const text = flat(String(value || '').slice(0, max * 16));
    return text.length > max ? text.slice(0, max) + '…' : text;
  };
  // The same, keeping both ends of a longer text: the verb of a Korean label stands last.
  const ends = (value, max) => {
    const raw = String(value || '');
    const whole = raw.length <= max * 16;
    const head = flat(whole ? raw : raw.slice(0, max * 8));
    if (whole && head.length <= max) return head;
    const tail = whole ? head : flat(raw.slice(-max * 8));
    const half = Math.floor(max / 2);
    return `${head.slice(0, half)} … ${tail.slice(-half)}`;
  };
  // The same, keeping the end: a question ends next to its buttons.
  const tailOf = (value, max) => {
    const raw = String(value || '');
    const text = flat(raw.length > max * 16 ? raw.slice(-max * 16) : raw);
    return text.length > max ? `…${text.slice(-max)}` : text;
  };
  const up = (node) => node.parentNode || node.host || null;
  const inside = (root, node) => {
    for (let at = node; at; at = up(at)) if (at === root) return true;
    return false;
  };
  // The element a node is or is in. A hit test can also answer with a pseudo-element
  // (`::before`, `::after`, `::marker`), which is no node in script: it stands for the
  // element it belongs to, where a click on it goes.
  const elementOf = (node) => {
    const real = node && node.nodeType === undefined && node.element ? node.element : node;
    return real && real.nodeType !== 1 ? real.parentElement : real;
  };
  const SECRETS = ['current-password', 'new-password', 'one-time-code', 'cc-number', 'cc-csc'];
  const attribute = (el, name) => String(el.getAttribute(name) || '').trim().toLowerCase();
  // Text the page draws as dots, as bank and card pages do with a PIN field that is not a
  // password field. The same three tests as the outline's (tree.rs).
  const masked = (el) => {
    const security = getComputedStyle(el).webkitTextSecurity;
    return !!security && security !== 'none';
  };
  const secret = (el) =>
    attribute(el, 'type') === 'password' ||
    attribute(el, 'autocomplete').split(/\s+/).some((token) => SECRETS.includes(token)) ||
    masked(el);
  const disabled = (el) =>
    el.matches(':disabled') || !!el.closest('[aria-disabled="true"]');
  // An element that only passes its children on (`display: contents`, as a link around a
  // card often is) has no box of its own: it shows when something inside it does.
  const shown = (el) => {
    const style = getComputedStyle(el);
    if (el.getClientRects().length > 0) return style.visibility === 'visible';
    if (style.display !== 'contents') return false;
    let left = 200;
    for (const inner of el.querySelectorAll('*')) {
      if (left-- <= 0) break;
      if (inner.getClientRects().length > 0 && getComputedStyle(inner).visibility === 'visible') return true;
    }
    return false;
  };
  // Input types a person types text into; the others take a value some other way.
  const TYPED = ['', 'text', 'search', 'url', 'tel', 'email', 'password', 'number'];
  const VALUED = ['date', 'time', 'datetime-local', 'month', 'week', 'color', 'range'];
  // How a field takes text: typed, set as a value, typed into editable content, or not at all.
  const takes = (el) => {
    const tag = el.localName;
    if (tag === 'textarea') return 'text';
    if (tag === 'input') {
      const type = attribute(el, 'type');
      if (TYPED.includes(type)) return 'text';
      if (VALUED.includes(type)) return 'value';
      // An unknown type is a text field.
      return ['checkbox', 'radio', 'file', 'button', 'submit', 'reset', 'image', 'hidden'].includes(type)
        ? ''
        : 'text';
    }
    return el.isContentEditable ? 'content' : '';
  };
  const readonly = (el) => el.readOnly === true || attribute(el, 'aria-readonly') === 'true';
  // Let the browser parse a value on a detached copy with the same constraints. A bad date
  // clears the field, a bad colour becomes black, and a range clamps and rounds its input.
  // Accept spelling changes (for example 2.0 to 2) without changing the requested number.
  const acceptedValue = (el, value) => {
    const trial = el.cloneNode(false);
    trial.value = value;
    if (el.type === 'range') {
      const number = document.createElement('input');
      number.type = 'number';
      number.value = value;
      if (trial.valueAsNumber !== number.valueAsNumber) return null;
    } else if (el.type === 'color') {
      if (trial.value === '#000000' && value !== '#000000') {
        // Distinguish black from the input's fallback. A canvas ignores invalid colours,
        // so they stay white, and resolves expressions such as color-mix to a concrete colour.
        const paint = new OffscreenCanvas(1, 1).getContext('2d');
        if (!paint || value.trim().toLowerCase() === 'currentcolor') return null;
        paint.fillStyle = '#ffffff';
        paint.fillStyle = value;
        trial.value = paint.fillStyle;
        if (trial.value !== '#000000') return null;
      }
    } else if (value !== '' && trial.value === '') return null;
    return trial.value;
  };
  const notifyChange = (el) => {
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const checkState = (el) => {
    if (el.localName === 'input' && ['checkbox', 'radio'].includes(attribute(el, 'type'))) {
      return el.checked;
    }
    const role = attribute(el, 'role');
    if (['checkbox', 'switch', 'radio', 'menuitemcheckbox', 'menuitemradio'].includes(role)) {
      return attribute(el, 'aria-checked') === 'true';
    }
    return null;
  };

  const ROLES = {
    dialog: 'dialog', nav: 'navigation', header: 'banner', footer: 'contentinfo',
    aside: 'complementary', form: 'form', main: 'main', button: 'button', a: 'link',
    img: 'img', iframe: 'iframe', section: 'region', textarea: 'textbox', select: 'combobox',
  };
  const inputRole = (el) => {
    const type = attribute(el, 'type');
    if (['checkbox', 'radio'].includes(type)) return type;
    if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button';
    if (type === 'search') return 'searchbox';
    return type === 'range' ? 'slider' : 'textbox';
  };
  const roleOf = (el) =>
    attribute(el, 'role').split(/\s+/)[0] ||
    (el.localName === 'input' ? inputRole(el) : ROLES[el.localName]) || '';
  const byId = (el, ids) =>
    ids.split(/\s+/).map((id) => {
      const root = el.getRootNode();
      const found = root.getElementById ? root.getElementById(id) : null;
      return found ? found.textContent : '';
    }).join(' ');
  // A name for an element without asking the accessibility tree: its label, or for the kinds
  // of element that are named by what is in them, that.
  // With `max`, a longer name keeps both its ends (what the approval guard reads).
  const nameOf = (el, max) => {
    const cut = max ? (value) => ends(value, max) : squash;
    const label = cut(el.getAttribute('aria-label'));
    if (label) return label;
    const labelled = el.getAttribute('aria-labelledby');
    if (labelled) {
      const text = cut(byId(el, labelled));
      if (text) return text;
    }
    const role = roleOf(el);
    if (['dialog', 'alertdialog'].includes(role)) {
      const heading = el.querySelector('h1,h2,h3,h4,h5,h6,[role="heading"]');
      if (heading) return cut(heading.textContent);
    }
    if (['button', 'link', 'tab', 'menuitem', 'option'].includes(role)) {
      return cut(el.textContent) || cut(el.getAttribute('title'));
    }
    if (el.localName === 'img') return cut(el.getAttribute('alt'));
    return '';
  };
  const tagOf = (el) => {
    if (el.id) return `${el.localName}#${squash(el.id, 40)}`;
    const first = el.classList && el.classList[0];
    return first ? `${el.localName}.${squash(first, 40)}` : el.localName;
  };
  // What covers a point, said so that a model can find it: the element or its nearest named
  // ancestor; without one, a dialog that shares a container with it, as a backdrop does.
  const coverOf = (hit) => {
    for (let at = hit; at && at.nodeType === 1; at = elementOf(up(at))) {
      const name = nameOf(at);
      if (name) return { named: at, role: roleOf(at) || at.localName, name };
    }
    for (let at = elementOf(up(hit)); at && at.nodeType === 1; at = elementOf(up(at))) {
      if (!at.querySelector) continue;
      const dialog = at.querySelector('dialog,[role="dialog"],[role="alertdialog"],[aria-modal="true"]');
      if (dialog && nameOf(dialog)) {
        return { named: dialog, role: roleOf(dialog) || 'dialog', name: nameOf(dialog), beside: true };
      }
    }
    return { named: null };
  };

  // ---- What the approval guard is told of a step's target ---------------------------------
  // A form is asked through the prototype's own methods and from its attributes: the page
  // can put a control of any name in it (`<input name=action>`, `<input name=getAttribute>`),
  // and the form then answers that name with the control.
  const proto = Element.prototype;
  const controlsOf = Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, 'elements').get;
  // `a.compareDocumentPosition(b) & 4`: b comes after a in the document.
  const comesAfter = Node.prototype.compareDocumentPosition;
  const written = (el, name) => proto.getAttribute.call(el, name);
  const address = (to) => {
    try {
      return String(new URL(to, document.baseURI).href).slice(0, 2000);
    } catch (error) {
      return '';
    }
  };
  const submits = (el) =>
    (el.localName === 'button' && !['button', 'reset'].includes(attribute(el, 'type'))) ||
    (el.localName === 'input' && ['submit', 'image'].includes(attribute(el, 'type')));
  const says = (button) =>
    nameOf(button, 300) || ends(button.getAttribute('value'), 300) ||
    ends(button.getAttribute('alt'), 300) || ends(button.getAttribute('title'), 300);
  // The kinds of field among `controls`, each once: at most 32 kinds from the first 200. A
  // kind is the tag, the `type` and what `autocomplete` asks for.
  const kindsOf = (controls) => {
    const kinds = [];
    const seen = new Set();
    let looked = 0;
    for (const control of controls) {
      if (++looked > 200 || kinds.length >= 32) break;
      const tag = control.localName;
      if (tag !== 'input' && tag !== 'select' && tag !== 'textarea') continue;
      const kind = {
        tag,
        type: tag === 'input' ? attribute(control, 'type').slice(0, 40) : '',
        autocomplete: attribute(control, 'autocomplete').slice(0, 80),
      };
      const key = `${kind.tag} ${kind.type} ${kind.autocomplete}`;
      if (seen.has(key)) continue;
      seen.add(key);
      kinds.push(kind);
    }
    return kinds;
  };
  // What a form sends: each field with its value, in the order of the document, at most
  // 200 of them. Of a field that takes a secret only whether it holds something: its text
  // never leaves the page. A long value keeps its start, with its length and a sum of all
  // of it behind, so that a change anywhere in it shows.
  const VALUE_CHARS = 4000;
  const sum = (text) => {
    let a = 0x811c9dc5;
    let b = 0x1505;
    for (let at = 0; at < text.length; at += 1) {
      const code = text.charCodeAt(at);
      a = Math.imul(a ^ code, 0x01000193) >>> 0;
      b = (Math.imul(b, 33) + code) >>> 0;
    }
    return a.toString(16) + b.toString(16);
  };
  const whole = (value) => {
    const text = String(value == null ? '' : value);
    return text.length <= VALUE_CHARS
      ? text
      : `${text.slice(0, VALUE_CHARS)}… (${text.length} characters, sum ${sum(text)})`;
  };
  // The words of an element's label without what the fields inside the label hold: the
  // text of a textarea and the options of a select are values, not names.
  const HELD = /^(select|textarea|script|style)$/;
  const labelOf = (el, max = 80) => {
    const label = el.labels && el.labels[0];
    if (!label) return '';
    let text = '';
    const walk = (node) => {
      for (const child of node.childNodes) {
        if (text.length > max * 16) return;
        if (child.nodeType === 3) text += child.data;
        else if (child.nodeType === 1 && !HELD.test(child.localName)) walk(child);
      }
    };
    walk(label);
    return squash(text, max);
  };
  const EDITED = '[contenteditable=""],[contenteditable="true"],[contenteditable="plaintext-only"]';
  const fieldName = (el) =>
    squash(el.getAttribute('aria-label'), 200) ||
    squash(byId(el, el.getAttribute('aria-labelledby') || ''), 200) ||
    labelOf(el, 200) ||
    squash(el.getAttribute('placeholder'), 200) || squash(el.getAttribute('name'), 200) ||
    squash(el.id, 200);
  const valuesOf = (controls) => {
    const values = [];
    for (const control of controls) {
      if (values.length >= 200) break;
      const tag = control.localName;
      const type = tag === 'input' ? attribute(control, 'type') : '';
      const edited = tag !== 'input' && tag !== 'select' && tag !== 'textarea';
      if (edited && !control.isContentEditable) continue;
      if (['submit', 'button', 'reset', 'image'].includes(type)) continue;
      if (!edited && control.matches(':disabled')) continue;
      const name = fieldName(control);
      if (!edited && secret(control)) {
        values.push({ name, value: '', secret: true, filled: String(control.value || '') !== '' });
      } else if (type === 'hidden') {
        // Keep the submitted value for review and rechecking, out of the tool result.
        values.push({ name, value: whole(control.value), hidden: true });
      } else if (type === 'checkbox' || type === 'radio') {
        values.push({ name, value: control.checked ? 'on' : '' });
      } else if (tag === 'select') {
        const chosen = Array.from(control.selectedOptions || []).slice(0, 50)
          .map((option) => squash(option.label || option.textContent, 200));
        values.push({ name, value: chosen.join(', ') });
      } else if (type === 'file') {
        const files = Array.from(control.files || []).slice(0, 50).map((file) => file.name);
        values.push({ name, value: whole(files.join(', ')) });
      } else {
        values.push({ name, value: whole(edited ? control.textContent : control.value) });
      }
    }
    return values;
  };
  const formName = (form) => {
    const label = squash(written(form, 'aria-label'));
    if (label) return label;
    const labelled = written(form, 'aria-labelledby');
    return labelled ? squash(byId(form, labelled)) : '';
  };
  // The form an element belongs to, or null outside a form. A field outside any form gets
  // what stands around it with the nearest button that comes after it (`implied`): pages
  // that send what a field holds from a script have no form to ask, and the button that
  // sends stands behind its field. A button somewhere before the field is not taken for it.
  const formOf = (el) => {
    // The control the element is or is inside says which form it is of; that need not be
    // the form around it (`<button form=...>`).
    const control = proto.closest.call(el, 'button,input,select,textarea');
    const owner = el instanceof HTMLFormElement ? el : control && control.form;
    const form = owner instanceof HTMLFormElement ? owner : proto.closest.call(el, 'form');
    if (form) {
      const controls = Array.from(controlsOf.call(form)).slice(0, 200);
      const by = control && submits(control) ? control : null;
      const button =
        by || controls.find(submits) || proto.querySelector.call(form, 'input[type="image" i]');
      const action = (by && by.getAttribute('formaction')) || written(form, 'action');
      const own = !!by && by.hasAttribute('formmethod');
      const method = String((own ? by.getAttribute('formmethod') : written(form, 'method')) || '')
        .trim().toLowerCase();
      return {
        name: formName(form),
        action: action ? address(action) : String(document.URL).slice(0, 2000),
        method: ['post', 'dialog'].includes(method) ? method : 'get',
        fields: kindsOf(controls),
        values: valuesOf(controls),
        submit: button ? says(button) : '',
        implied: false,
      };
    }
    const named = proto.closest.call(el, '[role="form"]');
    if (!named && !takes(el)) return null;
    const buttons = 'button,[role="button"],input[type="submit" i],input[type="button" i]';
    let around = named;
    let button = named ? proto.querySelector.call(named, buttons) : null;
    for (let at = elementOf(up(el)), depth = 0; !around && at && at.nodeType === 1 && depth < 6;
      at = elementOf(up(at)), depth += 1) {
      const after = Array.from(proto.querySelectorAll.call(at, buttons)).slice(0, 200)
        .find((other) => comesAfter.call(el, other) & 4);
      if (after) [around, button] = [at, after];
    }
    if (!around) return null;
    const fields = `input,select,textarea,${EDITED}`;
    // A script-driven search often puts Search before its only field,
    // followed by a non-submit clear button. Infer Enter from Search only
    // for this unambiguous group. A real form's default submitter above,
    // a direct click, or any other action keeps the ordinary guard.
    if (!named && el.localName === 'input' && el.value &&
        (attribute(el, 'type') === 'search' || attribute(el, 'role') === 'searchbox' ||
         (attribute(el, 'role') === 'combobox' && /search|검색/i.test(fieldName(el)))) &&
        button.localName === 'button' && attribute(button, 'type') === 'button' &&
        !button.form && /^(삭제|검색어 삭제|clear|clear search)$/i.test(says(button))) {
      const siblings = proto.querySelectorAll.call(around, buttons);
      const search = siblings[0];
      if (siblings.length === 2 && siblings[1] === button &&
          search.localName === 'button' && !search.form && !disabled(search) && shown(search) &&
          /^(검색|search)$/i.test(says(search)) && (comesAfter.call(search, el) & 4) &&
          proto.querySelectorAll.call(around, fields).length === 1) {
        button = search;
      }
    }
    return {
      name: named ? formName(named) : '',
      action: '',
      method: '',
      fields: kindsOf(proto.querySelectorAll.call(around, 'input,select,textarea')),
      values: valuesOf(Array.from(proto.querySelectorAll.call(around, fields)).slice(0, 400)),
      submit: button ? says(button) : '',
      implied: true,
    };
  };
  // The link an element is or is inside, through shadow roots: where it goes, and the file
  // name it asks the browser to save under.
  const linkOf = (el) => {
    for (let at = el; at && at.nodeType === 1; at = elementOf(up(at))) {
      if ((at.localName !== 'a' && at.localName !== 'area') || !at.hasAttribute('href')) continue;
      return {
        href: address(at.getAttribute('href')),
        download: at.hasAttribute('download') ? squash(at.getAttribute('download'), 200) : null,
      };
    }
    return { href: null, download: null };
  };
  // What stands around an element and tells it from another of the same name: the nearest
  // dialog, table row, list item, group or article it is in, by its name or else its text.
  const AROUND = 'dialog,[role="dialog"],[role="alertdialog"],tr,[role="row"],li,' +
    '[role="listitem"],fieldset,[role="group"],[role="radiogroup"],article,[role="article"]';
  const contextOf = (el) => {
    try {
      for (let at = elementOf(up(el)), depth = 0; at && at.nodeType === 1 && depth < 12;
        at = elementOf(up(at)), depth += 1) {
        if (!proto.matches.call(at, AROUND)) continue;
        return nameOf(at, 300) || ends(at.textContent, 300) || null;
      }
    } catch (error) { /* a form that answers for its controls' names */ }
    return null;
  };
  // The question of the modal an element is in: what its `aria-describedby` names, else
  // its text without its title and without what its buttons say. A long one keeps its end,
  // which stands next to the buttons. Null outside a modal.
  const MODAL = 'dialog,[role="dialog"],[role="alertdialog"],[aria-modal="true"]';
  const UNREAD = 'button,[role="button"],input,select,textarea,script,style,template';
  const questionOf = (el) => {
    try {
      let modal = null;
      for (let at = el, depth = 0; at && at.nodeType === 1 && depth < 40;
        at = elementOf(up(at)), depth += 1) {
        if (proto.matches.call(at, MODAL)) { modal = at; break; }
      }
      if (!modal) return null;
      const described = written(modal, 'aria-describedby');
      const said = described ? tailOf(byId(modal, described), 1000) : '';
      if (said) return said;
      const titles = new Set();
      const root = modal.getRootNode();
      for (const id of String(written(modal, 'aria-labelledby') || '').split(/\s+/)) {
        const title = id && root.getElementById ? root.getElementById(id) : null;
        if (title) titles.add(title);
      }
      if (!titles.size) {
        const heading = proto.querySelector.call(modal, 'h1,h2,h3,h4,h5,h6,[role="heading"]');
        if (heading) titles.add(heading);
      }
      const walker = document.createTreeWalker(modal, 5, {
        acceptNode: (node) => (node.nodeType === 1 && (titles.has(node) || proto.matches.call(node, UNREAD)) ? 2 : 1),
      });
      const parts = [];
      let read = 0;
      for (let node = walker.nextNode(), seen = 0; node && seen < 5000 && read < 64000;
        node = walker.nextNode(), seen += 1) {
        if (node.nodeType !== 3) continue;
        parts.push(node.data);
        read += node.data.length;
      }
      return tailOf(parts.join(' '), 1000) || null;
    } catch (error) { /* a page that took the walker away */ }
    return null;
  };
  // The element whose activation a press on `hit` runs: the closest element around it that
  // a click works (a link, a button, a control, something with such a role); a label stands
  // for its control. Null when there is none.
  const ACTS = 'a[href],area[href],button,summary,select,textarea,input:not([type="hidden" i]),' +
    '[role="button"],[role="link"],[role="menuitem"],[role="menuitemcheckbox"],' +
    '[role="menuitemradio"],[role="tab"],[role="option"],[role="checkbox"],[role="radio"],' +
    '[role="switch"]';
  const activated = (hit) => {
    for (let at = hit, depth = 0; at && at.nodeType === 1 && depth < 80;
      at = elementOf(up(at)), depth += 1) {
      if (at.localName === 'label' && at.control) return at.control;
      if (proto.matches.call(at, ACTS)) return at;
    }
    return null;
  };
  // Whether a press on `hit`, which is `el` or inside it, works another element than `el`.
  const worksAnother = (el, hit) => {
    try {
      const acts = activated(hit);
      return !!acts && acts !== el;
    } catch (error) { /* a form that answers for its controls' names */ }
    return false;
  };
  // The option of a native select that `wanted` names: by its label, its value, or its
  // label without regard to case.
  const optionLabel = (option) => squash(option.label || option.textContent, 200);
  const optionOf = (el, wanted) => {
    const options = Array.from(el.options);
    const want = squash(wanted, 200);
    return options.find((o) => optionLabel(o) === want) ||
      options.find((o) => o.value === wanted) ||
      options.find((o) => optionLabel(o).toLowerCase() === want.toLowerCase()) || null;
  };
  // What the approval guard is told of an element beyond what it is: the words on and
  // around it and the form it sends. Gathered only for a step the guard judges by words
  // (`judged`): a click, a tick, a choice, a key. Typing into a field costs none of it.
  const wordsOf = (el, judged) => (judged ? {
    role: roleOf(el) || el.localName,
    name: nameOf(el, 300) || labelOf(el) || squash(el.getAttribute('placeholder')),
    text: ends(el.textContent, 300),
    form: formOf(el),
    ...linkOf(el),
    context: contextOf(el),
    question: questionOf(el),
  } : {
    role: roleOf(el) || el.localName,
    name: nameOf(el) || labelOf(el) || squash(el.getAttribute('placeholder')),
    text: squash(el.textContent, 200),
  });
  // What a person about to approve a step is told of its target, as the page is now.
  const factsOf = (el, judged) => ({
    tag: el.localName,
    type: attribute(el, 'type'),
    ...wordsOf(el, judged),
    secret: secret(el),
    takes: takes(el),
    readonly: readonly(el),
  });

  // ---- While the agent types, nothing it sends lands in a secret field ------------------
  // The driver says for how long it is typing and into what (`watch`). Until then input
  // aimed at a secret field is cancelled here, before the page's own listeners hear of it,
  // so a focus change the driver has not seen yet lets no character through; text an input
  // method composes cannot be cancelled and is taken out again. A person's typing is never
  // touched: the watch ends with the step, or by itself a moment after the driver last
  // renewed it.
  // ---- Bringing an element into view ------------------------------------------------
  // Only what a person can scroll is moved: a box whose overflow is `auto`, `scroll` or
  // `overlay` on that axis, and the page unless its overflow is hidden. A box with
  // `overflow: hidden` (a map, a carousel) is scrolled by its page's own script, which knows
  // where it is; moving it from outside puts the page out of step with itself (a map was
  // seen to move 402 px under its panels). An element that only such a box can bring into
  // view stays where it is, and the step says it is covered or not visible.
  // The boxes moved since the step began, each once, with where they were: [box, left, top],
  // with no box for the page itself.
  let revealed = [];
  const scrolls = (overflow) => overflow === 'auto' || overflow === 'scroll' || overflow === 'overlay';
  // The box an element is laid out in: its slot when it is slotted, else its parent,
  // through shadow roots.
  const boxAround = (el) => {
    let at = el.assignedSlot || up(el);
    while (at && at.nodeType !== 1) at = up(at);
    return at;
  };
  const rectOf = (box) => ({ x: box.left, y: box.top, width: box.right - box.left, height: box.bottom - box.top });
  const revealOf = (el, middle, rect) => {
    const doc = el.ownerDocument;
    const win = doc.defaultView;
    const root = doc.documentElement;
    const target = () => {
      const box = el.getBoundingClientRect();
      if (!rect) return box;
      // The frame's viewport begins inside the frame element's border and padding.
      const style = getComputedStyle(el);
      const left = box.left + el.clientLeft + (parseFloat(style.paddingLeft) || 0) + rect.x;
      const top = box.top + el.clientTop + (parseFloat(style.paddingTop) || 0) + rect.y;
      return { left, top, right: left + rect.width, bottom: top + rect.height };
    };
    // How far the middle of the target is from the middle of the part of a box in view,
    // on one axis. Unless the middle is asked for, a target of which some part is in view
    // is not moved: a scroll moves the page under a pointer that rests on a menu an earlier
    // hover opened, and the page closes the menu.
    const off = (low, high, from, to) =>
      !middle && high > from && low < to ? 0 : (low + high) / 2 - (from + to) / 2;
    let moved = false;
    // Scrolls a box by what brings the target to it, keeps the move only when the target
    // moved with it (an element fixed in place does not), and notes where the box was.
    const bring = (box, view, x, y) => {
      const was = target();
      const dx = x ? off(was.left, was.right, view.left, view.right) : 0;
      const dy = y ? off(was.top, was.bottom, view.top, view.bottom) : 0;
      if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return;
      const scroller = box || win;
      const at = box ? [box.scrollLeft, box.scrollTop] : [win.scrollX, win.scrollY];
      scroller.scrollBy({ left: dx, top: dy, behavior: 'instant' });
      const now = target();
      if (now.left === was.left && now.top === was.top) {
        scroller.scrollTo({ left: at[0], top: at[1], behavior: 'instant' });
        return;
      }
      if (!revealed.some(([known]) => known === box)) revealed.push([box, at[0], at[1]]);
      moved = true;
    };
    const rootStyle = getComputedStyle(root);
    // The page's overflow is the root's, or the body's when the root's is `visible`; the
    // body then scrolls nothing itself.
    const fromBody = rootStyle.overflowX === 'visible' && rootStyle.overflowY === 'visible' && doc.body;
    for (let at = boxAround(el); at && at !== root; at = boxAround(at)) {
      if (at === doc.body && fromBody) continue;
      const style = getComputedStyle(at);
      const x = scrolls(style.overflowX) && at.scrollWidth > at.clientWidth;
      const y = scrolls(style.overflowY) && at.scrollHeight > at.clientHeight;
      if (x || y) {
        const box = at.getBoundingClientRect();
        const left = box.left + at.clientLeft;
        const top = box.top + at.clientTop;
        bring(at, { left, top, right: left + at.clientWidth, bottom: top + at.clientHeight }, x, y);
      }
      // Nothing outside a box fixed to the viewport moves what is in it.
      if (style.position === 'fixed') return { moved, at: rectOf(target()) };
    }
    const page = fromBody ? getComputedStyle(doc.body) : rootStyle;
    const pageScrolls = (overflow) => overflow !== 'hidden' && overflow !== 'clip';
    // The body in a document without a doctype, else the root.
    const scroller = doc.scrollingElement || root;
    const x = pageScrolls(page.overflowX) && scroller.scrollWidth > scroller.clientWidth;
    const y = pageScrolls(page.overflowY) && scroller.scrollHeight > scroller.clientHeight;
    if (x || y) bring(null, { left: 0, top: 0, right: scroller.clientWidth, bottom: scroller.clientHeight }, x, y);
    return { moved, at: rectOf(target()) };
  };

  let watchUntil = 0;
  let aimed = null;   // The element the driver's text is meant for.
  let stopped = null; // The secret field input was kept out of, in words.
  let kept = null;    // A secret field and what it held before input that cannot be cancelled.
  const deepActive = () => {
    let el = document.activeElement;
    while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
    return el;
  };
  const watch = (el, lease) => {
    aimed = el;
    stopped = null;
    kept = null;
    watchUntil = performance.now() + (lease || 0);
  };
  const guardInput = (event) => {
    if (performance.now() >= watchUntil) return;
    const el = elementOf(event.composedPath()[0]);
    if (!el || el.nodeType !== 1 || !secret(el)) return;
    if (!stopped) stopped = { role: roleOf(el) || el.localName, name: nameOf(el) || labelOf(el) };
    if (event.type === 'input') {
      if (kept && kept.el === el && el.value !== kept.value) el.value = kept.value;
    } else {
      if (!kept || kept.el !== el) kept = { el, value: el.value };
      if (event.cancelable) event.preventDefault();
    }
    event.stopImmediatePropagation();
  };
  for (const type of ['keydown', 'keypress', 'keyup', 'beforeinput', 'compositionstart',
    'compositionupdate', 'compositionend', 'input', 'paste', 'drop']) {
    addEventListener(type, guardInput, true);
  }

  // Called when an action of the driver or a person begins: the first change it makes is
  // reported at once (see the end of this script).
  let fresh = () => {};
  let verifiedValue = () => {};

  const coverInfo = (at) => {
    const cover = coverOf(at);
    return { tag: tagOf(at), role: cover.role || '', name: cover.name || '', beside: !!cover.beside };
  };

  const helpers = {
    // Caller-supplied bytes only. Never ask Chromium to resolve a host path.
    upload(filename, encoded) {
      const el = elementOf(this);
      if (!el || !el.isConnected || el.localName !== 'input' || el.type !== 'file' ||
          disabled(el) || !shown(el)) return false;
      const bytes = Uint8Array.from(atob(encoded), ch => ch.charCodeAt(0));
      const mime = { txt: 'text/plain', csv: 'text/csv', png: 'image/png', jpg: 'image/jpeg',
        jpeg: 'image/jpeg', pdf: 'application/pdf', json: 'application/json' };
      const ext = filename.split('.').pop().toLowerCase();
      const type = Object.hasOwn(mime, ext) ? mime[ext] : 'application/octet-stream';
      const transfer = new DataTransfer();
      transfer.items.add(new File([bytes], filename, { type }));
      el.files = transfer.files;
      el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    },

    // What a step needs to know before it acts on the element. With `judged`, also what
    // the approval guard reads; with `option`, the option of a select that it names.
    state(judged, option) {
      let el = elementOf(this);
      if (!el || !el.isConnected) return { gone: true };
      if (el.localName === 'label' && el.control) el = el.control;
      const wanted = typeof option === 'string' && el.localName === 'select' ? optionOf(el, option) : null;
      return {
        tag: el.localName,
        type: attribute(el, 'type'),
        shown: shown(el),
        disabled: disabled(el),
        readonly: readonly(el),
        secret: secret(el),
        takes: takes(el),
        checked: checkState(el),
        select: el.localName === 'select',
        ...wordsOf(el, judged),
        option: wanted ? optionLabel(wanted) : null,
        // A press on it works something around it: an image or a text inside a button.
        other: !!judged && worksAnother(el, el),
      };
    },

    // Whether a click at a point that hits `hit` reaches this element: the element itself,
    // something inside it, or its label. Else what is in the way. `other` says that the
    // click works another element than this one: a button inside a card, a link in a label.
    reaches(hit) {
      const el = elementOf(this);
      const at = elementOf(hit);
      if (!el || !at) return { ok: false, cover: { tag: 'nothing', role: '', name: '', beside: false } };
      if (inside(el, at)) return { ok: true, other: worksAnother(el, at) };
      for (const label of el.labels || []) {
        if (inside(label, at)) return { ok: true, other: worksAnother(el, at) };
      }
      return { ok: false, cover: coverInfo(at) };
    },

    // The element a press on this one works (see `activated`), or this one when nothing
    // around it is worked by a click.
    acts() {
      const el = elementOf(this);
      if (!el) return null;
      try {
        return activated(el) || el;
      } catch (error) { /* a form that answers for its controls' names */ }
      return el;
    },

    // Whether the focus is on this element now, through open shadow roots; without an
    // element, whether it is on the page as a whole.
    focusIs() {
      const now = deepActive();
      const on = this && this.nodeType === 1 ? this : null;
      if (on) return now === on;
      return !now || now === document.body || now === document.documentElement;
    },

    // The element typing would go to: the one with the focus in this document, or in the
    // shadow root this is called on, through the open shadow roots inside it. Null when the
    // focus is on the page as a whole.
    focus() {
      const root = this && this.nodeType ? this : document;
      let el = root.activeElement;
      while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      if (!el || el === document.body || el === document.documentElement) return null;
      return el;
    },

    // What the element with the focus is, for a step that types. With `lease`, the input of
    // the next so many milliseconds is watched as meant for this element.
    // With `judged`, also what the approval guard reads of it.
    facts(lease, judged) {
      const el = elementOf(this);
      if (lease) watch(el, lease);
      return factsOf(el, judged);
    },

    // Watches the input of the next `lease` milliseconds as meant for no element: a key
    // pressed while the focus is on the page as a whole.
    watch(lease) {
      watch(null, lease);
      return true;
    },

    // What happened under the watch: input that was kept out of a secret field, the focus
    // having left the element the text was meant for, the focus being in a secret field now.
    // Renews the watch for `lease` milliseconds, or ends it with 0.
    typed(lease) {
      const now = deepActive();
      const told = {
        stopped,
        moved: aimed !== null && now !== aimed,
        secret: !!now && now.nodeType === 1 && secret(now),
      };
      stopped = null;
      if (lease) {
        watchUntil = performance.now() + lease;
      } else {
        watchUntil = 0;
        aimed = null;
        kept = null;
      }
      return told;
    },

    // What this element is, as the thing that covers another.
    cover() {
      return coverInfo(elementOf(this));
    },

    // The named element `cover` spoke of, for looking up its ref.
    coverNamed() {
      return coverOf(elementOf(this)).named;
    },

    // Resolves when the page has drawn twice, or after 100 ms when it draws nothing (a tab
    // that is not shown).
    drawn() {
      return new Promise((done) => {
        const late = setTimeout(done, 100, false);
        requestAnimationFrame(() => requestAnimationFrame(() => {
          clearTimeout(late);
          done(true);
        }));
      });
    },

    // What an element without a box of its own shows: the first element inside it that has
    // one, through open shadow roots, or null. A wrapper of no size around something placed
    // outside it, as a map's marker is, is clicked there. Looks at 200 elements at most.
    part() {
      const el = elementOf(this);
      if (!el || !el.isConnected) return null;
      let left = 200;
      const search = (root) => {
        for (const inner of root.children) {
          if (left-- <= 0) return null;
          const box = inner.getBoundingClientRect();
          if (box.width * box.height >= 1 && shown(inner)) return inner;
          const found = (inner.shadowRoot && search(inner.shadowRoot)) || search(inner);
          if (found) return found;
        }
        return null;
      };
      return (el.shadowRoot && search(el.shadowRoot)) || search(el);
    },

    // Brings the element into view as a person could bring it: see `revealOf`. With
    // `middle`, to the middle of every box that scrolls; else only where it is not wholly
    // in view. `fresh` begins a new step's list of what was moved. With `rect`, a part of
    // this frame element's frame, in that frame's viewport, is what is brought into view.
    // Answers whether anything moved and where the target is now in this document's
    // viewport; null for an element that is gone.
    reveal(middle, fresh, rect) {
      const el = elementOf(this);
      if (!el || !el.isConnected) return null;
      if (fresh) revealed = [];
      return revealOf(el, middle, rect);
    },

    // Puts back every box `reveal` moved since its last `fresh`, last moved first: a step
    // that failed leaves no scroll behind.
    unreveal() {
      const moved = revealed.length;
      for (const [box, left, top] of revealed.reverse()) {
        if (box) box.scrollTo({ left, top, behavior: 'instant' });
        else scrollTo({ left, top, behavior: 'instant' });
      }
      revealed = [];
      return moved;
    },

    // For a date, a colour or a range, set the value here. For a field that takes text,
    // select its content and watch the input of the next `lease` milliseconds as meant for it.
    focusToFill(lease, kind, value) {
      let el = elementOf(this);
      if (!el || !el.isConnected) return { gone: true };
      if (el.localName === 'label' && el.control) el = el.control;
      if (secret(el)) return { refuse: 'secret' };
      if (disabled(el)) return { refuse: 'disabled' };
      const how = takes(el);
      if (!how) return { refuse: 'not_editable', tag: el.localName, type: attribute(el, 'type') };
      if (readonly(el)) return { refuse: 'readonly' };
      if (!shown(el)) return { refuse: 'hidden' };
      if ((how === 'value' ? el.type : undefined) !== kind) return { refuse: 'not_editable' };
      fresh();
      el.focus({ preventScroll: true });
      // Taking the focus may have made a secret field of it, or passed the focus on.
      if (!el.isConnected) return { gone: true };
      if (secret(el)) return { refuse: 'secret' };
      if (how === 'value') {
        if (el.type !== kind) return { refuse: 'not_editable' };
        if (disabled(el)) return { refuse: 'disabled' };
        if (readonly(el)) return { refuse: 'readonly' };
        if (!shown(el)) return { refuse: 'hidden' };
        const accepted = acceptedValue(el, value);
        if (accepted === null) return { refuse: 'invalid_value' };
        el.value = accepted;
        notifyChange(el);
        if (!el.isConnected) return { gone: true };
        if (el.type !== kind || el.value !== accepted) return { refuse: 'reverted' };
        verifiedValue();
        return { how };
      }
      if (el.getRootNode().activeElement !== el) return { how, focused: false };
      if (how === 'text') {
        el.select();
      } else {
        const selection = el.ownerDocument.defaultView.getSelection();
        selection.selectAllChildren(el);
      }
      watch(el, lease);
      return { how, focused: true, empty: how === 'text' ? el.value === '' : el.textContent === '' };
    },

    // Picks an option of a native select by its label or its value, as a person's choice.
    choose(wanted) {
      let el = elementOf(this);
      if (!el || !el.isConnected) return { gone: true };
      if (el.localName === 'label' && el.control) el = el.control;
      if (el.localName !== 'select') return { refuse: 'not_select', role: roleOf(el) || el.localName };
      if (disabled(el)) return { refuse: 'disabled' };
      const options = Array.from(el.options);
      const label = optionLabel;
      const option = optionOf(el, wanted);
      if (!option) return { refuse: 'no_option', options: options.slice(0, 12).map(label), total: options.length };
      if (disabled(option)) return { refuse: 'option_disabled' };
      if (option.selected && !el.multiple) return { ok: true, changed: false, label: label(option) };
      const { value, label: name } = option;
      const same = (item) => item.value === value && item.label === name;
      fresh();
      el.focus({ preventScroll: true });
      // A focus handler can remove an option or disable an entire group.
      if (!el.isConnected) return { gone: true };
      if (disabled(el)) return { refuse: 'disabled' };
      if (option.closest('select') !== el || !same(option)) return { refuse: 'option_gone' };
      if (disabled(option)) return { refuse: 'option_disabled' };
      option.selected = true;
      notifyChange(el);
      if (!el.isConnected) return { gone: true };
      // A disabled select or option retains its selection but is omitted from the form.
      if (disabled(el)) return { refuse: 'disabled' };
      const selected = Array.from(el.selectedOptions).find(same);
      if (!selected) return { refuse: 'reverted' };
      if (disabled(selected)) return { refuse: 'option_disabled' };
      verifiedValue();
      return { ok: true, changed: true, label: label(selected) };
    },

    // Scrolls the element, or with no element the page: to an end or by pixels.
    scroll(to, by) {
      let box = elementOf(this);
      if (box && (box.localName === 'iframe' || box.localName === 'frame')) {
        let inner = null;
        try { inner = box.contentDocument; } catch (error) { /* another site's frame */ }
        if (!inner) return { refuse: 'frame' };
        box = inner.scrollingElement;
      }
      const scrolls = (el) => {
        if (el.scrollHeight <= el.clientHeight + 1 && el.scrollWidth <= el.clientWidth + 1) return false;
        const style = getComputedStyle(el);
        return /(auto|scroll|overlay)/.test(style.overflowY + style.overflowX);
      };
      if (!box) {
        box = document.scrollingElement || document.documentElement;
      } else if (box !== document.scrollingElement && !scrolls(box)) {
        // The nearest thing that scrolls: inside the element first, then around it.
        let found = null;
        for (const inner of box.querySelectorAll('*')) {
          if (scrolls(inner)) { found = inner; break; }
        }
        for (let at = box.parentElement; !found && at; at = at.parentElement) {
          if (at === document.scrollingElement || scrolls(at)) found = at;
        }
        box = found || document.scrollingElement || document.documentElement;
      }
      const before = [box.scrollLeft, box.scrollTop];
      if (to === 'top') box.scrollTo({ top: 0, behavior: 'instant' });
      else if (to === 'bottom') box.scrollTo({ top: box.scrollHeight, behavior: 'instant' });
      else box.scrollBy({ top: by, behavior: 'instant' });
      return { moved: box.scrollLeft !== before[0] || box.scrollTop !== before[1], top: Math.round(box.scrollTop) };
    },
  };
  Object.defineProperty(globalThis, '__budeulBrowser', { value: helpers });

  // ---- Telling the driver that the page changed -----------------------------------------
  const report = globalThis.__budeulBrowserChanged;
  if (typeof report !== 'function') return;
  // 1: the DOM, a value or the focus changed. 2: something scrolled or the window resized.
  // After a comma: how many milliseconds ago the last of those changes was.
  // Preserve all cache-invalidating events. The extra flags are only a hint about when
  // a final observation can read a result. They never authorize input or validate a ref.
  const CLASSIFIED = 8, CONTENT = 16, LOADING = 32, UNCERTAIN = 64, PLAIN = 128;
  const UI_CHECKING = 512, UI_CHECKED = 1024;
  const STATIC_PAGE = 2048, NATIVE_VALUE = 4096, LARGE_PAGE = 8192;
  const CONTROL_DISABLED = 16384;
  let lastInput = -Infinity;
  let activatedButton;
  const textSources = new WeakMap();
  const pendingUI = new Set();
  const blockingUI = new Set();
  const dirtyUI = new Set();
  const indicatorBranches = new WeakSet();
  const discovery = new Map();
  const clipObservers = new WeakMap(), observedClip = new WeakMap();
  let recheck = null, recheckAgain = false, checkBeforeRead = false, nextPassBeforeRead = false;
  let checkAfterInput = false, preferDirty = true, workScheduled = false, workPort;
  // CSS movement can reveal a tracked label without replacing its text. Geometry
  // below determines local clipping; a viewport intersection alone never clears it.
  const movement = new IntersectionObserver(movedIndicators, {threshold:[0, 1e-8]});
  let bits = 0;
  // A script can queue work, remove itself and leave a convincing shell.
  // A late attachment cannot establish the document's history either.
  let mayBeStatic = document.readyState === 'loading';
  let verifyAfterScan = false;
  let earlyRead = false;
  let timer = 0;
  let last = -1000;
  let changed = 0;
  const send = () => {
    timer = 0;
    const now = bits;
    bits = 0;
    last = performance.now();
    if (now) {
      const age = Math.max(0, Math.round(last - changed));
      const sparse = structuralReport(last);
      const button = last - lastInput < 1000 && activatedButton?.deref();
      const pending = button?.isConnected && disabled(button) ? CONTROL_DISABLED : 0;
      const flags = now | CLASSIFIED | pendingState() | sparse.flags | pending;
      try { report(`${flags},${age}${sparse.remaining ? ',' + sparse.remaining : ''}`); } catch (error) { /* the binding is gone with its document */ }
    }
  };
  // At once when the page was quiet, then at most every 50 ms while it keeps changing: a
  // step in the middle of a batch waits for 100 ms without a report, so a report must not
  // be held back for as long as that.
  const note = (bit) => {
    bits |= bit;
    changed = performance.now();
    // Do not let focus/resize traffic defer the first post-load
    // invalidation beyond the short first-observation window.
    if (earlyRead && (bit & (CONTENT | PLAIN | UNCERTAIN) || pendingState() !== UI_CHECKED)) {
      earlyRead = false;
      if (timer) clearTimeout(timer);
      send();
      return;
    }
    if (timer) return;
    const wait = 50 - (performance.now() - last);
    if (wait <= 0) send();
    else timer = setTimeout(send, wait);
  };
  // An action begins: what was held back goes out now, and the first change the action
  // makes is reported at once, however short a time ago the last report was. The driver
  // reads what an action did right after it; this report must be there by then.
  // Set further down: looks for shadow roots that were attached late.
  let search = () => {};
  fresh = (event) => {
    if (timer) {
      clearTimeout(timer);
      send();
    }
    lastInput = performance.now();
    checkAfterInput = true;
    // The page may disable the initiating control while showing an interim
    // status. A disabled neighbor has no bearing on this action.
    activatedButton = undefined;
    if (event?.isTrusted && (event.type === 'pointerdown' ||
        (event.type === 'keydown' && (event.key === 'Enter' || event.key === ' ')))) {
      const target = elementOf(event.composedPath()[0]);
      const button = target?.closest('button,[role="button"],input[type="submit"],input[type="button"]');
      if (button && !disabled(button)) activatedButton = new WeakRef(button);
    }
    last = -1000;
    search();
  };
  const dom = () => note(1);
  const scroll = () => note(2);
  // What the browser does about input by itself: the focus moves, a style runs out. The
  // page is not quiet while it does, and the outline may read differently after; it is not
  // the page's answer to a step.
  const feedback = () => note(4);
  const options = { subtree: true, childList: true, attributes: true, attributeOldValue: true, characterData: true };
  const observe = (root) => {
    try { observer.observe(root, options); } catch (error) { /* not a node any more */ }
  };
  // Mutations inside an open shadow root do not reach the document's observer, so each
  // root is watched itself. `host` and `adopt` say whether they met a root for the first
  // time.
  const watched = new WeakSet();
  const host = (element) => {
    // This walk already runs after actual input. Rediscover still-connected dormant
    // sparse regions without a second document scan or holding the hidden node alive.
    if (sparseDormant && Number.isFinite(lastInput)) wakeSparse(element);
    const inner = element.shadowRoot;
    if (!inner) return false;
    const met = !watched.has(inner);
    if (met) {
      watched.add(inner);
      observe(inner);
      // It may already contain a status that will not change again until the work ends.
      note(1 | shadowIndicators(inner));
    }
    return adopt(inner) || met;
  };
  const adopt = (root) => {
    let met = false;
    for (const element of root.querySelectorAll('*')) {
      if (host(element)) met = true;
    }
    return met;
  };
  const ignored = '[hidden],[inert],[aria-hidden="true" i],head,script,style,template';
  const indicator = '[aria-busy],[role="progressbar"],progress,[role="status"],[role="alert"],[aria-live]';
  const activeIndicator = '[aria-busy="true" i],[role="progressbar"],progress,[role="status"],[role="alert"],[aria-live="polite" i],[aria-live="assertive" i]';
  const liveRegion = 'output,[role="status"],[role="alert"],[aria-live]:not([aria-live="off"])';
  // A live announcement of a pending navigation is an intermediate result.
  // Apply these phrases only to live status, never to instructions or a button label.
  const navigationNotice = /^(?:redirecting|navigating|will redirect|will navigate)\b|^(?:곧|(?:잠시|\d+(?:\.\d+)?\s*(?:초|분))\s*(?:뒤|후)(?:에)?)\s+(?:.*\s)?(?:이동|전환)(?:합니다|됩니다|할 예정입니다|될 예정입니다)[.!…\s]*$/i;
  const loadingLabel = /^(?:loading|searching|fetching|processing|please wait)(?: (?:the )?(?:results?|data|content|page))?[.!…\s]*$|(?:불러오는|가져오는|로딩|검색|조회|준비|처리)\s*중(?:입니다)?[.!…\s]*$/i;

  // Explicitly hidden spinners exit here, without asking the renderer for layout. Cross
  // a shadow boundary when checking the host's ancestors.
  function exposed(el) {
    if (!el || !el.isConnected) return false;
    for (let part = el; part; part = part.getRootNode().host) {
      if (part.closest(ignored)) return false;
    }
    return !el.checkVisibility || el.checkVisibility({ visibilityProperty: true });
  }

  // Read only a short possible status, with bounded work even for an aria-live region
  // around the entire application. Ordinary containers never require a subtree text read.
  function shortLabel(el) {
    const stack = [el];
    let count = 0, text = '';
    while (stack.length) {
      if (++count > 24) return '';
      const node = stack.pop();
      if (node.nodeType === 3) {
        if (text.length + node.length > 96) return '';
        text += node.data;
      } else {
        for (let c = node.lastChild; c; c = c.previousSibling) {
          if (stack.length >= 24) return '';
          stack.push(c);
        }
      }
    }
    return text.trim();
  }

  function loading(el) {
    if (attribute(el, 'aria-busy') === 'true') return true;
    if (el.matches('[role="progressbar"],progress')) {
      const value = el.getAttribute('aria-valuenow') ?? el.getAttribute('value');
      // A dashboard may keep determinate course completion or capacity on screen forever.
      // A determinate meter asserts pending only through an explicit busy/loading signal.
      return value === null;
    }
    if (el.childElementCount && !el.matches(activeIndicator)) return false;
    // A count extends a loading label; a number by itself (e.g. a static 40% meter)
    // does not assert pending work.
    const status = shortLabel(el).replace(/[\s:·]*[([]?\s*\d+(?:\.\d+)?\s*(?:%|(?:\/|of)\s*\d+)\s*[)\]]?[.!…\s]*$/i, '').trim();
    return loadingLabel.test(status) || (el.matches(liveRegion) && navigationNotice.test(status));
  }

  function trackIndicator(el) {
    if (!el) return 0;
    if (!loading(el) || !exposed(el)) {
      if (pendingUI.has(el)) forgetIndicator(el);
      return 0;
    }
    // Mark branches so that changing the geometry of an unrelated animation never
    // schedules a pass over all the loading labels. Include assigned slots and hosts.
    let ancestor = el;
    for (let i = 0; ancestor && i < 64; i++, ancestor = boxAround(ancestor)) indicatorBranches.add(ancestor);
    if (!el.matches(activeIndicator)) movement.observe(el);
    pendingUI.add(el);
    dirtyUI.add(el);
    scheduleChecks();
    return 0;
  }

  function forgetIndicator(el) {
    movement.unobserve(el);
    watchClip(el, null);
    pendingUI.delete(el);
    blockingUI.delete(el);
    dirtyUI.delete(el);
  }

  const clipContainer = /^(block|inline-block|flow-root|(?:inline-)?flex|(?:inline-)?grid)$/;
  const clipsAxis = (value, margin) => value === 'hidden' ||
    (value === 'clip' && (!margin || /(?:^| )0px$/.test(margin)));
  const transformedAxes = style => style.transform !== 'none' || style.rotate !== 'none' ||
    style.perspective !== 'none';

  function pendingState() {
    const work = dirtyUI.size || checkBeforeRead || discovery.size;
    return (blockingUI.size ? LOADING : 0) | (work ? UI_CHECKING : UI_CHECKED);
  }

  function scheduleChecks() {
    if (workScheduled) return;
    workScheduled = true;
    if (!workPort) {
      // Independent tasks yield to rendering without the nested-timer 4 ms clamp.
      const channel = new MessageChannel();
      channel.port1.onmessage = checkIndicators;
      workPort = channel.port2;
    }
    workPort.postMessage(null);
  }

  // Use a local intersection root so a slide entering its clipping container also
  // wakes an offscreen panel. Cache geometry until it can have changed; moving a
  // clipped track need not invalidate every invisible sibling on every frame.
  function watchClip(el, root) {
    const before = observedClip.get(el);
    if (before === root || (!root && !before)) return;
    if (before) clipObservers.get(before).unobserve(el);
    if (!root) { observedClip.delete(el); return; }
    let observer = clipObservers.get(root);
    if (!observer) {
      observer = new IntersectionObserver(movedIndicators, {root, threshold:[0, 1e-8]});
      clipObservers.set(root, observer);
    }
    observedClip.set(el, root);
    observer.observe(el);
  }

  function movedIndicators(entries) {
    if (entries.length > 16) { refreshIndicators(true); return; }
    for (const {target} of entries) if (pendingUI.has(target)) dirtyUI.add(target);
    if (dirtyUI.size) { scheduleChecks(); note(CLASSIFIED); }
  }

  function refreshIndicators(beforeRead = false) {
    if (!pendingUI.size) return;
    const previous = pendingState();
    checkBeforeRead ||= beforeRead;
    if (recheck) {
      recheckAgain = true;
      nextPassBeforeRead ||= beforeRead;
    }
    else recheck = pendingUI.values();
    scheduleChecks();
    if (previous !== pendingState()) note(CLASSIFIED);
  }

  // Keep live roots, not mutation records or replaced subtrees. Overlapping
  // branches share one cursor. Under a flood use one bounded document walk.
  function deferIndicators(root) {
    if (!root || !root.isConnected) return;
    if (discovery.size >= 8) root = document;
    for (const [old, job] of discovery) {
      if (old === root || old === document || old.contains(root)) {
        job.again = true;
        return;
      }
      if (root === document || root.contains(old) || !old.isConnected) discovery.delete(old);
    }
    discovery.set(root, {cursor: indicatorNodes(root), again: false});
    scheduleChecks();
  }

  function* indicatorNodes(root) {
    if (root.nodeType === 1) yield root;
    const walker = node => document.createTreeWalker(node, NodeFilter.SHOW_ELEMENT,
      el => el.matches(ignored) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT);
    const roots = [walker(root)];
    if (root.shadowRoot) roots.push(walker(root.shadowRoot));
    while (roots.length && root.isConnected) {
      const current = roots[roots.length - 1];
      // A virtual list may remove the cursor's current row between slices.
      if (!current.root.contains(current.currentNode)) {
        deferIndicators(root);
        roots.pop();
        yield null;
        continue;
      }
      const el = current.nextNode();
      if (!el) { roots.pop(); yield null; continue; }
      yield el;
      if (el.shadowRoot) roots.push(walker(el.shadowRoot));
    }
  }

  function checkIndicators() {
    workScheduled = false;
    const previous = pendingState();
    // Resume the same cursor next turn. A late visible label gets its turn even
    // when dozens of earlier, clipped siblings shared exactly the same ancestry.
    const until = performance.now() + 3;
    for (let i = 0; i < 128 && discovery.size && performance.now() < until; i++) {
      const [root, job] = discovery.entries().next().value;
      const step = job.cursor.next();
      if (step.done) {
        discovery.delete(root);
        if (job.again && root.isConnected) deferIndicators(root);
      } else if (step.value) trackIndicator(step.value);
    }
    for (let i = 0; i < 8 && (dirtyUI.size || recheck); i++) {
      if (i && performance.now() >= until) break;
      let el;
      if (dirtyUI.size && (!recheck || preferDirty)) {
        el = dirtyUI.values().next().value;
        dirtyUI.delete(el);
        preferDirty = false;
      } else {
        preferDirty = true;
        const step = recheck.next();
        if (step.done) {
          checkBeforeRead = nextPassBeforeRead;
          nextPassBeforeRead = false;
          recheck = recheckAgain ? pendingUI.values() : null;
          recheckAgain = false;
          continue;
        }
        el = step.value;
      }
      if (!el.isConnected || !loading(el) || !exposed(el)) forgetIndicator(el);
      else {
        let clip = null;
        if (holdsRead(el, root => { clip = root; })) blockingUI.add(el);
        else blockingUI.delete(el);
        watchClip(el, clip);
      }
    }
    if (previous !== pendingState()) note(CLASSIFIED);
    if (verifyAfterScan && !(pendingState() & UI_CHECKING)) verifyStaticPage();
    if (dirtyUI.size || recheck || discovery.size) scheduleChecks();
  }

  function holdsRead(el, foundClip) {
    // An unmarked "Loading…" in a prebuilt, fully clipped slide is not pending
    // content. Retain the element so moving that same slide can make it pending.
    // Explicit status, progress and aria-busy retain their original semantics.
    let budget = 64;
    if (el.matches(activeIndicator)) return true;
    let node = el, box, clipped = false, singleAxis = false;
    while (node) {
      if (--budget < 0) return true;
      const style = getComputedStyle(node);
      // Beyond a rotated coordinate system a single viewport axis cannot prove
      // local-axis clipping. Two fully clipped axes use the enclosing border box.
      if (singleAxis && transformedAxes(style)) return true;
      if (node !== el && node !== document.documentElement && node !== document.body &&
          !clipped && clipContainer.test(style.display)) {
        const x = clipsAxis(style.overflowX, style.overflowClipMargin);
        const y = clipsAxis(style.overflowY, style.overflowClipMargin);
        if (x || y) {
          if (!box && foundClip) foundClip(node);
          if (!box) {
            // Text can visibly overflow its own element. Measure the actual text range;
            // a missing or empty text box proves nothing about a loading announcement.
            const range = document.createRange();
            range.selectNodeContents(el);
            const text = range.getBoundingClientRect(), block = el.getBoundingClientRect();
            if (!text.width || !text.height) return true;
            box = { left: Math.min(text.left, block.left), right: Math.max(text.right, block.right),
                    top: Math.min(text.top, block.top), bottom: Math.max(text.bottom, block.bottom) };
          }
          const bounds = node.getBoundingClientRect();
          clipped = (x && (box.right <= bounds.left || box.left >= bounds.right)) ||
                    (y && (box.bottom <= bounds.top || box.top >= bounds.bottom));
          if (clipped && foundClip) foundClip(node);
          if (clipped && x && y) break;
          if (clipped) {
            if (transformedAxes(style)) return true;
            singleAxis = true;
          }
        }
      }
      // Out-of-flow boxes can escape intervening overflow ancestors. A
      // transformed box establishes a containing block even when it is static.
      if (!clipped && (style.position === 'absolute' || style.position === 'fixed')) {
        const parent = node.offsetParent;
        if (!parent) return true;
        const container = getComputedStyle(parent);
        const transformed = container.transform !== 'none' && clipContainer.test(container.display);
        if (!transformed && (style.position === 'fixed' || container.position === 'static')) return true;
        node = parent;
      } else {
        node = boxAround(node);
      }
    }
    return !clipped;
  }

  function shadowIndicators(root) {
    // Run once on discovery, with the same bound as inserted branches. Plain short
    // loading text in a newly attached root may have no ARIA role.
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT,
      el => el.matches(ignored) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT);
    let flags = 0, count = 0;
    for (let el = walker.nextNode(); el; el = walker.nextNode()) {
      if (++count > 64) {
        deferIndicators(root);
        return flags | UNCERTAIN;
      }
      flags |= trackIndicator(el);
    }
    return flags;
  }

  function indicatorsWithin(root) {
    // Once at document setup. Dynamic updates inspect only their own mutation targets.
    const matches = root.querySelectorAll(indicator);
    let flags = 0;
    for (let i = 0; i < Math.min(matches.length, 64); i++) {
      flags |= trackIndicator(matches[i]);
    }
    if (matches.length > 64) deferIndicators(root);
    return flags | (matches.length > 64 ? UNCERTAIN : 0);
  }


  // A changing clock, rotating banner or generic text label does not establish that the
  // requested work completed. A plain replacement needs a full 300 ms of stability.
  const incidental = 'header,aside,nav,[role="banner"],[role="complementary"],[role="navigation"],[role="timer"]';
  const resultScope = 'output,[role="status"],[role="alert"],[aria-live]:not([aria-live="off"]),h1,h2,h3,h4,h5,h6,[role="heading"],li,[role="listitem"],[role="option"],tr,[role="row"],td,[role="cell"]';
  const resultStructure = resultScope + ',ul,ol,table,form,input,select,textarea,[role="list"],[role="grid"],[role="listbox"]';
  const resultRegion = el => el.closest(resultScope) && !el.closest(incidental);

  function textSignal(el, now) {
    if (el.closest(incidental)) return 0;
    if (resultRegion(el)) return CONTENT;
    // If this same source was already changing repeatedly before the input, its next
    // tick is no new evidence. Weak keys retain no detached nodes, and one observer
    // delivery counts only once even if both a removal and addition describe the text.
    let source = textSources.get(el);
    if (!source) {
      source = { previous: -Infinity, last: -Infinity, input: null, background: false };
      textSources.set(el, source);
    }
    if (source.input !== lastInput) {
      source.background = source.previous > lastInput - 2000 && source.last <= lastInput;
      source.input = lastInput;
    }
    if (!Number.isFinite(lastInput) && source.previous > now - 2000) source.background = true;
    if (source.last !== now) { source.previous = source.last; source.last = now; }
    return source.background ? 0 : PLAIN;
  }

  const displayProperties = ['display','visibility','content-visibility','overflow-x','overflow-y','overflow-clip-margin','position','contain'];
  const displayProperty = /(?:^|;)\s*(?:display|visibility|content-visibility|overflow(?:-[xy]|-clip-margin)?|position|contain)\s*:/i;
  let previousStyle;
  function displayStyleChanged(el, old) {
    const css = el.style;
    if (!css || (!displayProperty.test(old) && !displayProperty.test(css.cssText))) return false;
    if (old.length > 4096) return true;
    previousStyle ??= document.createElement('span').style;
    previousStyle.cssText = old;
    return displayProperties.some(prop => css.getPropertyValue(prop) !== previousStyle.getPropertyValue(prop) ||
      css.getPropertyPriority(prop) !== previousStyle.getPropertyPriority(prop));
  }

  function readingChanges(records) {
    let flags = 0, inspected = 0;
    // The parser can report a subtree, then every child of that subtree
    // in the same delivery. Charge each inserted element once.
    if (records.length > 64) {
      deferIndicators(document);
      if (pendingUI.size) refreshIndicators();
      return UNCERTAIN;
    }
    const visited = records.length > 1 ? new Set() : null;
    const now = performance.now();
    // New trees may already contain a nested progress/status node by the time they
    // are attached or shown. Only visit the changed branch, sharing one per-batch cap.
    function trackBranch(root, addedContent = false) {
      const stack = [root];
      while (stack.length) {
        const el = stack.pop();
        if (visited?.has(el)) continue;
        if (++inspected > 64) { flags |= UNCERTAIN; return; }
        if (addedContent) visited?.add(el);
        if (el.matches(ignored)) continue;
        flags |= trackIndicator(el);
        if (addedContent && el.matches(resultStructure) && !el.closest(incidental) && exposed(el)) flags |= CONTENT;
        for (const parent of [el, el.shadowRoot]) {
          for (let child = parent?.lastElementChild; child; child = child.previousElementSibling) {
            if (stack.length + inspected >= 64) { flags |= UNCERTAIN; return; }
            stack.push(child);
          }
        }
      }
    }
    for (const rec of records) {
      const el = elementOf(rec.target) || rec.target.host;
      if (!el) continue;
      const attr = rec.attributeName;
      if (attr === 'hidden' || attr === 'aria-hidden' || attr === 'inert') {
        // The act of hiding visible content is also a visible structural change.
        if (indicatorBranches.has(el)) refreshIndicators();
        if (exposed(el.parentElement || el.getRootNode().host)) {
          if (!el.closest(incidental)) flags |= CONTENT;
          if (exposed(el)) trackBranch(el);
        }
        continue;
      }
      if (attr === 'class' || attr === 'style') {
        // A CSS change can reveal a pending subtree. Motion/colour alone is not an
        // answer. Inline transform-only ticks do not require a visibility/layout query.
        if (attr === 'style' && !displayStyleChanged(el, rec.oldValue || '')) {
          if (indicatorBranches.has(el)) {
            // Only the first move following an input requires a fresh validation pass.
            // Perpetual decorative ticks can refresh cached geometry in the background.
            refreshIndicators(checkAfterInput);
            checkAfterInput = false;
          }
          continue;
        }
        if (indicatorBranches.has(el)) refreshIndicators();
        if (exposed(el)) trackBranch(el);
        continue;
      }
      if (attr && attr !== 'aria-busy' && attr !== 'aria-live' && attr !== 'aria-valuenow' && attr !== 'value'
          && attr !== 'role' && attr !== 'aria-label' && attr !== 'alt') {
        continue;
      }
      if (rec.removedNodes.length && indicatorBranches.has(el) &&
          (rec.removedNodes.length > 1 || rec.removedNodes[0].nodeType === 1)) refreshIndicators();
      if (!exposed(el)) continue;
      flags |= trackIndicator(el);
      const group = el.closest(activeIndicator);
      if (group && group !== el) flags |= trackIndicator(group);
      if (attr) {
        if ((attr === 'aria-label' || attr === 'alt') && resultRegion(el)) flags |= CONTENT;
      } else if (rec.type === 'characterData') {
        if (rec.target.data.trim()) flags |= textSignal(el, now);
      } else {
        for (const added of [true, false]) {
          const nodes = added ? rec.addedNodes : rec.removedNodes;
          for (const node of nodes) {
            if (added && visited?.has(node)) continue;
            if (++inspected > 64) { flags |= UNCERTAIN; break; }
            if (node.nodeType === 3 && node.data.trim()) {
              if (added || resultRegion(el)) flags |= textSignal(el, now);
            } else if (node.nodeType === 1 && !node.matches(ignored)) {
              // For removed children their previously exposed parent is the evidence.
              if (!node.isConnected || exposed(node)) {
                if (resultRegion(el) || (node.matches(resultStructure) && !el.closest(incidental))) flags |= CONTENT;
                if (node.isConnected) {
                  trackBranch(node, true);
                  if (shortLabel(node)) flags |= textSignal(el, now);
                }
              }
            }
          }
        }
      }
    }
    if (flags & UNCERTAIN) {
      const target = records[0]?.target;
      deferIndicators(records.length === 1 ? (elementOf(target) || target) : document);
      if (pendingUI.size) refreshIndicators();
    }
    return flags;
  }

  // Language-independent evidence: a previously empty semantic region acquired just
  // one short inert message, or a user action replaced its actual results with one.
  // Do not infer this state from a snapshot of an already populated region.
  const sparseAnchor = 'main,[role="main"],output,[role="status"],section[aria-label],section[aria-labelledby],[role="region"][aria-label],[role="region"][aria-labelledby]';
  const oldResults = 'ul,ol,table,[role="list"],[role="listbox"],[role="table"],[role="grid"]';
  const emptyRegions = new WeakSet();
  const byRegion = new WeakMap(), bySparseElement = new WeakMap(), sparseBranches = new WeakSet();
  const watchedSparse = new Set(), visibleSparse = new Set(), dirtySparse = new Set();
  const structuralWindow = 2000, NEW_REGION_MESSAGE = 256;
  let sparseDormant = false, sparseDeadline = 0, newSparse = false;
  let geometryTimer = 0, expiryTimer = 0, scanSparse = null, rescanSparse = false;
  const sparseMovement = new IntersectionObserver(entries => {
    for (const entry of entries) {
      const item = bySparseElement.get(entry.target);
      if (item && watchedSparse.has(item)) dirtySparse.add(item);
    }
    queueSparse();
  }, { threshold: [0, 1e-8] });

  function isAnchor(el) {
    if (!el?.matches || !el.matches(sparseAnchor) || el.closest(incidental)) return false;
    if (el.matches('main,[role="main"],output,[role="status"]')) return true;
    if (el.getAttribute('aria-label')?.trim()) return true;
    return (el.getAttribute('aria-labelledby') || '').slice(0, 256).trim().split(/\s+/).slice(0, 4)
      .some(id => id && el.getRootNode().getElementById?.(id));
  }

  // null = empty, false = multiple/complex/over budget, otherwise its only content node.
  function soleContent(parent) {
    let found = null;
    if (parent.childNodes.length > 12) return false;
    for (const node of parent.childNodes) {
      if (node.nodeType === 8) continue;
      if (node.nodeType === 3 && node.length <= 256 && !node.data.trim()) continue;
      if (found !== null) return false;
      found = node;
    }
    return found;
  }

  function plainMessage(region) {
    const node = soleContent(region);
    if (!node) return null;
    const element = node.nodeType === 3 ? region : node;
    if (element !== region && !element.matches?.('p,span,div')) return null;
    if (element.matches('[tabindex],[contenteditable]:not([contenteditable="false"]),[onclick]')) return null;
    if (element !== region && element.hasAttribute('role')) return null;
    const leaf = node.nodeType === 3 ? node : soleContent(element);
    if (!leaf || leaf.nodeType !== 3 || leaf.length > 96 || !leaf.data.trim()) return null;
    return { node, element, text: leaf.data };
  }

  // Trailing punctuation often animates on an unchanged message. Structural decisions
  // compare its substantive text, without classifying any word in any language.
  const substance = text => text.trim().replace(/[\p{P}\s]+$/gu, '');

  function sameSparse(item) {
    const current = item.region.isConnected && plainMessage(item.region);
    // Reassigning textContent recreates a Text node even for punctuation-only ticks.
    // The watched element (the region for direct text, the paragraph otherwise) remains.
    return current && current.element === item.element && substance(current.text) === item.text;
  }

  function unwatchSparse(item, dormant = false) {
    sparseMovement.unobserve(item.element);
    watchedSparse.delete(item);
    dirtySparse.delete(item);
    if (visibleSparse.delete(item) && item.until === sparseDeadline) {
      sparseDeadline = 0;
      for (const visible of visibleSparse) sparseDeadline = Math.max(sparseDeadline, visible.until);
    }
    if (dormant) sparseDormant = true; // provenance survives only in the weak maps
    else { byRegion.delete(item.region); bySparseElement.delete(item.element); }
  }

  function expireSparse() {
    expiryTimer = 0;
    const now = performance.now();
    const before = sparseDeadline;
    let count = 0;
    for (const item of watchedSparse) {
      if (item.until > now || count++ === 32) break;
      unwatchSparse(item, !item.seen && sameSparse(item));
    }
    const first = watchedSparse.values().next().value;
    if (first) expiryTimer = setTimeout(expireSparse, Math.max(0, first.until - now));
    if (before !== sparseDeadline) note(CLASSIFIED);
  }

  function watchSparse(item) {
    item.input = lastInput;
    item.until = performance.now() + structuralWindow;
    watchedSparse.add(item); // deadline order; first visibility moves it to the end
    dirtySparse.add(item);
    for (let p = item.region, n = 0; p && n < 64; p = boxAround(p), n++) sparseBranches.add(p);
    sparseMovement.observe(item.element);
    if (!expiryTimer) expiryTimer = setTimeout(expireSparse, structuralWindow);
    queueSparse();
  }

  function wakeSparse(el) {
    const item = byRegion.get(el);
    if (item && item.input !== lastInput && !watchedSparse.has(item)) {
      if (sameSparse(item)) watchSparse(item);
      else unwatchSparse(item);
    }
  }

  function checkSparse(item) {
    if (!sameSparse(item)) { unwatchSparse(item); return; }
    const visible = exposed(item.element) && holdsRead(item.element);
    if (!visible) {
      if (visibleSparse.delete(item) && item.until === sparseDeadline) {
        sparseDeadline = 0;
        for (const other of visibleSparse) sparseDeadline = Math.max(sparseDeadline, other.until);
      }
      return;
    }
    if (!item.seen) {
      item.seen = true; newSparse = true;
      item.until = performance.now() + structuralWindow;
      watchedSparse.delete(item);
      watchedSparse.add(item);
    }
    visibleSparse.add(item);
    sparseDeadline = Math.max(sparseDeadline, item.until);
  }

  function queueSparse() {
    if (geometryTimer || (!dirtySparse.size && !scanSparse)) return;
    geometryTimer = setTimeout(() => {
      geometryTimer = 0;
      const before = sparseDeadline, hadStart = newSparse;
      // A targeted intersection/replacement and a bounded sweep both make progress
      // even while an ancestor keeps moving.
      let count = 0;
      for (const item of dirtySparse) {
        dirtySparse.delete(item); checkSparse(item);
        if (++count === 12) break;
      }
      for (let i = 0; scanSparse && i < 12; i++) {
        const next = scanSparse.next();
        if (next.done) {
          scanSparse = rescanSparse && watchedSparse.size ? watchedSparse.values() : null;
          rescanSparse = false;
        } else if (watchedSparse.has(next.value)) checkSparse(next.value);
      }
      // Checking an unchanged, still-clipped item produces no new readiness event.
      if (before !== sparseDeadline || hadStart !== newSparse) note(CLASSIFIED);
      queueSparse();
    }, 0);
  }

  function structuralChanges(records) {
    const touched = new Set();
    let geom = false;
    for (const rec of records) {
      const region = rec.target;
      if (rec.type === 'attributes') {
        if (sparseBranches.has(region) && ['style','class','hidden','inert','aria-hidden'].includes(rec.attributeName)) geom = true;
        continue;
      }
      const existing = byRegion.get(region) || bySparseElement.get(elementOf(region));
      if (existing) {
        if (!sameSparse(existing)) unwatchSparse(existing);
        else if (watchedSparse.has(existing)) dirtySparse.add(existing);
      }
      if (rec.type !== 'childList') continue;
      if (isAnchor(region)) {
        touched.add(region);
        if (!byRegion.has(region) && rec.addedNodes.length === 1 && rec.removedNodes.length <= 8) {
          const previousList = performance.now() - lastInput <= structuralWindow &&
            Array.from(rec.removedNodes).some(n => n.matches?.(oldResults));
          if (emptyRegions.has(region) || previousList) {
            const next = plainMessage(region);
            if (next && next.node === rec.addedNodes[0] && substance(next.text)) {
              const item = { element: next.element, region, text: substance(next.text), seen: false };
              byRegion.set(region,item); bySparseElement.set(item.element,item); watchSparse(item);
            }
          }
        }
      }
      for (const added of rec.addedNodes) if (isAnchor(added)) touched.add(added);
    }
    for (const region of touched) {
      if (soleContent(region) === null) emptyRegions.add(region);
      else emptyRegions.delete(region);
    }
    if (geom && watchedSparse.size) {
      if (scanSparse) rescanSparse = true;
      else scanSparse = watchedSparse.values();
    }
    queueSparse();
  }

  function structuralReport(now) {
    const flags = newSparse ? NEW_REGION_MESSAGE : 0;
    newSparse = false;
    return { flags, remaining: Math.max(0, Math.ceil(sparseDeadline - now)) };
  }

  const observer = new MutationObserver((records) => {
    // A mutation after the first-read hint invalidates the shortcut even
    // when it changes only an attribute, not visible content.
    const revoke = earlyRead ? UNCERTAIN : 0;
    if (mayBeStatic && (earlyRead || verifyAfterScan || records.some(r => r.removedNodes.length ||
        (r.attributeName && /^on/i.test(r.attributeName))))) mayBeStatic = false;
    verifyAfterScan = false;
    structuralChanges(records);
    for (const record of records) {
      for (const node of record.addedNodes) {
        if (node.nodeType !== 1) continue;
        host(node);
        if (node.firstElementChild) adopt(node);
      }
    }
    note(1 | revoke | readingChanges(records));
  });
  observe(document);
  if (document.documentElement) adopt(document);
  // A root attached to an element that is already in the document makes no mutation
  // record, and this world does not see the page call `attachShadow`: a component defined
  // after its tag was parsed, a widget drawn into a div that waited for it. So the document
  // is looked through again every 75 ms for two seconds after an action began and after it
  // was parsed. The driver calls a page settled after 300 ms without a change, so a root
  // that is attached up to about 220 ms after the last change is watched before that.
  const LOOK = 75;
  let look = 0;
  let until = 0;
  const again = () => {
    const began = performance.now();
    if (adopt(document)) dom();
    const now = performance.now();
    // A document so large that a look holds the page up gets one look, not twenty-six.
    look = now - began <= 10 && now < until ? setTimeout(again, LOOK) : 0;
  };
  search = () => {
    clearTimeout(look);
    until = performance.now() + 2000;
    look = setTimeout(again, LOOK);
  };
  const quiet = { capture: true, passive: true };
  // A populated heading and button alone do not predict hydration.
  // Only a small document inspected in full can signal the short path.
  function initialPage(event) {
    if (!event.isTrusted || window !== window.top) return;
    // A bounded size hint only. Do not enumerate a huge tree or signal
    // that this page is ready: the driver still waits and revalidates.
    const elements = document.getElementsByTagName('*');
    if (elements.item(2047)) {
      // Editable properties often change with no mutation event. A second
      // capture after revalidation would cost more than the time overlapped.
      if (!elements.item(16384) && !document.querySelector('input,textarea,select,[contenteditable]') &&
          !document.getAnimations().length) note(LARGE_PAGE);
      return;
    }
    if (!mayBeStatic || document.scripts.length) return;
    // A parser batch can exhaust the synchronous scan budget even on a
    // small form. Once at most, let the already scheduled checks finish.
    if (pendingState() & UI_CHECKING) {
      verifyAfterScan = true;
      return;
    }
    verifyStaticPage();
  }

  function verifyStaticPage() {
    verifyAfterScan = false;
    if (!mayBeStatic || document.scripts.length ||
        pendingState() !== UI_CHECKED || pendingUI.size || sparseDeadline > performance.now()) return;
    const walker = document.createTreeWalker(document, NodeFilter.SHOW_ELEMENT);
    let main, title = false, content = false, count = 0;
    for (let el = walker.nextNode(); el; el = walker.nextNode()) {
      if (++count > 160 || el.localName.includes('-') || el.shadowRoot || el.attributes.length > 32) return;
      if (el.matches('script,iframe,frame,object,embed,[is],meta[http-equiv="refresh" i],progress,[role="progressbar"],[aria-busy="true" i]')) return;
      for (const attr of el.attributes) {
        if (/^on/i.test(attr.name)) return;
        // A link or form can run code without any script element.
        if (/^(href|action|formaction)$/i.test(attr.localName) &&
            (attr.value.length > 2048 || /^javascript:/i.test(attr.value.replace(/[\t\n\r]/g, '').trimStart()))) return;
      }
      if (el.matches('main,[role="main"]')) {
        if (main) return;
        main = el;
      }
      if (!main || !main.contains(el)) continue;
      if (el.matches('div,section,article,[role="region"],[role="status"],output,ul,ol,tbody') &&
          !el.firstElementChild && !shortLabel(el)) return;
      if (!title && el.matches('h1,[role="heading"]') && shortLabel(el) && exposed(el)) title = true;
      if (!content && ((el.matches('p') && shortLabel(el)) ||
          (el.matches('a[href],button,input:not([type="hidden"]),select,textarea,[role="button"]') &&
           !el.matches(':disabled,[aria-disabled="true" i]'))) && exposed(el)) content = true;
    }
    if (!title || !content || document.getAnimations().length) return;
    if (timer) clearTimeout(timer);
    // Preserve an uncertain report and its original fallback deadline.
    if (bits & UNCERTAIN) send();
    bits |= STATIC_PAGE;
    send();
    earlyRead = true;
  }

  // Only a trusted toggle or a successful postcondition in choose /
  // focusToFill. Dispatching a synthetic change is not proof by itself.
  verifiedValue = () => {
    if (!earlyRead || document.getAnimations().length) return;
    if (timer) clearTimeout(timer);
    bits |= 1 | NATIVE_VALUE;
    changed = performance.now();
    send();
  };
  function changedControl(event) {
    dom();
    const el = event.target;
    if (event.isTrusted && el instanceof HTMLInputElement &&
        (el.type === 'checkbox' || el.type === 'radio')) verifiedValue();
  }
  const documentReady = () => { adopt(document); note(1 | indicatorsWithin(document)); search(); };
  if (document.readyState === 'loading') addEventListener('DOMContentLoaded', documentReady, quiet);
  else documentReady();
  if (mayBeStatic) addEventListener('load', initialPage, {once:true});
  addEventListener('change', changedControl, quiet);
  for (const type of ['input', 'toggle']) addEventListener(type, dom, quiet);
  for (const type of ['focusin', 'focusout', 'transitionend', 'animationend']) {
    addEventListener(type, feedback, quiet);
  }
  addEventListener('scroll', scroll, quiet);
  addEventListener('resize', scroll, quiet);
  for (const type of ['pointerdown', 'keydown', 'beforeinput', 'wheel']) {
    addEventListener(type, fresh, quiet);
  }
})();
