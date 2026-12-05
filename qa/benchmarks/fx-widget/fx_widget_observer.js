// QA-only, isolated-world observer for a public exchange-rate converter.
// All exported page-derived strings are fixed categories or a validated currency value.
(() => {
  const local = location.hostname === '127.0.0.1' && location.pathname === '/lag-result.html';
  if (window !== window.top || !(local || location.hostname === 'search.naver.com')) return;
  const at = () => performance.now(),
    roundTenths = (x) => Math.round(x * 10) / 10,
    sampleTime = () => roundTenths(at());
  const code = (s) =>
    String(s || '')
      .replace(/\s+/g, ' ')
      .trim();
  const rate = (s) => {
    const t = code(s).replace(/,/g, '');
    return /^\d{3,4}(\.\d{1,4})?$/.test(t) && +t >= 800 && +t <= 2500 ? t : null;
  };
  const dims = (r) => ({
    x: roundTenths(r.x),
    y: roundTenths(r.y),
    w: roundTenths(r.width),
    h: roundTenths(r.height),
  });
  const observation = {
    timeOrigin: performance.timeOrigin,
    installed: sampleTime(),
    frames: 0,
    lastAbsent: 0,
    maxGap: 0,
    work: 0,
    dom: null,
    first: null,
    second: null,
    sources: {},
    buckets: {},
    signals: [],
    visibility: document.visibilityState,
  };
  globalThis.__fxQA = observation;
  let candidates = [],
    scanAt = -200,
    sampleAt = -200,
    prevFrame = 0,
    active = null,
    sigTick = -1;
  // Intersect the visible viewport with overflow ancestors, then check point hits.
  function visibleGeometry(el, box) {
    const r = box || el.getBoundingClientRect();
    let l = Math.max(0, r.left),
      top = Math.max(0, r.top),
      rt = Math.min(innerWidth, r.right),
      b = Math.min(innerHeight, r.bottom);
    if (el.checkVisibility && !el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true }))
      return { rect: dims(r), shown: false };
    for (
      let p = el.parentElement;
      p && p !== document.body && p !== document.documentElement;
      p = p.parentElement
    ) {
      const st = getComputedStyle(p);
      if (/hidden|clip|auto|scroll/.test(st.overflowX + st.overflowY)) {
        const q = p.getBoundingClientRect();
        if (/hidden|clip|auto|scroll/.test(st.overflowX)) {
          l = Math.max(l, q.left);
          rt = Math.min(rt, q.right);
        }
        if (/hidden|clip|auto|scroll/.test(st.overflowY)) {
          top = Math.max(top, q.top);
          b = Math.min(b, q.bottom);
        }
      }
    }
    const area = {
      x: roundTenths(l),
      y: roundTenths(top),
      w: roundTenths(Math.max(0, rt - l)),
      h: roundTenths(Math.max(0, b - top)),
    };
    const hit =
      area.w >= 5 &&
      area.h >= 6 &&
      [0.25, 0.5, 0.75].some((k) => {
        const e = document.elementFromPoint(l + (rt - l) * k, (top + b) / 2);
        return e && (el === e || el.contains(e));
      });
    return { rect: dims(r), clip: area, shown: !!hit };
  }
  function visibleTextRange(el, re) {
    const w = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    let n,
      found = 0;
    while ((n = w.nextNode()) && ++found < 350) {
      if (!n.parentElement || /^(SCRIPT|STYLE|OPTION|NOSCRIPT)$/.test(n.parentElement.tagName))
        continue;
      const m = n.data.match(re);
      if (!m) continue;
      const range = new Range();
      range.setStart(n, m.index);
      range.setEnd(n, m.index + m[0].length);
      const g = visibleGeometry(n.parentElement, range.getBoundingClientRect());
      if (g.shown) return g;
    }
    return null;
  }
  // Rescan periodically: an offscreen table row can arrive before the live converter.
  function refreshCandidates() {
    const list = [];
    for (const el of document.querySelectorAll('input')) {
      const value = rate(el.value);
      if (!value) continue;
      let group = el.parentElement;
      for (
        let depth = 0;
        group && depth < 9 && !/^(BODY|HTML|MAIN)$/.test(group.tagName);
        depth++, group = group.parentElement
      ) {
        const usd = [...group.querySelectorAll('input')].find(
          (i) => i !== el && /^1(?:\.0+)?$/.test(i.value.trim()),
        );
        if (!usd) continue;
        const txt = group.textContent;
        if (txt.length > 80000) break;
        if (!/USD|미국|달러/.test(txt) || !/KRW|대한민국|원/.test(txt)) continue;
        list.push({ kind: 'converter', el, usd, group });
        break;
      }
    }
    for (const el of document.querySelectorAll('a')) {
      const txt = code(el.textContent);
      if (txt.length > 180 || !/(?:미국\s*USD|USD\s*미국)/i.test(txt)) continue;
      const m = txt.match(/(?:USD\s*|미국\s*)([0-9][\d,]*(?:\.\d+)?)/i);
      if (m && rate(m[1])) list.push({ kind: 'currency_row', el, value: rate(m[1]) });
    }
    candidates = list;
  }
  // A converter needs a visible USD unit, numeric KRW amount and currency context.
  function observeCandidate(c) {
    if (!c.el.isConnected) return null;
    if (c.kind === 'converter') {
      const value = rate(c.el.value);
      if (!value || !c.usd.isConnected || !/^1(?:\.0+)?$/.test(c.usd.value.trim())) return null;
      const g = visibleGeometry(c.el),
        u = visibleGeometry(c.usd),
        src = visibleTextRange(c.group, /미국|USD|달러/),
        dst = visibleTextRange(c.group, /대한민국|KRW|원/);
      // Some pages display the selected country through a native select (option text has no range).
      const selects = [...c.group.querySelectorAll('select')];
      const nativeSelected = (pattern) => {
        for (const e of selects) {
          if (pattern.test(e.selectedOptions[0]?.textContent || '')) {
            const k = visibleGeometry(e);
            if (k.shown) return k;
          }
        }
        return null;
      };
      const source = src || nativeSelected(/미국|USD|달러/);
      const target = dst || nativeSelected(/대한민국|KRW|원/);
      return {
        kind: c.kind,
        value,
        valueBox: g,
        unitBox: u,
        sourceBox: source,
        targetBox: target,
        shown: !!(g.shown && u.shown && source && target),
      };
    }
    const token = visibleTextRange(c.el, /\d{1,2},\d{3}(?:\.\d+)?|\d{4}\.\d+/);
    const unit = visibleTextRange(c.el, /미국|USD/i);
    const q = visibleGeometry(c.el);
    return {
      kind: c.kind,
      value: c.value,
      valueBox: token || q,
      sourceBox: unit,
      shown: !!(q.shown && token && unit),
    };
  }
  // Retain aggregate page activity and geometry for whitelisted loading phrases only.
  function recordPageSignals(t) {
    const rows = [
      ...document.querySelectorAll(
        '[aria-busy=true],progress,[role=progressbar],[role=status],[role=alert],[class*="loading" i],[class*="spinner" i]',
      ),
    ].slice(0, 70);
    const counts = {};
    for (const el of rows) {
      const k =
        el.getAttribute('aria-busy') === 'true'
          ? 'aria_busy'
          : el.getAttribute('role') || (el.tagName === 'PROGRESS' ? 'progress' : 'css_hint');
      const rect = el.getBoundingClientRect();
      const seen =
        rect.width >= 5 &&
        rect.height >= 6 &&
        rect.right > 0 &&
        rect.bottom > 0 &&
        rect.left < innerWidth &&
        rect.top < innerHeight;
      const key = k + (seen ? '_intersects' : '_other');
      counts[key] = (counts[key] || 0) + 1;
    }
    const paras = [];
    const word =
      /(불러오는|가져오는|로딩|검색|조회|준비|처리)\s*중(?:입니다)?[.!…\s]*$|^(loading|searching|fetching|processing|please wait)(?: (?:the )?(?:results?|data|content|page))?[.!…\s]*$/i;
    for (const el of [...document.querySelectorAll('p')].slice(0, 1200)) {
      const text = code(el.textContent).replace(/\s*\d+(?:[./%]\d*)?\s*%?$/, '');
      const m = text.match(word);
      if (!m || paras.length >= 6) continue;
      const q = el.getBoundingClientRect(),
        ancestors = [],
        hits = [];
      const tag = (n) =>
        n &&
        /^(P|DIV|SPAN|A|BUTTON|MAIN|BODY|HTML|SECTION|ARTICLE|LI|UL|IMG|STRONG|LABEL|INPUT|ASIDE)$/.test(
          n.tagName,
        )
          ? n.tagName.toLowerCase()
          : n
            ? 'other'
            : null;
      for (let n = el; n && ancestors.length < 12; n = n.parentElement) {
        const c = getComputedStyle(n),
          role = n.getAttribute('role');
        ancestors.push({
          tag: tag(n),
          role:
            role && /^(status|alert|progressbar|presentation|none|main|region)$/.test(role)
              ? role
              : role
                ? 'other'
                : null,
          busy: n.getAttribute('aria-busy') === 'true',
          live: n.hasAttribute('aria-live'),
          hidden: n.hidden || n.getAttribute('aria-hidden') === 'true',
          inert: n.inert,
          opacity: c.opacity,
          display: c.display,
          visibility: c.visibility,
          contentVisibility: c.contentVisibility,
          clip: c.clip.startsWith('url') ? 'url' : c.clip,
          clipPath: c.clipPath.startsWith('url') ? 'url' : c.clipPath.slice(0, 90),
          overflow: [c.overflowX, c.overflowY],
          pointerEvents: c.pointerEvents,
          rect: dims(n.getBoundingClientRect()),
        });
      }
      for (const [fx, fy] of [
        [0.5, 0.5],
        [0.1, 0.2],
        [0.9, 0.2],
        [0.1, 0.8],
        [0.9, 0.8],
      ]) {
        const x = q.left + q.width * fx,
          y = q.top + q.height * fy,
          inView = x >= 0 && x < innerWidth && y >= 0 && y < innerHeight;
        const e = inView ? document.elementFromPoint(x, y) : null;
        hits.push({
          x: roundTenths(x),
          y: roundTenths(y),
          inView,
          own: !!e && (e === el || el.contains(e)),
          top: tag(e),
        });
      }
      paras.push({ token: m[1] || m[2], geometry: visibleGeometry(el), ancestors, hits });
    }
    observation.signals.push({
      t: roundTenths(t),
      counts,
      iframes: document.querySelectorAll('iframe').length,
      loadingParagraphs: paras,
    });
  }
  const observer = new MutationObserver((ms) => {
    const b = Math.floor(at() / 250);
    if (b > 68) return;
    const z = observation.buckets[b] || (observation.buckets[b] = { child: 0, attr: 0, text: 0 });
    for (const m of ms) {
      if (m.type === 'attributes') z.attr++;
      else if (m.type === 'characterData') z.text++;
      else z.child++;
    }
  });
  observer.observe(document, {
    childList: true,
    subtree: true,
    attributes: true,
    characterData: true,
  });
  // One positive sample is distinguished from the same rate/location on the next frame.
  function onAnimationFrame(t) {
    if (t > 17000) {
      observer.disconnect();
      return;
    }
    observation.frames++;
    if (prevFrame) observation.maxGap = Math.max(observation.maxGap, roundTenths(t - prevFrame));
    prevFrame = t;
    const started = at();
    const b = Math.floor(t / 500);
    if (b !== sigTick) {
      recordPageSignals(t);
      sigTick = b;
    }
    if (!observation.second) {
      if (t - scanAt >= 70) {
        refreshCandidates();
        scanAt = t;
      }
      if (candidates.length || t - sampleAt >= 35) {
        const xs = candidates.map(observeCandidate).filter(Boolean);
        const good = xs.find((x) => x.shown);
        for (const x of xs) {
          if (!observation.dom) observation.dom = { t: sampleTime(), value: x.value, kind: x.kind };
          if (!observation.sources[x.kind] || (!observation.sources[x.kind].shown && x.shown))
            observation.sources[x.kind] = { t: sampleTime(), ...x };
        }
        if (good) {
          const q = { t: sampleTime(), frame: observation.frames, ...good };
          if (!observation.first) {
            observation.first = q;
            observation.lastAbsentBeforeFirst = observation.lastAbsent;
          }
          const box = good.valueBox.rect,
            old = active?.valueBox.rect;
          if (
            active &&
            active.frame === observation.frames - 1 &&
            active.value === good.value &&
            active.kind === good.kind &&
            Math.abs(old.x - box.x) < 2 &&
            Math.abs(old.y - box.y) < 2
          ) {
            observation.firstStable = active;
            observation.second = q;
          }
          active = q;
        } else {
          observation.lastAbsent = sampleTime();
          active = null;
        }
        sampleAt = t;
      }
    }
    observation.work += at() - started;
    requestAnimationFrame(onAnimationFrame);
  }
  requestAnimationFrame(onAnimationFrame);
  globalThis.__fxSummary = () => {
    const n = performance.getEntriesByType('navigation')[0];
    const p = performance.getEntriesByType('paint');
    const rs = performance.getEntriesByType('resource');
    const k = observation.second?.t ?? 1e9;
    const late = {},
      completed = [];
    for (const r of rs) {
      if (r.responseEnd < k) continue;
      let host = 'other';
      try {
        const h = new URL(r.name, location.href).hostname;
        host =
          h === location.hostname
            ? 'document-host'
            : h.endsWith('.pstatic.net')
              ? 'pstatic'
              : h.endsWith('.naver.com')
                ? 'naver-other'
                : 'other';
      } catch {}
      const kind = r.initiatorType || 'unknown';
      const key = kind + '/' + host;
      late[key] = (late[key] || 0) + 1;
      completed.push({
        kind,
        host,
        start: roundTenths(r.startTime),
        end: roundTenths(r.responseEnd),
      });
    }
    return {
      ...observation,
      work: roundTenths(observation.work),
      at: sampleTime(),
      viewport: [innerWidth, innerHeight, devicePixelRatio],
      navigation:
        n &&
        Object.fromEntries(
          [
            'startTime',
            'responseStart',
            'responseEnd',
            'domInteractive',
            'domContentLoadedEventEnd',
            'loadEventEnd',
          ].map((k) => [k, roundTenths(n[k])]),
        ),
      paints: p.map((e) => ({ type: e.name, t: roundTenths(e.startTime) })),
      resources: {
        buffered: rs.length,
        late,
        latest: completed.sort((a, b) => a.end - b.end).slice(-12),
      },
    };
  };
})();
