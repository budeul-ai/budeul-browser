
// Installed in the driver's isolated world in every desktop frame.
(() => {
  // A platform select menu is outside the captured viewport. Let Chromium draw
  // the picker in the page while the control is pressed or open. :where keeps
  // the rule below site-specific styles. Chromium still owns selection and events.
  const installPicker = () => {
    if (!CSS.supports('appearance', 'base-select')) return;
    const menu = ':where(select:enabled:not([multiple]):is(:not([size]),[size="0"],[size="1"]):is(:active,:open))';
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(`${menu}, ${menu}::picker(select) { appearance: base-select; }`);
    document.adoptedStyleSheets.push(sheet);
  };
  window.addEventListener('DOMContentLoaded', installPicker);
  if (document.readyState !== 'loading') installPicker();

  if (window !== window.top) return;
  const report = () => {
    if (!document.hidden) globalThis.__budeulBrowserChanged(document.hasFocus() ? 'focused' : 'visible');
  };
  const changed = (event) => { if (event.isTrusted) report(); };
  document.addEventListener('visibilitychange', changed);
  window.addEventListener('focus', changed);
  report();

  // A same-origin popup can reuse its initial about:blank window while replacing
  // the document. Listen on the window and rebind the observer to the new head.
  let last;
  const update = () => {
    const title = document.title.slice(0, 4096);
    if (title !== last) globalThis.__budeulBrowserChanged('title:' + title);
    last = title;
  };
  const titles = new MutationObserver(update);
  // This script can run before the parser creates <head>. Start observing it as
  // soon as it exists, even if a later script delays DOMContentLoaded for seconds.
  const parser = new MutationObserver(() => { if (document.head) watchTitle(); });
  const watchTitle = () => {
    parser.disconnect();
    titles.disconnect();
    if (document.head) {
      titles.observe(document.head, { childList: true, subtree: true, characterData: true });
    } else if (document.readyState === 'loading') {
      parser.observe(document, { childList: true, subtree: true });
    }
    last = undefined;
    update();
  };
  window.addEventListener('DOMContentLoaded', watchTitle);
  // BFCache restores an existing document without a second DOMContentLoaded.
  window.addEventListener('pageshow', (event) => { if (event.persisted) watchTitle(); });
  watchTitle();
})();
