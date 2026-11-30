/* Pre-paint theme sync for landing pages and Studio (external for CSP script-src 'self'). */
/* global window, document, localStorage */
(() => {
  'use strict';
  const STORAGE_KEY = 'quire.theme';
  const media = window.matchMedia('(prefers-color-scheme: dark)');

  const systemTheme = () => (media.matches ? 'dark' : 'light');

  function readSaved() {
    try {
      const saved = localStorage.getItem(STORAGE_KEY);
      return saved === 'light' || saved === 'dark' ? saved : null;
    } catch {
      return null;
    }
  }

  function apply() {
    const theme = readSaved() ?? systemTheme();
    document.documentElement.dataset.theme = theme;
    const checkbox = document.getElementById('theme');
    if (checkbox) checkbox.checked = theme !== systemTheme();
  }

  apply();
  media.addEventListener('change', apply);
  window.addEventListener('pageshow', (event) => {
    if (event.persisted) apply();
  });
  document.addEventListener('DOMContentLoaded', () => {
    const checkbox = document.getElementById('theme');
    if (!checkbox) return;
    apply();
    checkbox.addEventListener('change', () => {
      const system = systemTheme();
      const theme = checkbox.checked ? (system === 'dark' ? 'light' : 'dark') : system;
      document.documentElement.dataset.theme = theme;
      try {
        localStorage.setItem(STORAGE_KEY, theme);
      } catch {
        // Ignore storage errors in restricted contexts.
      }
    });
  });
})();
