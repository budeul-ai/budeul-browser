function diagnosticTimings() {
  const nav = performance.getEntriesByType('navigation')[0];
  const duration = (begin, end) => begin >= 0 && end >= begin && end > 0 ? end - begin : null;
  const resources = performance.getEntriesByType('resource');
  const paints = performance.getEntriesByType('paint');
  const paint = name => paints.find(e => e.name === name)?.startTime ?? null;
  return {
    origin: location.origin,
    state: document.readyState,
    elements: document.getElementsByTagName('*').length,
    metrics: {
      dns: nav && duration(nav.domainLookupStart, nav.domainLookupEnd),
      connect: nav && duration(nav.connectStart, nav.connectEnd),
      tls: nav?.secureConnectionStart > 0 ? duration(nav.secureConnectionStart, nav.connectEnd) : null,
      ttfb: nav && duration(nav.startTime, nav.responseStart),
      request_wait: nav && duration(nav.requestStart, nav.responseStart),
      download: nav && duration(nav.responseStart, nav.responseEnd),
      dom_interactive: nav?.domInteractive || null,
      dom_content_loaded: nav?.domContentLoadedEventEnd || null,
      load: nav?.loadEventEnd || null,
      first_paint: paint('first-paint'),
      first_contentful_paint: paint('first-contentful-paint')
    },
    count: resources.length,
    slowest: resources.sort((a,b) => b.duration - a.duration).slice(0,20).map(e => ({
      name: e.name.length <= 4096 ? e.name : '',
      duration: e.duration, transfer: e.transferSize, initiator: e.initiatorType,
      wait: e.requestStart > 0 ? duration(e.requestStart, e.responseStart) : null
    }))
  };
}
