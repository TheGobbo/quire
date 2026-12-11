import { initQuireAgentBridge } from '@/ui';
import '@/styles/fonts.css';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { I18nProvider, preloadInitialLocale } from '@/i18n';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { KitchenSinkApp } from './KitchenSinkApp';

// Register all Q* components and window.__quireAgent.auditLayout() before React mounts.
initQuireAgentBridge();

void preloadInitialLocale().then(({ locale, messages }) => {
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <I18nProvider initialLocale={locale} initialMessages={messages}>
        <ThemeProvider>
          <KitchenSinkApp />
        </ThemeProvider>
      </I18nProvider>
    </React.StrictMode>,
  );
});
