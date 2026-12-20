import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
} from 'react';
import { brandFaviconDataUrl, cssColorToHex } from '@/ui/brandMarkSvg';
import {
  ACCENT_STORAGE_KEY,
  type AccentPreference,
  customAccentHex,
  DEFAULT_ACCENT,
  parseAccentPreference,
  serializeAccentPreference,
} from './accents';

export type ThemePreference = 'light' | 'dark' | 'system';
export type ResolvedTheme = 'light' | 'dark';

interface ThemeContextValue {
  preference: ThemePreference;
  resolved: ResolvedTheme;
  setPreference: (pref: ThemePreference) => void;
  toggle: () => void;
  accent: AccentPreference;
  setAccent: (accent: AccentPreference) => void;
  attachNativeThemeCss: (enabled: boolean) => void;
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

function readInitialAccent(): AccentPreference {
  try {
    return parseAccentPreference(window.localStorage.getItem(ACCENT_STORAGE_KEY));
  } catch {
    return DEFAULT_ACCENT;
  }
}

function getSystemTheme(): ResolvedTheme {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return 'light';
  }
  return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
}

function syncBrandFavicon(): void {
  const icon = document.querySelector<HTMLLinkElement>('link[rel="icon"][type="image/svg+xml"]');
  if (!icon) return;
  const probe = document.createElement('span');
  probe.hidden = true;
  probe.style.color = 'var(--q-accent-fill)';
  document.body.appendChild(probe);
  const fill = cssColorToHex(getComputedStyle(probe).color);
  probe.remove();
  if (!fill) return;
  const href = brandFaviconDataUrl(fill);
  if (icon.getAttribute('href') !== href) icon.setAttribute('href', href);
}

export function ThemeProvider({ children }: { children: React.ReactNode }) {
  const [preference, setPreferenceState] = useState<ThemePreference>(readInitialPreference);
  const [systemTheme, setSystemTheme] = useState<ResolvedTheme>(getSystemTheme);
  const [accent, setAccentState] = useState<AccentPreference>(readInitialAccent);
  const [nativeCssConfig, setNativeCssConfig] = useState<{
    enabled: boolean;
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

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = resolved;
  }, [resolved]);

  // Apply accent via `data-accent` and `--q-accent-custom` only; never set `--q-accent` inline so
  // Local Native `theme.css` appended to `<head>` always wins over defaults and presets.
  useLayoutEffect(() => {
    const root = document.documentElement;
    if (accent === DEFAULT_ACCENT) {
      delete root.dataset.accent;
      root.style.removeProperty('--q-accent-custom');
      return;
    }
    const hex = customAccentHex(accent);
    if (hex) {
      root.dataset.accent = 'custom';
      root.style.setProperty('--q-accent-custom', hex);
    } else {
      root.dataset.accent = accent;
      root.style.removeProperty('--q-accent-custom');
    }
  }, [accent]);

  // The favicon tile follows the live accent fill. A data URL cannot read CSS variables, so the
  // fill is resolved here and the tab icon changes only when the colour does.
  useEffect(() => {
    syncBrandFavicon();
  }, [accent, resolved]);

  useEffect(() => {
    const existing = document.getElementById(NATIVE_THEME_LINK_ID);
    if (!nativeCssConfig.enabled) {
      existing?.remove();
      syncBrandFavicon();
      return;
    }
    existing?.remove();
    const link = document.createElement('link');
    link.id = NATIVE_THEME_LINK_ID;
    link.rel = 'stylesheet';
    link.href = nativeCssConfig.rev > 0 ? `/api/theme.css?v=${nativeCssConfig.rev}` : '/api/theme.css';
    link.addEventListener('load', syncBrandFavicon);
    document.head.appendChild(link);
    return () => {
      link.removeEventListener('load', syncBrandFavicon);
    };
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

  const setAccent = useCallback((next: AccentPreference) => {
    const normalized = parseAccentPreference(next);
    setAccentState(normalized);
    try {
      window.localStorage.setItem(ACCENT_STORAGE_KEY, serializeAccentPreference(normalized));
    } catch {
      // Ignore storage errors.
    }
  }, []);

  const attachNativeThemeCss = useCallback((enabled: boolean) => {
    setNativeCssConfig((prev) => ({ enabled, rev: prev.rev + 1 }));
  }, []);

  const reloadNativeThemeCss = useCallback(() => {
    setNativeCssConfig((prev) => ({ ...prev, enabled: true, rev: prev.rev + 1 }));
  }, []);

  const value = useMemo<ThemeContextValue>(
    () => ({
      preference,
      resolved,
      setPreference,
      toggle,
      accent,
      setAccent,
      attachNativeThemeCss,
      reloadNativeThemeCss,
    }),
    [preference, resolved, setPreference, toggle, accent, setAccent, attachNativeThemeCss, reloadNativeThemeCss],
  );

  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) throw new Error('useTheme must be used inside ThemeProvider');
  return ctx;
}
