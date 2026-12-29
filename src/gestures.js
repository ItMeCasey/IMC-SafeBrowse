/* Native Right-Click Drag Mouse Gestures for IMC SafeBrowse.
   Zero IPC/host-object exposure — runs purely inside each page.
   Gestures: Left=Back, Right=Forward, Down=Reload, Up=Scroll Top, Down-Up=Scroll Bottom. */
(function () {
  if (window.__imcGesturesLoaded) return;
  window.__imcGesturesLoaded = true;

  let enabled = true;
  window.__imcSetGestures = function (on) { enabled = !!on; };

  let active = false;
  let moved = false;
  let startX = 0, startY = 0;
  let lastX = 0, lastY = 0;
  let seq = '';
  let hud = null;
  let suppressContext = false;

  const LABELS = {
    L: '← Back',
    R: '→ Forward',
    D: '↓ Reload',
    U: '↑ Top',
    DU: '↓↑ Bottom',
  };

  function showHud(text) {
    if (!hud) {
      hud = document.createElement('div');
      hud.style.cssText = 'position:fixed;top:24px;left:50%;transform:translateX(-50%);z-index:2147483647;background:rgba(20,25,25,.92);color:#4FBBBC;border:1.5px solid #4FBBBC;border-radius:8px;padding:6px 14px;font:700 13px "Segoe UI",system-ui,sans-serif;pointer-events:none;box-shadow:0 8px 24px rgba(0,0,0,.55)';
      (document.body || document.documentElement).appendChild(hud);
    }
    hud.textContent = text;
    hud.style.display = 'block';
  }

  function hideHud() {
    if (hud) hud.style.display = 'none';
  }

  function addDir(dir) {
    if (seq[seq.length - 1] !== dir && seq.length < 3) {
      seq += dir;
      if (LABELS[seq]) showHud(LABELS[seq]);
      else showHud(seq);
    }
  }

  document.addEventListener('mousedown', (e) => {
    if (!enabled || e.button !== 2) return;
    active = true;
    moved = false;
    startX = lastX = e.clientX;
    startY = lastY = e.clientY;
    seq = '';
  }, true);

  document.addEventListener('mousemove', (e) => {
    if (!active || !enabled) return;
    const dx = e.clientX - lastX;
    const dy = e.clientY - lastY;
    if (Math.hypot(dx, dy) < 28) return;
    if (Math.hypot(e.clientX - startX, e.clientY - startY) >= 28) moved = true;
    lastX = e.clientX;
    lastY = e.clientY;
    if (Math.abs(dx) > Math.abs(dy)) addDir(dx > 0 ? 'R' : 'L');
    else addDir(dy > 0 ? 'D' : 'U');
  }, true);

  document.addEventListener('mouseup', (e) => {
    if (!active || e.button !== 2) return;
    active = false;
    hideHud();
    if (!moved || !seq) return;
    suppressContext = true;
    setTimeout(() => { suppressContext = false; }, 120);
    if (seq === 'L') window.history.back();
    else if (seq === 'R') window.history.forward();
    else if (seq === 'D') window.location.reload();
    else if (seq === 'U') window.scrollTo({ top: 0, behavior: 'smooth' });
    else if (seq === 'DU') window.scrollTo({ top: document.documentElement.scrollHeight, behavior: 'smooth' });
  }, true);

  document.addEventListener('contextmenu', (e) => {
    if (suppressContext) {
      e.preventDefault();
      e.stopPropagation();
      suppressContext = false;
    }
  }, true);
})();
