import { initQuireAgentBridge } from '@/ui';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';
import { preloadInitialLocale } from './i18n';

// Initialize @ui-sdk/react/agent BEFORE rendering so every Q* component registers automatically.
initQuireAgentBridge();

// Register offline PWA service worker on HTTPS static deployments (never on local native loopback).
if ('serviceWorker' in navigator && import.meta.env.PROD && window.location.protocol === 'https:') {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  });
}

// Resolve the locale and load its catalog first so the first paint is already translated.
void preloadInitialLocale().then(({ locale, messages }) => {
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <App initialLocale={locale} initialMessages={messages} />
    </React.StrictMode>,
  );
});
