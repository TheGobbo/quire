/* Locale glue for the static landing pages. It loads synchronously in <head>, after the hreflang
   alternates it reads its routes from, so a redirect happens before first paint. It is an
   external file because the CSP in `_headers` forbids inline scripts. Every page works without
   it: the language menu is a native <details> of plain links. */
/* global window, document, navigator, localStorage, URL */
(() => {
  'use strict';
  const STORAGE_KEY = 'quire.locale'; // Shared with the Studio (src/i18n/index.tsx).

  // Locale code -> landing pathname, such as { en: '/', 'pt-BR': '/pt-br/' }.
  const routes = {};
  for (const link of document.querySelectorAll('link[rel="alternate"][hreflang]')) {
    const code = link.getAttribute('hreflang');
    if (code !== 'x-default') routes[code] = new URL(link.href).pathname;
  }
  const codes = Object.keys(routes);

  /* The first candidate that matches wins: its exact tag, then its primary subtag (a bare code
     before a regional one). The Studio's matchLocale follows the same rule. */
  function matchLocale(candidates, supported) {
    for (const raw of candidates) {
      if (typeof raw !== 'string') continue;
      const tag = raw.trim().replace(/_/g, '-').toLowerCase();
      if (!tag) continue;
      const primary = tag.split('-')[0];
      const match =
        supported.find((code) => code.toLowerCase() === tag) ||
        supported.find((code) => code.toLowerCase() === primary) ||
        supported.find((code) => code.toLowerCase().split('-')[0] === primary);
      if (match) return match;
    }
    return null;
  }

  function readSaved() {
    try {
      return localStorage.getItem(STORAGE_KEY);
    } catch {
      return null; // Storage can be blocked (private mode).
    }
  }
  function save(code) {
    try {
      localStorage.setItem(STORAGE_KEY, code);
    } catch {
      // The link still navigates.
    }
  }

  // Only the root page redirects. A saved choice wins over the browser languages; a saved choice
  // with no landing page of its own stays here. Localized pages never redirect.
  const { pathname, search, hash } = window.location;
  if (pathname === '/' || pathname === '/index.html') {
    const saved = readSaved();
    const browser = navigator.languages?.length ? navigator.languages : [navigator.language];
    const wanted = matchLocale(saved ? [saved] : browser, codes);
    if (wanted && routes[wanted] !== '/') window.location.replace(routes[wanted] + search + hash);
  }

  // A language link saves that language. A Studio or Download link saves the language of this
  // page, so the Studio opens in the language of the page it was launched from.
  function onActivate(event) {
    if (event.button > 1) return;
    const link = event.target.closest?.('a[href]');
    if (link?.dataset.locale) {
      save(link.dataset.locale);
    } else if (link && /^\/(studio|download)(?=[/?#]|$)/.test(link.getAttribute('href'))) {
      const pageLocale = document.documentElement.lang;
      if (codes.includes(pageLocale)) save(pageLocale);
    }
    for (const menu of document.querySelectorAll('details.lang-menu[open]')) {
      if (link?.dataset.locale || !menu.contains(event.target)) menu.open = false;
    }
  }
  document.addEventListener('click', onActivate);
  document.addEventListener('auxclick', onActivate);

  document.addEventListener('keydown', (event) => {
    if (event.key !== 'Escape') return;
    for (const menu of document.querySelectorAll('details.lang-menu[open]')) {
      const hadFocus = menu.contains(document.activeElement);
      menu.open = false;
      if (hadFocus) menu.querySelector('summary').focus();
    }
  });
})();
