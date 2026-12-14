import { initQuireAgentBridge } from '@/ui';
import '@/styles/fonts.css';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { prefetchStudioClient } from './client/factory';
import { initPwaInstallMonitor } from './client/pwaInstall';
import { preloadInitialLocale } from './i18n';

// Initialize @ui-sdk/react/agent BEFORE rendering so every Q* component registers automatically.
initQuireAgentBridge();

// Capture `beforeinstallprompt` before async locale loading or navigation to `/download`.
initPwaInstallMonitor();

// Register offline PWA service worker on HTTPS static deployments (never on local native loopback).
if ('serviceWorker' in navigator && import.meta.env.PROD && window.location.protocol === 'https:') {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
    const pathname = window.location.pathname;
    if (pathname !== '/' && pathname !== '/index.html') {
      void navigator.serviceWorker.ready
        .then((reg) => {
          const warm = () => {
            reg.active?.postMessage({ type: 'QUIRE_WARM_STUDIO', locale: document.documentElement.lang });
          };
          if (typeof window.requestIdleCallback === 'function') {
            window.requestIdleCallback(warm, { timeout: 4000 });
          } else {
            window.setTimeout(warm, 2000);
          }
        })
        .catch(() => {});
    }
  });
}

// The polish variant switcher exists in development only; the branch is dead code in a build.
if (import.meta.env.DEV) {
  void import('./dev/polish/PolishPanel').then(({ mountPolishPanel }) => mountPolishPanel());
}

// Start runtime detection and WASM worker boot in parallel with locale chunk loading.
prefetchStudioClient();

// Resolve the locale and load its catalog first so the first paint is already translated.
void preloadInitialLocale().then(({ locale, messages }) => {
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App initialLocale={locale} initialMessages={messages} />
    </React.StrictMode>,
  );
});
