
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
})();
