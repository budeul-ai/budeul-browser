// Fixed code passed to ego-browser nodejs. The harness supplies its verified TaskSpace and JSON arguments.
const start = new URL(args.start);
const origin = args.origin || start.origin;
const current = (raw) => {
  const url = new URL(raw);
  if (url.origin !== origin || (!args.origin && (url.pathname !== start.pathname || url.search))) {
    throw Error("This page is outside the benchmark task.");
  }
};
async function pages() {
  return (await task.pages()).filter((p) => p.openedBy === "agent");
}
function inspectDOM({ selector, contains, offset, limit, cap, origin }) {
  const matches = [], pending = [document];
  let skip = offset, chars = 0, scanned = 0;
  while (pending.length && matches.length < limit && chars < cap) {
    const doc = pending.shift();
    for (const item of doc.querySelectorAll(selector)) {
      if (++scanned > 20000) return matches;
      if (item.closest('script,style,noscript,template,[hidden],input[type="hidden"],input[type="password"],input[type="file"]')) continue;
      if (!item.getClientRects().length || getComputedStyle(item).visibility !== "visible") continue;
      let text = (item.innerText || item.getAttribute("aria-label") || "").trim();
      const href = item.tagName === "A" && new URL(item.href, doc.URL).origin === origin ? item.href : undefined;
      if (!text && !href && !item.matches("input,select,textarea")) continue;
      if (contains && !text.toLocaleLowerCase().includes(contains.toLocaleLowerCase())) continue;
      if (skip > 0) { --skip; continue; }
      text = text.slice(0, cap - chars);
      const row = {tag: item.tagName.toLowerCase(), text};
      if (href) row.href = href;
      if (item.hasAttribute("aria-expanded")) row.expanded = item.getAttribute("aria-expanded");
      if (item.matches('input[type="checkbox"],input[type="radio"]')) row.checked = item.checked;
      if (item.tagName === "SELECT") row.selected = [...item.selectedOptions].map(o => o.text);
      matches.push(row);
      chars += text.length + 40;
      if (chars >= cap || matches.length >= limit) break;
    }
    if (pending.length < 16) {
      for (const frame of doc.querySelectorAll("iframe")) {
        try {
          const child = frame.contentDocument;
          if (child && new URL(child.URL).origin === origin && pending.length < 16) pending.push(child);
        } catch {}
      }
    }
  }
  return matches;
}
let label = args.page, error = false, text = "";
let owned = await pages();
const viewports = {};
function emit(line) {
  if (text.length < args.cap) text += (text ? "\n" : "") + String(line).slice(0, args.cap - text.length);
}
for (const [i, s] of args.steps.entries()) {
  try {
    if (s.op === "pages" || s.op === "use") {
      owned = await pages();
      if (s.op === "pages") {
        for (const p of owned) {
          const url = await p.url();
          if (url === "about:blank" && p.label === "p1") emit("p1 about:blank");
          else if (new URL(url).origin === origin) emit(p.label + " " + url);
        }
      } else {
        if (!owned.some(p => p.label === s.page)) throw Error("Unknown task page; list pages.");
        const url = await task.page(s.page).url();
        if (url !== "about:blank" || s.page !== "p1") current(url);
        label = s.page;
        emit("Using " + label);
      }
      continue;
    }
    const page = owned.find(p => p.label === label);
    if (!page) throw Error("Page is not controlled by this benchmark.");
    const url = await page.url();
    if (s.op === "goto") {
      if (url !== "about:blank") current(url);
      const destination = new URL(s.url);
      await page.goto(origin + start.pathname + start.search + destination.hash, {timeout:15000});
      current(await page.url());
      emit(label + " opened " + await page.url());
      continue;
    }
    current(url);
    switch (s.op) {
      case "snapshot": {
        const options = s.scope === "full" ? {scope:"full_page"} : s.scope === "subtree" ? {scope:"subtree",root:s.root} : {};
        emit(await page.snapshot(options));
        break;
      }
      case "read":
        emit(JSON.stringify(await page.evaluate(inspectDOM, {selector:s.selector, contains:s.contains,
          offset:s.offset || 0, limit:s.limit || 20, cap:args.cap, origin})));
        break;
      case "click": {
        const receipt = await page.click(s.selector, {label:"Click task page element"});
        for (const popup of receipt?.popups || []) {
          const child = task.page(popup.label);
          const childURL = await child.url();
          if (childURL !== "about:blank") current(childURL);
          await child.cdp("Emulation.setDeviceMetricsOverride",{width:1280,height:713,deviceScaleFactor:1,mobile:false});
          viewports[popup.label] = await child.evaluate(()=>({width:innerWidth,height:innerHeight,dpr:devicePixelRatio}));
        }
        emit("Clicked " + s.selector + (receipt?.popups?.length ? "; popup " + receipt.popups.map(p => p.label).join(", ") : ""));
        break;
      }
      case "fill": await page.fill(s.selector,s.value); emit("Filled " + s.selector); break;
      case "select": await page.selectOption(s.selector,s.value); emit("Selected option in " + s.selector); break;
      case "press": await page.press(s.selector,s.key); emit("Pressed " + s.key + " in " + s.selector); break;
      case "wait": await page.waitForSelector(s.selector,{state:s.state || "visible",timeout:5000}); emit("Matched " + s.selector); break;
      case "scroll": await page.evaluate(px => window.scrollBy(0,px),s.pixels); emit("Scrolled " + s.pixels + " px"); break;
      default: throw Error("Unknown operation.");
    }
  } catch (e) {
    error = true;
    const message = "Step " + (i+1) + " (" + s.op + "): " + String(e.message || e).slice(0,1000);
    text = text.slice(0, Math.max(0, args.cap-message.length-1)) + (text ? "\n" : "") + message;
    break;
  }
}
console.log("EGO_FIXTURE_RESULT " + JSON.stringify({text,page:label,error,viewports}));
