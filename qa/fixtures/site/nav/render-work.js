// One deliberately slow frame on a disposable loopback page. Only a trusted
// button press runs the workload. The server counts each press separately.
document.querySelector('button').onclick = async event => {
  if (!event.isTrusted) return
  const panel = document.querySelector('main')
  panel.setAttribute('aria-busy', 'true')
  await fetch('/workflows/diagnostic-render', {method: 'POST'})
  requestAnimationFrame(() => {
    panel.style.padding = '2px'
    const until = performance.now() + 125
    let n = panel.offsetWidth
    while (performance.now() < until) n = (n + 1) % 10000
    panel.dataset.sample = String(n)
    requestAnimationFrame(() => {
      panel.removeAttribute('aria-busy')
      document.querySelector('p').textContent = 'Chart updated'
    })
  })
}
