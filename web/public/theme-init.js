/* Pre-paint theme sync for landing pages and Studio (external for CSP script-src 'self'). */
/* global window, document, localStorage */
(() => {
  'use strict';
  const STORAGE_KEY = 'quire.theme';
  const ACCENT_KEY = 'quire.accent';
  const ACCENT_PRESETS = new Set(['garnet', 'indigo', 'mulberry', 'ochre', 'slate']);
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

  function readSavedAccent() {
    try {
      return localStorage.getItem(ACCENT_KEY);
    } catch {
      return null;
    }
  }

  function applyAccent() {
    const root = document.documentElement;
    const raw = readSavedAccent();
    const trimmed = typeof raw === 'string' ? raw.trim().toLowerCase() : '';
    const preset = trimmed === 'oxblood' ? 'garnet' : trimmed;
    if (ACCENT_PRESETS.has(preset)) {
      root.dataset.accent = preset;
      root.style.removeProperty('--q-accent-custom');
      return;
    }
    const custom = /^custom:(#[0-9a-f]{6})$/.exec(trimmed);
    if (custom) {
      root.dataset.accent = 'custom';
      root.style.setProperty('--q-accent-custom', custom[1]);
      return;
    }
    delete root.dataset.accent;
    root.style.removeProperty('--q-accent-custom');
  }

  function apply() {
    const theme = readSaved() ?? systemTheme();
    document.documentElement.dataset.theme = theme;
    applyAccent();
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
