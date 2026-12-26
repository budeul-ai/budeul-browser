async function diagnosticTimings(_name, recentlyActive) {
  const frameType = 'long-animation-frame';
  const supported = globalThis.PerformanceObserver?.supportedEntryTypes?.includes(frameType);
  // A status update (or even a subsequent rAF) can precede the compositor's
  // timing report. Listen for the actual entry, only during this read.
  if (recentlyActive && supported && document.visibilityState === 'visible') {
    await new Promise(resolve => {
      const done = () => {
        clearTimeout(timer);
        observer.disconnect();
        resolve();
      };
      const observer = new PerformanceObserver(done);
      const timer = setTimeout(done, 120);
      try {
        observer.observe({type: frameType});
      } catch {
        done();
      }
    });
  }
  const nav = performance.getEntriesByType('navigation')[0];
  const duration = (begin, end) => begin >= 0 && end >= begin && end > 0 ? end - begin : null;
  const resources = performance.getEntriesByType('resource');
  const paints = performance.getEntriesByType('paint');
  const paint = name => paints.find(e => e.name === name)?.startTime ?? null;
  // Read the document's existing buffer. Do not attach an observer to
  // every page, inspect page objects or turn on browser-wide tracing.
  const stalls = () => {
    if (!supported) return null;
    const frames = performance.getEntriesByType(frameType);
    const rows = frames.sort((a, b) =>
      b.blockingDuration - a.blockingDuration || b.duration - a.duration
    ).slice(0, 5).map(frame => {
      let longest;
      for (const script of frame.scripts ?? []) {
        if (!longest || script.duration > longest.duration) longest = script;
      }
      const url = longest?.sourceURL;
      return {
        start: frame.startTime,
        total: frame.duration,
        blocking: frame.blockingDuration,
        render: frame.renderStart > 0 ? duration(frame.renderStart, frame.startTime + frame.duration) : null,
        script: longest && {
          url: url && url.length <= 4096 ? url : '',
          duration: longest.duration,
          forced: longest.forcedStyleAndLayoutDuration
        }
      };
    });
    return {count: frames.length, rows};
  };
  return {
    origin: location.origin,
    state: document.readyState,
    navigation: nav?.type,
    elements: document.getElementsByTagName('*').length,
    metrics: {
      dns: nav && duration(nav.domainLookupStart, nav.domainLookupEnd),
      connect: nav && duration(nav.connectStart, nav.connectEnd),
      tls: nav?.secureConnectionStart > 0 ? duration(nav.secureConnectionStart, nav.connectEnd) : null,
      ttfb: nav && duration(nav.startTime, nav.responseStart),
      response_end: nav && duration(nav.startTime, nav.responseEnd),
      request_wait: nav && duration(nav.requestStart, nav.responseStart),
      download: nav && duration(nav.responseStart, nav.responseEnd),
      dom_interactive: nav?.domInteractive || null,
      dom_content_loaded: nav?.domContentLoadedEventEnd || null,
      load: nav?.loadEventEnd || null,
      first_paint: paint('first-paint'),
      first_contentful_paint: paint('first-contentful-paint')
    },
    count: resources.length,
    stalls: stalls(),
    slowest: resources.sort((a,b) => b.duration - a.duration).slice(0,20).map(e => ({
      name: e.name.length <= 4096 ? e.name : '',
      duration: e.duration, transfer: e.transferSize, initiator: e.initiatorType,
      wait: e.requestStart > 0 ? duration(e.requestStart, e.responseStart) : null
    }))
  };
}
