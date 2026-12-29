/* Pure-DOM, exact-host inline Password Autofill picker anchored right beneath the focused login input.
   Zero innerHTML. Simple clickable list (no <select> dropdown). Click-to-fill only. */
(function () {
  if (window.__imcAutofillLoaded) return;
  window.__imcAutofillLoaded = true;

  let menu = null;
  let pending = [];
  let activeInput = null;

  const LOGIN_SELECTOR =
    'input[type="password"], input[type="email"], input[autocomplete="username"], input[autocomplete="current-password"], input[name*="username" i], input[name*="user" i], input[name*="email" i], input[name*="login" i], input[id*="user" i], input[id*="email" i]';

  function hideMenu() {
    if (menu) { menu.remove(); menu = null; }
  }

  function setNativeValue(el, val) {
    const proto = el.tagName === 'TEXTAREA' ? window.HTMLTextAreaElement.prototype : window.HTMLInputElement.prototype;
    const desc = Object.getOwnPropertyDescriptor(proto, 'value');
    if (desc && desc.set) desc.set.call(el, val);
    else el.value = val;
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  function fillCredentials(user, pass) {
    const pwInput = document.querySelector('input[type="password"], input[autocomplete="current-password"]');
    if (pwInput && pass) setNativeValue(pwInput, pass);
    const userInput = document.querySelector(
      'input[type="email"], input[autocomplete="username"], input[name*="username" i], input[name*="user" i], input[name*="email" i], input[name*="login" i], input[id*="user" i], input[id*="email" i], input[type="text"]'
    );
    if (userInput && user && userInput !== pwInput) setNativeValue(userInput, user);
  }

  function positionMenu() {
    if (!menu || !activeInput || !activeInput.isConnected) { hideMenu(); return; }
    const r = activeInput.getBoundingClientRect();
    const w = Math.max(220, Math.min(340, Math.round(r.width)));
    menu.style.left = Math.max(6, Math.round(r.left)) + 'px';
    menu.style.top = Math.round(r.bottom + 4) + 'px';
    menu.style.width = w + 'px';
  }

  function showMenuFor(input) {
    if (!pending.length || !document.documentElement) return;
    activeInput = input;
    hideMenu();

    menu = document.createElement('div');
    menu.style.cssText = 'position:fixed;z-index:2147483647;background:#1A2020;color:#E2DAC2;border:1.5px solid #4FBBBC;border-radius:8px;overflow:hidden;box-shadow:0 12px 32px rgba(0,0,0,.65);font:12.5px/1.3 "Segoe UI",system-ui,sans-serif;max-height:220px;overflow-y:auto';

    pending.forEach((entry) => {
      const row = document.createElement('button');
      row.type = 'button';
      row.style.cssText = 'width:100%;padding:8px 11px;border:0;border-bottom:1px solid rgba(255,255,255,.06);background:transparent;color:#E2DAC2;text-align:left;cursor:pointer;display:flex;align-items:center;gap:8px;font:inherit';
      row.addEventListener('mouseenter', () => { row.style.background = 'rgba(79,187,188,.18)'; });
      row.addEventListener('mouseleave', () => { row.style.background = 'transparent'; });

      const user = document.createElement('span');
      user.textContent = entry.username || entry.name || 'Saved login';
      user.style.cssText = 'flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-weight:600';

      const sub = document.createElement('span');
      sub.textContent = '••••••••';
      sub.style.cssText = 'color:#9aa39f;font-size:11px;flex-shrink:0';

      row.append(user, sub);
      row.addEventListener('mousedown', (e) => {
        e.preventDefault();
        fillCredentials(entry.username || '', entry.password || '');
        hideMenu();
      });
      menu.appendChild(row);
    });

    document.documentElement.appendChild(menu);
    positionMenu();
  }

  document.addEventListener('focusin', (e) => {
    const el = e.target;
    if (el && el.matches && el.matches(LOGIN_SELECTOR)) {
      showMenuFor(el);
    }
  }, true);

  document.addEventListener('mousedown', (e) => {
    if (!menu) return;
    if (menu.contains(e.target) || e.target === activeInput) return;
    hideMenu();
  }, true);

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') hideMenu();
  }, true);

  window.addEventListener('scroll', positionMenu, true);
  window.addEventListener('resize', positionMenu);

  window.__imcAutofillOffer = function (entries) {
    pending = Array.isArray(entries) ? entries : [];
    if (!pending.length) {
      hideMenu();
      return;
    }
    const cur = document.activeElement;
    if (cur && cur.matches && cur.matches(LOGIN_SELECTOR)) {
      showMenuFor(cur);
    }
  };
})();
