
// Installed in the driver's isolated world. More than one native window can
// show a page at the same time. A visible background page has no input focus.
(() => {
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
  const watchTitle = () => {
    titles.disconnect();
    if (document.head) {
      titles.observe(document.head, { childList: true, subtree: true, characterData: true });
    }
    last = undefined;
    update();
  };
  window.addEventListener('DOMContentLoaded', watchTitle);
  // BFCache restores an existing document without a second DOMContentLoaded.
  window.addEventListener('pageshow', (event) => { if (event.persisted) watchTitle(); });
  if (document.readyState !== 'loading') watchTitle();
})();
