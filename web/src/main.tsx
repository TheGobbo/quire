import { initQuireAgentBridge } from '@/ui';
import '@/styles/fonts.css';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { prefetchStudioClient } from './client/factory';
import { initPwaInstallMonitor } from './client/pwaInstall';
import { warmStudioCache } from './client/studioCache';
import { preloadInitialLocale } from './i18n';
import { isDownloadPathname } from './state/store/helpers';

// Initialize @ui-sdk/react/agent BEFORE rendering so every Q* component registers automatically.
initQuireAgentBridge();

// Capture `beforeinstallprompt` before async locale loading or navigation to `/download`.
initPwaInstallMonitor();

// Direct download visits can still switch to Studio in this tab or install it for offline use.
let onStudioOpen: (() => void) | undefined;
const studioOpened = isDownloadPathname(window.location.pathname)
  ? new Promise<void>((resolve) => {
      onStudioOpen = resolve;
      window.addEventListener('appinstalled', () => resolve(), { once: true });
    })
  : undefined;

// Register offline PWA service worker on HTTPS static deployments (never on local native loopback).
if ('serviceWorker' in navigator && import.meta.env.PROD && window.location.protocol === 'https:') {
  window.addEventListener('load', () => {
    const workers = navigator.serviceWorker;
    void workers.register('/sw.js')
      .then((registration) => warmStudioCache(workers, registration, studioOpened))
      .catch(() => {});
  });
}

// The polish variant switcher exists in development only; the branch is dead code in a build.
if (import.meta.env.DEV) {
  void import('./dev/polish/PolishPanel').then(({ mountPolishPanel }) => mountPolishPanel());
}

// Start runtime detection and WASM worker boot in parallel with locale chunk loading.
prefetchStudioClient(studioOpened);

// Resolve the locale and load its catalog first so the first paint is already translated.
void preloadInitialLocale().then(({ locale, messages }) => {
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App initialLocale={locale} initialMessages={messages} onStudioOpen={onStudioOpen} />
    </React.StrictMode>,
  );
});
