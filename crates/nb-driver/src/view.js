// The drop-down lists of a page, for the person who uses the tab through its picture (design
// §8.9). The browser draws an open list in a window of its own, which the picture does not
// have: the list is read here and shown beside the picture instead. Runs in a world of its own.
function (name, ...args) {
  const made = (globalThis.__budeulView ||= { list: null });
  const read = {
    // The entries of the list at this point, which gets the focus; null when there is none.
    open: (x, y) => {
      made.list = null;
      let el = document.elementFromPoint(x, y);
      while (el?.shadowRoot) {
        const inner = el.shadowRoot.elementFromPoint(x, y);
        if (!inner || inner === el) break;
        el = inner;
      }
      el = el?.closest('select, label') ?? null;
      if (el instanceof HTMLLabelElement) el = el.control;
      if (!(el instanceof HTMLSelectElement) || el.multiple || el.size > 1 || el.disabled) return null;
      el.focus({ preventScroll: true });
      made.list = el;
      return [...el.options].slice(0, 300).map((option) => ({
        text: option.label.trim().slice(0, 120),
        disabled: option.disabled || !!option.closest('optgroup')?.disabled,
        selected: option.selected,
      }));
    },
    // Whether the entry was chosen. The page hears of it as it does of a choice by hand.
    choose: (item) => {
      const el = made.list;
      made.list = null;
      const option = el?.isConnected && !el.disabled ? el.options[item] : null;
      if (!option || option.disabled) return false;
      if (el.selectedIndex === item) return true;
      el.selectedIndex = item;
      el.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    },
  };
  return read[name](...args);
}
