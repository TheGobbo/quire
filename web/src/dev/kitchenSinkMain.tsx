import { initQuireAgentBridge } from '@/ui';
import '@/styles/fonts.css';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { I18nProvider, preloadInitialLocale } from '@/i18n';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { readKitchenCase } from './kitchenCase';
import { KitchenSinkApp } from './KitchenSinkApp';

// Register all Q* components and window.__quireAgent.auditLayout() before React mounts.
initQuireAgentBridge();

const replay = readKitchenCase(location);
if (replay?.size) document.documentElement.style.fontSize = `${replay.size}px`;

async function mount() {
  const { locale, messages } = replay
    ? { locale: replay.locale, messages: null }
    : await preloadInitialLocale();
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <I18nProvider initialLocale={locale} initialMessages={messages}>
        <ThemeProvider>
          <KitchenSinkApp replay={replay} />
        </ThemeProvider>
      </I18nProvider>
    </React.StrictMode>,
  );
}

void mount();
