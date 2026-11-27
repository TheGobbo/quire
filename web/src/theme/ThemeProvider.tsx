import React, { createContext, useCallback, useContext, useEffect, useMemo, useState } from 'react';

export type ThemePreference = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

interface ThemeContextValue {
  preference: ThemePreference;
  resolved: ResolvedTheme;
  setPreference: (pref: ThemePreference) => void;
  toggle: () => void;
  attachNativeThemeCss: (enabled: boolean, authToken?: string) => void;
  reloadNativeThemeCss: () => void;
}

const STORAGE_KEY = 'quire.theme';
const NATIVE_THEME_LINK_ID = 'quire-native-custom-theme';

const ThemeContext = createContext<ThemeContextValue | null>(null);

function readInitialPreference(): ThemePreference {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw === 'light' || raw === 'dark' || raw === 'system') {
      return raw;
    }
  } catch {
    // Ignore storage unavailability (private browsing / tests).
  }
  return 'system';
}

function getSystemTheme(): ResolvedTheme {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return 'light';
  }
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

export function ThemeProvider({ children }: { children: React.ReactNode }) {
  const [preference, setPreferenceState] = useState<ThemePreference>(readInitialPreference);
  const [systemTheme, setSystemTheme] = useState<ResolvedTheme>(getSystemTheme);
  const [nativeCssConfig, setNativeCssConfig] = useState<{
    enabled: boolean;
    authToken?: string;
    rev: number;
  }>({ enabled: false, rev: 0 });

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (e: MediaQueryListEvent) => setSystemTheme(e.matches ? 'dark' : 'light');
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  const resolved: ResolvedTheme = preference === 'system' ? systemTheme : preference;

  useEffect(() => {
    document.documentElement.dataset.theme = resolved;
  }, [resolved]);

  useEffect(() => {
    const existing = document.getElementById(NATIVE_THEME_LINK_ID);
    if (!nativeCssConfig.enabled) {
      existing?.remove();
      return;
    }
    if (nativeCssConfig.authToken) {
      let cancelled = false;
      fetch(`/api/theme.css?v=${nativeCssConfig.rev}`, {
        headers: { Authorization: `Bearer ${nativeCssConfig.authToken}` },
        cache: 'no-store',
      })
        .then(async (resp) => {
          if (cancelled) return;
          document.getElementById(NATIVE_THEME_LINK_ID)?.remove();
          if (resp.status !== 200) return;
          const css = await resp.text();
          if (cancelled || !css.trim()) return;
          const style = document.createElement('style');
          style.id = NATIVE_THEME_LINK_ID;
          style.textContent = css;
          document.head.appendChild(style);
        })
        .catch(() => {
          // Optional theme file unavailable.
        });
      return () => {
        cancelled = true;
      };
    }
    existing?.remove();
    const link = document.createElement('link');
    link.id = NATIVE_THEME_LINK_ID;
    link.rel = 'stylesheet';
    link.href = nativeCssConfig.rev > 0 ? `/api/theme.css?v=${nativeCssConfig.rev}` : '/api/theme.css';
    document.head.appendChild(link);
  }, [nativeCssConfig]);

  const setPreference = useCallback((pref: ThemePreference) => {
    setPreferenceState(pref);
    try {
      window.localStorage.setItem(STORAGE_KEY, pref);
    } catch {
      // Ignore storage errors.
    }
  }, []);

  const toggle = useCallback(() => {
    setPreference(resolved === 'dark' ? 'light' : 'dark');
  }, [resolved, setPreference]);

  const attachNativeThemeCss = useCallback((enabled: boolean, authToken?: string) => {
    setNativeCssConfig((prev) => ({ enabled, authToken, rev: prev.rev + 1 }));
  }, []);

  const reloadNativeThemeCss = useCallback(() => {
    setNativeCssConfig((prev) => ({ ...prev, enabled: true, rev: prev.rev + 1 }));
  }, []);

  const value = useMemo<ThemeContextValue>(
    () => ({ preference, resolved, setPreference, toggle, attachNativeThemeCss, reloadNativeThemeCss }),
    [preference, resolved, setPreference, toggle, attachNativeThemeCss, reloadNativeThemeCss],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error('useTheme must be used inside ThemeProvider');
  return ctx;
}
