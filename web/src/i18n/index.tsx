import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import enMessages from './locales/en.json';

export type MessageCatalog = typeof enMessages;
export type MessageKey = keyof MessageCatalog;

export interface LocaleMeta {
  code: string;
  label: string;
  dir: 'ltr' | 'rtl';
}

export const SUPPORTED_LOCALES: readonly LocaleMeta[] = [
  { code: 'en', label: 'English', dir: 'ltr' },
];

type LocaleLoader = () => Promise<{ default: Partial<MessageCatalog> }>;

const LOCALE_LOADERS: Record<string, LocaleLoader> = {
  en: async () => ({ default: enMessages }),
};

const STORAGE_KEY = 'quire.locale';

export type TemplateParams = Record<string, string | number>;

export function interpolate(template: string, params?: TemplateParams): string {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, key: string) => {
    if (Object.prototype.hasOwnProperty.call(params, key)) {
      return String(params[key]);
    }
    return match;
  });
}

// Building an Intl.NumberFormat costs far more than formatting with one, and long chapter lists
// format thousands of numbers per render: keep one formatter per locale and fraction setting.
const numberFormats = new Map<string, Intl.NumberFormat>();

function numberFormat(locale: string, maxFractionDigits: number): Intl.NumberFormat {
  const key = `${locale}|${maxFractionDigits}`;
  let fmt = numberFormats.get(key);
  if (!fmt) {
    fmt = new Intl.NumberFormat(locale, { maximumFractionDigits: maxFractionDigits });
    numberFormats.set(key, fmt);
  }
  return fmt;
}

export interface I18nContextValue {
  locale: string;
  dir: 'ltr' | 'rtl';
  locales: readonly LocaleMeta[];
  setLocale: (code: string) => Promise<void>;
  t: (key: MessageKey, params?: TemplateParams) => string;
  tp: (baseKey: string, count: number, params?: TemplateParams) => string;
  formatNumber: (value: number, maxFractionDigits?: number) => string;
  formatDate: (unixSeconds: number) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

function detectInitialLocale(): string {
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved && SUPPORTED_LOCALES.some((l) => l.code === saved)) {
      return saved;
    }
  } catch {
    // Ignore storage errors.
  }
  const nav = typeof navigator !== 'undefined' ? navigator.language?.split('-')[0] : 'en';
  if (nav && SUPPORTED_LOCALES.some((l) => l.code === nav)) {
    return nav;
  }
  return 'en';
}

const enPluralRules = new Intl.PluralRules('en');

/** Standalone English translator for non-React store defaults and unit tests. */
export const defaultTranslator: Pick<I18nContextValue, 't' | 'tp'> = {
  t(key, params) {
    return interpolate(enMessages[key] ?? key, params);
  },
  tp(baseKey, count, params) {
    const category = enPluralRules.select(count);
    const exactKey = `${baseKey}.${category}` as MessageKey;
    const fallbackKey = `${baseKey}.other` as MessageKey;
    const template = enMessages[exactKey] ?? enMessages[fallbackKey] ?? baseKey;
    return interpolate(template, { count, ...params });
  },
};

export function I18nProvider({ children }: { children: React.ReactNode }) {
  const [locale, setLocaleState] = useState<string>(detectInitialLocale);
  const [catalog, setCatalog] = useState<MessageCatalog>(enMessages);
  const loadSeqRef = useRef(0);

  const meta = useMemo(
    () => SUPPORTED_LOCALES.find((l) => l.code === locale) ?? SUPPORTED_LOCALES[0],
    [locale],
  );

  // Load any non-English saved/browser-detected catalog on mount.
  useEffect(() => {
    if (locale === 'en') return;
    const loader = LOCALE_LOADERS[locale];
    if (!loader) return;
    const seq = ++loadSeqRef.current;
    void loader()
      .then((mod) => {
        if (loadSeqRef.current === seq) {
          setCatalog({ ...enMessages, ...mod.default });
        }
      })
      .catch(() => {
        if (loadSeqRef.current === seq) {
          setCatalog(enMessages);
          setLocaleState('en');
        }
      });
    return () => {
      if (loadSeqRef.current === seq) {
        loadSeqRef.current += 1;
      }
    };
  }, [locale]);

  useEffect(() => {
    document.documentElement.lang = meta.code;
    document.documentElement.dir = meta.dir;
  }, [meta.code, meta.dir]);

  const setLocale = useCallback(async (code: string) => {
    const loader = LOCALE_LOADERS[code];
    if (!loader) return;
    const seq = ++loadSeqRef.current;
    try {
      const mod = await loader();
      if (loadSeqRef.current !== seq) return;
      setCatalog({ ...enMessages, ...mod.default });
      setLocaleState(code);
      try {
        window.localStorage.setItem(STORAGE_KEY, code);
      } catch {
        // Ignore storage errors.
      }
    } catch {
      // Keep the currently loaded catalog on failed chunk load.
    }
  }, []);

  const pluralRules = useMemo(() => new Intl.PluralRules(locale), [locale]);

  const t = useCallback(
    (key: MessageKey, params?: TemplateParams) => {
      const template = catalog[key] ?? enMessages[key] ?? key;
      return interpolate(template, params);
    },
    [catalog],
  );

  const tp = useCallback(
    (baseKey: string, count: number, params?: TemplateParams) => {
      const category = pluralRules.select(count);
      const exactKey = `${baseKey}.${category}` as MessageKey;
      const fallbackKey = `${baseKey}.other` as MessageKey;
      const template =
        catalog[exactKey] ?? catalog[fallbackKey] ?? enMessages[exactKey] ?? enMessages[fallbackKey] ?? baseKey;
      return interpolate(template, { count, ...params });
    },
    [catalog, pluralRules],
  );

  const formatNumber = useCallback(
    (value: number, maxFractionDigits = 1) => numberFormat(locale, maxFractionDigits).format(value),
    [locale],
  );

  const formatDate = useCallback(
    (unixSeconds: number) =>
      new Intl.DateTimeFormat(locale, {
        dateStyle: 'medium',
        timeStyle: 'short',
      }).format(new Date(unixSeconds * 1000)),
    [locale],
  );

  const value = useMemo<I18nContextValue>(
    () => ({
      locale,
      dir: meta.dir,
      locales: SUPPORTED_LOCALES,
      setLocale,
      t,
      tp,
      formatNumber,
      formatDate,
    }),
    [locale, meta.dir, setLocale, t, tp, formatNumber, formatDate],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error('useI18n must be used inside I18nProvider');
  return ctx;
}
