import { initQuireAgentBridge } from '@/ui';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App';

// Initialize @ui-sdk/react/agent BEFORE rendering so every Q* component registers automatically.
initQuireAgentBridge();

// Register offline PWA service worker on HTTPS static deployments (never on local native loopback).
if ('serviceWorker' in navigator && import.meta.env.PROD && window.location.protocol === 'https:') {
  window.addEventListener('load', () => {
    navigator.serviceWorker.register('/sw.js').catch(() => {});
  });
}

createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
