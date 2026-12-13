import { initQuireAgentBridge } from '@/ui';
import '@/styles/fonts.css';
import '@/styles/tokens.css';
import '@/styles/global.css';
import React from 'react';
import { createRoot } from 'react-dom/client';
import { I18nProvider, preloadInitialLocale } from '@/i18n';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { PolishFrame } from './PolishFrame';
import { PolishPage } from './PolishPage';

initQuireAgentBridge();

// The page is a shell of iframes. Tokens are scoped to `:root`, so Light and Dark can only sit
// side by side as separate documents: each frame is this same file with `?frame=<topic>`.
const isFrame = new URLSearchParams(window.location.search).has('frame');

void preloadInitialLocale().then(({ locale, messages }) => {
  createRoot(document.getElementById('root')!).render(
    <React.StrictMode>
      <I18nProvider initialLocale={locale} initialMessages={messages}>
        <ThemeProvider>{isFrame ? <PolishFrame /> : <PolishPage />}</ThemeProvider>
      </I18nProvider>
    </React.StrictMode>,
  );
});
