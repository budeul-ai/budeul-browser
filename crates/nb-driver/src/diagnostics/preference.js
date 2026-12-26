// A narrow diagnostic for a known, non-secret page preference. The page's
// own cookie visibility rules still apply. Only the selected setting can
// leave this isolated world. Never return an entire cookie string.
function preference(name, origin) {
  if (origin !== location.origin) return null;
  const prefix = name + '=';
  const entries = document.cookie.split(';').map(s => s.trimStart()).filter(s => s.startsWith(prefix));
  if (entries.length !== 1) return null;
  const value = entries[0].slice(prefix.length);
  if (!/^[A-Za-z0-9_-]{0,32}$/.test(value) || /\d{6}/.test(value)) return null;
  if (value.length >= 16 && /\d/.test(value) && /[a-z]/i.test(value)) return null;
  return value;
}
