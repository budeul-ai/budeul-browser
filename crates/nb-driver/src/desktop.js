// Tab titles are common to the embedded view and the external Chromium path.
(() => {
  if (window !== window.top) return;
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
