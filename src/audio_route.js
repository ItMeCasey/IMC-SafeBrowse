/* Best-effort per-tab setSinkId() audio routing shim injected into HTTPS pages.
   Caveat: cannot redirect pre-existing AudioContext nodes, DRM reset paths, or locked prototypes. */
(function () {
  if (window.__imcAudioRouteLoaded) return;
  window.__imcAudioRouteLoaded = true;
  let sinkId = '';

  async function applyOne(el) {
    if (!el || typeof el.setSinkId !== 'function') return;
    try { await el.setSinkId(sinkId); } catch (e) { /* permission or site restriction */ }
  }
  function applyAll() {
    for (const el of document.querySelectorAll('video,audio')) applyOne(el);
  }
  document.addEventListener('play', (e) => { if (sinkId && e.target) applyOne(e.target); }, true);
  window.__imcSetAudioSink = function (id) {
    sinkId = String(id || '');
    applyAll();
  };
})();
