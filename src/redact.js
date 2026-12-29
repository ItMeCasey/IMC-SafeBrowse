/* Pure-DOM, all-frame Stream Safe redaction injected via AddScriptToExecuteOnDocumentCreated.
   Zero innerHTML (Trusted Types safe). Runs only when window.__imcSafeApply({mode, terms, finance}) activates it. */
(function () {
  if (window.__imcSafeLoaded) return;
  window.__imcSafeLoaded = true;

  const SECRET_RE = /\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b|\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b|\b\d{3}-\d{2}-\d{4}\b|\b(?:\d{4}[-\s]?){3}\d{4}\b|\bG-\d{6}\b|\b\d{3}[\s-]\d{3}\b|\b(?:sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AIza[0-9A-Za-z_-]{20,}|xox[baprs]-[0-9A-Za-z-]{15,}|AKIA[0-9A-Z]{16})\b/g;
  const LABELED_RE = /\b(?:account\s*(?:number|no\.?|#)|acct\.?\s*(?:number|no\.?|#)|routing\s*(?:number|no\.?|#)|aba\s*(?:number|no\.?|#)|card\s*(?:number|no\.?|#)|ssn|social\s*security\s*(?:number|no\.?|#)?|tax\s*id|ein|cvv2?|cvc|security\s*code|verification\s*code|login\s*code|sign[-\s]?in\s*code|auth(?:entication)?\s*code|one[-\s]?time\s*(?:code|password|passcode)|passcode|2fa(?:\s*code)?|otp|totp|code|pin|order\s*(?:number|no\.?|#)|tracking\s*(?:number|no\.?|#)|phone\s*(?:number|no\.?|#)?|visa|master\s*card|amex|american\s*express|discover|checking|savings|debit|credit|ending\s+in|last\s*4)\s*(?:ending\s+in\s*|is\s*)?[:#-]?\s*([*•xX]{2,}[\s-]*\d{2,}|\d[\d-]{2,24}\d|\d{3}\s\d{3}|\d{4,8})/gi;
  const FINANCE_RE = /(?:\$\s?\d[\d,]*(?:\.\d{1,2})?|\b[*•xX]{2,}[\s-]*\d{2,}|\b\d{3,}\b|\b\d{2,4}(?:[-\s]\d{2,6}){1,4}\b)/g;

  let mode = 'off'; // 'off' | 'redact' | 'blur'
  let terms = [];
  let finance = false;
  let styleEl = null;
  let blurEl = null;
  let observer = null;
  let queued = false;

  const esc = (s) => String(s).replace(/[.*+?^${}()|[\]\\]/g, '\\$&');

  function findMatches(text) {
    const raw = [];
    if (!text) return raw;
    let m;
    SECRET_RE.lastIndex = 0;
    while ((m = SECRET_RE.exec(text)) !== null) raw.push({ start: m.index, end: m.index + m[0].length, value: m[0] });
    LABELED_RE.lastIndex = 0;
    while ((m = LABELED_RE.exec(text)) !== null) {
      const val = m[1];
      const start = m.index + m[0].lastIndexOf(val);
      raw.push({ start, end: start + val.length, value: val });
    }
    if (finance) {
      FINANCE_RE.lastIndex = 0;
      while ((m = FINANCE_RE.exec(text)) !== null) raw.push({ start: m.index, end: m.index + m[0].length, value: m[0] });
    }
    const clean = terms.map((t) => String(t || '').trim()).filter((t) => t.length >= 2).sort((a, b) => b.length - a.length);
    if (clean.length) {
      const re = new RegExp(clean.map(esc).join('|'), 'gi');
      while ((m = re.exec(text)) !== null) if (m[0].length) raw.push({ start: m.index, end: m.index + m[0].length, value: m[0] });
    }
    if (raw.length <= 1) return raw;
    raw.sort((a, b) => a.start - b.start || b.end - a.end);
    const out = [raw[0]];
    for (let i = 1; i < raw.length; i++) {
      const prev = out[out.length - 1], cur = raw[i];
      if (cur.start < prev.end) { if (cur.end > prev.end) { prev.end = cur.end; prev.value = text.slice(prev.start, prev.end); } }
      else out.push(cur);
    }
    return out;
  }

  function ensureStyle() {
    if (styleEl) return;
    styleEl = document.createElement('style');
    styleEl.textContent = [
      '.imc-sb-r{filter:blur(6px);background:rgba(236,70,36,.22);border-radius:3px;padding:0 3px;cursor:pointer;user-select:none}',
      '.imc-sb-r.imc-sb-rev{filter:none;background:rgba(79,187,188,.18);user-select:text}',
      '.imc-sb-ib{filter:blur(6px)!important}',
      'input[type="email"],input[type="tel"],input[type="password"],input[autocomplete*="password" i],input[autocomplete*="email" i],input[autocomplete*="tel" i],input[autocomplete*="address" i],input[autocomplete*="cc-" i],input[autocomplete*="one-time-code" i],input[name*="pass" i],input[name*="email" i],input[name*="phone" i],input[name*="address" i],input[name*="card" i],input[name*="ssn" i],input[name*="routing" i],input[name*="account" i],input[name*="otp" i],input[name*="token" i],input[name*="secret" i],input[id*="pass" i],input[placeholder*="password" i],input[placeholder*="email" i],input[placeholder*="address" i]{filter:blur(6px)!important}',
      'img[alt*="avatar" i],img[alt*="profile" i],img[src*="googleusercontent" i],img[src*="avatars.githubusercontent" i],img[src*="gravatar" i],img[class*="avatar" i],img[class*="profile" i]{filter:blur(14px)!important}'
    ].join('');
    (document.head || document.documentElement).appendChild(styleEl);
  }

  function scan() {
    if (mode === 'off' || !document.body) return;
    ensureStyle();
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const nodes = [];
    let n;
    while ((n = walker.nextNode())) if (n.nodeValue && n.nodeValue.length >= 2) nodes.push(n);
    for (const node of nodes) {
      const p = node.parentElement;
      if (!p || p.closest('.imc-sb-r,script,style,textarea,input,[contenteditable="true"]')) continue;
      const hits = findMatches(node.nodeValue);
      if (!hits.length) continue;
      const frag = document.createDocumentFragment();
      let idx = 0;
      for (const h of hits) {
        if (h.start > idx) frag.appendChild(document.createTextNode(node.nodeValue.slice(idx, h.start)));
        const sp = document.createElement('span');
        sp.className = 'imc-sb-r';
        sp.textContent = h.value;
        sp.title = 'Click to reveal / hide';
        sp.addEventListener('click', (e) => { e.stopPropagation(); sp.classList.toggle('imc-sb-rev'); });
        frag.appendChild(sp);
        idx = h.end;
      }
      if (idx < node.nodeValue.length) frag.appendChild(document.createTextNode(node.nodeValue.slice(idx)));
      node.replaceWith(frag);
    }
    for (const el of document.querySelectorAll('input,textarea')) {
      el.classList.toggle('imc-sb-ib', !!(el.value && el.value.length >= 2 && findMatches(el.value).length));
    }
  }

  function clearAll() {
    for (const el of document.querySelectorAll('.imc-sb-r')) el.replaceWith(document.createTextNode(el.textContent));
    for (const el of document.querySelectorAll('.imc-sb-ib')) el.classList.remove('imc-sb-ib');
    const oldBar = document.getElementById('imc-sb-blurbar');
    if (oldBar) oldBar.remove();
    if (styleEl) { styleEl.remove(); styleEl = null; }
    if (blurEl) { blurEl.remove(); blurEl = null; }
    if (observer) { observer.disconnect(); observer = null; }
  }

  function showBlurBar() {
    if (document.getElementById('imc-sb-blurbar') || !document.documentElement) return;
    const bar = document.createElement('div');
    bar.id = 'imc-sb-blurbar';
    bar.style.cssText = 'position:fixed;top:14px;left:50%;transform:translateX(-50%);z-index:2147483647;background:#1A2020;color:#E2DAC2;border:1.5px solid #EC4624;border-radius:8px;padding:7px 14px;display:flex;align-items:center;gap:10px;font:600 12px "Segoe UI",system-ui,sans-serif;box-shadow:0 12px 32px rgba(0,0,0,.6);pointer-events:auto!important;filter:none!important';
    const dot = document.createElement('span');
    dot.style.cssText = 'width:8px;height:8px;border-radius:50%;background:#EC4624;display:inline-block';
    const lbl = document.createElement('span');
    lbl.textContent = 'Page blurred for stream safety';
    const x = document.createElement('button');
    x.type = 'button';
    x.textContent = '×';
    x.title = 'Dismiss blur bar';
    x.style.cssText = 'background:transparent;border:0;color:#9aa39f;font:700 15px/1 "Segoe UI",sans-serif;cursor:pointer;padding:0 2px';
    x.addEventListener('click', () => bar.remove());
    bar.append(dot, lbl, x);
    document.documentElement.appendChild(bar);
  }

  window.__imcSafeApply = function (cfg) {
    mode = (cfg && cfg.mode) || 'off';
    terms = (cfg && Array.isArray(cfg.terms)) ? cfg.terms : [];
    finance = !!(cfg && cfg.finance);
    clearAll();
    if (mode === 'off') return;
    if (mode === 'blur') {
      blurEl = document.createElement('style');
      blurEl.textContent = 'body{filter:blur(22px)!important;pointer-events:none!important;user-select:none!important}';
      (document.head || document.documentElement).appendChild(blurEl);
      showBlurBar();
    }
    scan();
    if (document.documentElement) {
      observer = new MutationObserver(() => {
        if (queued) return;
        queued = true;
        requestAnimationFrame(() => { queued = false; scan(); });
      });
      observer.observe(document.documentElement, { childList: true, subtree: true });
    }
  };

  document.addEventListener('input', (e) => {
    if (mode === 'off') return;
    const el = e.target;
    if (!el || (el.tagName !== 'INPUT' && el.tagName !== 'TEXTAREA')) return;
    el.classList.toggle('imc-sb-ib', !!(el.value && el.value.length >= 2 && findMatches(el.value).length));
  }, true);

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) for (const el of document.querySelectorAll('.imc-sb-rev')) el.classList.remove('imc-sb-rev');
  });
})();
