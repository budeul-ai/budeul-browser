
// Installed in the driver's isolated world in external Chromium frames only.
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
})();
