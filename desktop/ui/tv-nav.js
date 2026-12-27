(function () {
  const FOCUSABLE_SELECTOR = [
    '.nav-item',
    '.media-card',
    '.cw-card',
    '.tv-card',
    '.stream-row',
    '.ep-btn',
    '.pill',
    '.suggestion-item',
    'button:not(:disabled)',
    'select:not(:disabled)',
    'input:not([type="hidden"]):not(:disabled)',
    'a[href]',
  ].join(', ');

  let lastCardFocus = null;

  function detectTvMode() {
    try {
      if (window.MovieBoxAndroid && typeof window.MovieBoxAndroid.isTv === 'function') {
        return Boolean(window.MovieBoxAndroid.isTv());
      }
    } catch {}
    if (location.search.includes('tv=1')) return true;
    const ua = navigator.userAgent || '';
    return /Android.*TV|AFT|BRAVIA|MIBOX|SHIELD|GoogleTV|SMART-TV|SmartTV/i.test(ua);
  }

  function detectMobileMode() {
    if (detectTvMode()) return false;
    try {
      if (window.MovieBoxAndroid && typeof window.MovieBoxAndroid.isTv === 'function' && !window.MovieBoxAndroid.isTv()) {
        return true;
      }
    } catch {}
    return window.innerWidth <= 860 || /Android.*Mobile|iPhone|iPod/i.test(navigator.userAgent || '');
  }

  function enableTvMode(force = false) {
    const tv = force || detectTvMode();
    if (tv) {
      document.body.classList.remove('mobile-mode');
      document.body.classList.add('tv-mode');
      const hint = document.querySelector('.shortcut-hint');
      if (hint) {
        hint.innerHTML = 'Remote: <kbd>D-Pad</kbd> Move · <kbd>OK</kbd> Select · <kbd>Back</kbd> Return';
      }
    } else if (detectMobileMode()) {
      document.body.classList.add('mobile-mode');
    }
  }

  function isVisible(el) {
    if (!el || !el.isConnected) return false;
    if (el.closest('.hidden')) return false;
    const style = window.getComputedStyle(el);
    if (style.display === 'none' || style.visibility === 'hidden' || Number(style.opacity) === 0) {
      return false;
    }
    const r = el.getBoundingClientRect();
    return r.width > 2 && r.height > 2;
  }

  function refreshFocusables() {
    document
      .querySelectorAll('.media-card, .cw-card, .tv-card, .stream-row, .suggestion-item')
      .forEach((el) => {
        if (!el.hasAttribute('tabindex')) el.setAttribute('tabindex', '0');
      });
  }

  function getActiveScopeRoot() {
    const modal = document.getElementById('detailsModal');
    if (modal && !modal.classList.contains('hidden')) {
      return modal;
    }
    const suggest = document.getElementById('suggestionsBox');
    if (suggest && !suggest.classList.contains('hidden') && document.activeElement?.closest('.search-wrap')) {
      return document.querySelector('.search-wrap') || document.body;
    }
    return document.body;
  }

  function getFocusableElements(root) {
    refreshFocusables();
    const list = [];
    const seen = new Set();
    const candidates = (root || document.body).querySelectorAll(FOCUSABLE_SELECTOR);
    for (const el of candidates) {
      if (seen.has(el)) continue;
      if (el.closest('.view') && !el.closest('.view.active') && root === document.body) continue;
      if (!isVisible(el)) continue;
      seen.add(el);
      list.push(el);
    }
    return list;
  }

  function rectCenter(r) {
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }

  function pickDirectional(current, dir, candidates) {
    const curRect = current.getBoundingClientRect();
    const cur = rectCenter(curRect);

    let best = null;
    let bestScore = Infinity;

    for (const el of candidates) {
      if (el === current) continue;
      const r = el.getBoundingClientRect();
      const c = rectCenter(r);
      const dx = c.x - cur.x;
      const dy = c.y - cur.y;

      let primary = 0;
      let perp = 0;
      let overlap = false;

      if (dir === 'right') {
        if (dx <= 6) continue;
        primary = dx;
        perp = Math.abs(dy);
        overlap = !(r.bottom < curRect.top || r.top > curRect.bottom);
      } else if (dir === 'left') {
        if (dx >= -6) continue;
        primary = -dx;
        perp = Math.abs(dy);
        overlap = !(r.bottom < curRect.top || r.top > curRect.bottom);
      } else if (dir === 'down') {
        if (dy <= 6) continue;
        primary = dy;
        perp = Math.abs(dx);
        overlap = !(r.right < curRect.left || r.left > curRect.right);
      } else if (dir === 'up') {
        if (dy >= -6) continue;
        primary = -dy;
        perp = Math.abs(dx);
        overlap = !(r.right < curRect.left || r.left > curRect.right);
      }

      const penalty = overlap ? perp * 0.45 : perp * 2.8 + 180;
      const score = primary + penalty;
      if (score < bestScore) {
        bestScore = score;
        best = el;
      }
    }

    return best;
  }

  function focusElement(el) {
    if (!el) return false;
    try {
      el.focus({ preventScroll: true });
    } catch {
      el.focus();
    }
    if (el.classList.contains('media-card') || el.classList.contains('cw-card') || el.classList.contains('tv-card')) {
      lastCardFocus = el;
    }
    try {
      el.scrollIntoView({ behavior: 'smooth', block: 'nearest', inline: 'nearest' });
    } catch {
      el.scrollIntoView();
    }
    return true;
  }

  function focusFirstInMain() {
    const activeView = document.querySelector('.view.active');
    const candidates = getFocusableElements(activeView || document.body);
    return focusElement(candidates[0]);
  }

  window.movieboxHandleBack = function () {
    const sidebar = document.getElementById('appSidebar');
    if (sidebar && sidebar.classList.contains('open')) {
      sidebar.classList.remove('open');
      document.getElementById('drawerBackdrop')?.classList.add('hidden');
      return true;
    }
    const suggest = document.getElementById('suggestionsBox');
    if (suggest && !suggest.classList.contains('hidden')) {
      suggest.classList.add('hidden');
      document.getElementById('globalSearchInput')?.focus();
      return true;
    }
    const modal = document.getElementById('detailsModal');
    if (modal && !modal.classList.contains('hidden')) {
      modal.classList.add('hidden');
      if (lastCardFocus && isVisible(lastCardFocus)) {
        focusElement(lastCardFocus);
      } else {
        focusFirstInMain();
      }
      return true;
    }
    if (typeof state !== 'undefined' && state.view && state.view !== 'discover') {
      if (typeof switchView === 'function') switchView('discover');
      const activeNav = document.querySelector('.nav-item.active');
      if (activeNav) focusElement(activeNav);
      return true;
    }
    return false;
  };

  function shouldBypassInputArrow(el, key) {
    if (!el) return false;
    if (el.tagName === 'TEXTAREA') return true;
    if (el.tagName === 'INPUT') {
      const type = (el.type || 'text').toLowerCase();
      if (type === 'text' || type === 'search' || type === 'url') {
        if (key === 'ArrowLeft' && el.selectionStart > 0) return true;
        if (key === 'ArrowRight' && el.selectionStart < (el.value || '').length) return true;
      }
    }
    if (el.tagName === 'SELECT' && (key === 'ArrowUp' || key === 'ArrowDown')) {
      return false;
    }
    return false;
  }

  document.addEventListener('keydown', (e) => {
    const keyMap = {
      ArrowLeft: 'left',
      ArrowRight: 'right',
      ArrowUp: 'up',
      ArrowDown: 'down',
    };

    if (e.key === 'Escape' || (e.key === 'Backspace' && document.activeElement?.tagName !== 'INPUT')) {
      if (window.movieboxHandleBack()) {
        e.preventDefault();
        return;
      }
    }

    if (e.key === 'Enter' || e.key === ' ' || e.keyCode === 23) {
      const active = document.activeElement;
      if (
        active &&
        (active.classList.contains('media-card') ||
          active.classList.contains('cw-card') ||
          active.classList.contains('tv-card') ||
          active.classList.contains('stream-row') ||
          active.classList.contains('suggestion-item'))
      ) {
        e.preventDefault();
        active.click();
        return;
      }
    }

    const dir = keyMap[e.key];
    if (!dir) return;

    document.body.classList.add('tv-focus-active');
    const active = document.activeElement;
    if (shouldBypassInputArrow(active, e.key)) return;

    e.preventDefault();
    const root = getActiveScopeRoot();
    const candidates = getFocusableElements(root);
    if (!candidates.length) return;

    if (!active || active === document.body || !root.contains(active) || !isVisible(active)) {
      const first = document.querySelector('.nav-item.active') || candidates[0];
      focusElement(first);
      return;
    }

    let next = pickDirectional(active, dir, candidates);

    // Ergonomic sidebar <-> main panel crossover on TV D-Pad
    if (!next && root === document.body) {
      if (dir === 'left' && !active.closest('.sidebar')) {
        next = document.querySelector('.nav-item.active') || document.querySelector('.nav-item');
      } else if (dir === 'right' && active.closest('.sidebar')) {
        const mainArea = document.querySelector('.view.active') || document.querySelector('.topbar');
        const mainCandidates = getFocusableElements(mainArea);
        next = mainCandidates[0] || candidates.find((c) => !c.closest('.sidebar'));
      }
    }

    if (next) {
      focusElement(next);
    }
  });

  const observer = new MutationObserver(() => {
    refreshFocusables();
    const modal = document.getElementById('detailsModal');
    if (modal && !modal.classList.contains('hidden')) {
      const cur = document.activeElement;
      if (!cur || !modal.contains(cur)) {
        const modalBtns = getFocusableElements(modal);
        const preferred = document.getElementById('modalPlayBtn');
        if (preferred && isVisible(preferred) && !preferred.disabled) {
          focusElement(preferred);
        } else if (modalBtns.length > 0) {
          focusElement(modalBtns[0]);
        }
      }
    }
  });

  window.addEventListener('DOMContentLoaded', () => {
    enableTvMode(false);
    refreshFocusables();
    observer.observe(document.body, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
    if (detectTvMode()) {
      setTimeout(() => {
        const cur = document.activeElement;
        if (!cur || cur === document.body) {
          const heroBtn = document.getElementById('heroOpenBtn');
          focusElement(heroBtn || document.querySelector('.nav-item.active'));
        }
      }, 250);
    }
  });

  window.movieboxEnableTvMode = () => enableTvMode(true);
})();
