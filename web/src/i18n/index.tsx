import React, { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState } from 'react';
import enMessages from './locales/en.json';

export type MessageCatalog = typeof enMessages;
export type MessageKey = keyof MessageCatalog;
export type LocaleMessages = Partial<MessageCatalog>;

export interface LocaleMeta {
  code: string;
  label: string;
  dir: 'ltr' | 'rtl';
  /** Path of this locale's static overview page; the Studio links back to it. */
  landingPath: string;
}

export const SUPPORTED_LOCALES: readonly LocaleMeta[] = [
  { code: 'en', label: 'English', dir: 'ltr', landingPath: '/' },
  { code: 'pt-BR', label: 'Português (Brasil)', dir: 'ltr', landingPath: '/pt-br/' },
  { code: 'es', label: 'Español', dir: 'ltr', landingPath: '/es/' },
  { code: 'fr', label: 'Français', dir: 'ltr', landingPath: '/fr/' },
  { code: 'de', label: 'Deutsch', dir: 'ltr', landingPath: '/de/' },
];

const DEFAULT_LOCALE = 'en';

type LocaleLoader = () => Promise<{ default: LocaleMessages }>;

/** Non-English catalogs load in their own chunks so only the active locale is parsed at startup. */
const LOCALE_LOADERS: Record<string, LocaleLoader> = {
  'pt-BR': () => import('./locales/pt-BR.json'),
  es: () => import('./locales/es.json'),
  fr: () => import('./locales/fr.json'),
  de: () => import('./locales/de.json'),
};

export const STORAGE_KEY = 'quire.locale';

export type TemplateParams = Record<string, string | number>;
export type Translate = (key: MessageKey, params?: TemplateParams) => string;

/** Replaces `{name}` with `params.name`. Without params, or for a missing param, the braces stay. */
export function interpolate(template: string, params?: TemplateParams): string {
  if (!params) return template;
  return template.replace(/\{([a-zA-Z0-9_]+)\}/g, (match, key: string) => {
    if (Object.prototype.hasOwnProperty.call(params, key)) {
      return String(params[key]);
    }
    return match;
  });
}

// ---------------------------------------------------------------------------------------------
// Locale resolution
// ---------------------------------------------------------------------------------------------

function normalizeTag(raw: string): string {
  return raw.trim().replace(/_/g, '-').toLowerCase();
}

/**
 * Returns the supported locale code for the first candidate that matches, or null. Candidates are
 * tried in order, so a browser's preference list keeps its priority: each candidate tries an exact
 * match, then its primary language subtag (`en-US` → `en`, `pt-PT` → `pt-BR`) before the next one.
 */
export function matchLocale(
  candidates: readonly string[],
  supported: readonly LocaleMeta[] = SUPPORTED_LOCALES,
): string | null {
  for (const raw of candidates) {
    if (typeof raw !== 'string') continue;
    const tag = normalizeTag(raw);
    if (!tag) continue;
    const exact = supported.find((l) => l.code.toLowerCase() === tag);
    if (exact) return exact.code;
    const primary = tag.split('-')[0];
    const barePrimary = supported.find((l) => l.code.toLowerCase() === primary);
    if (barePrimary) return barePrimary.code;
    const samePrimary = supported.find((l) => l.code.toLowerCase().split('-')[0] === primary);
    if (samePrimary) return samePrimary.code;
  }
  return null;
}

/** Like {@link matchLocale}, but falls back to English when nothing matches. */
export function resolveLocale(
  candidates: readonly string[],
  supported: readonly LocaleMeta[] = SUPPORTED_LOCALES,
): string {
  return matchLocale(candidates, supported) ?? DEFAULT_LOCALE;
}

function localeMeta(code: string): LocaleMeta {
  return SUPPORTED_LOCALES.find((l) => l.code === code) ?? SUPPORTED_LOCALES[0];
}

/** Overview page for a locale; unknown locales get the English page. */
export function landingHrefFor(locale: string): string {
  return localeMeta(matchLocale([locale]) ?? DEFAULT_LOCALE).landingPath;
}

function browserLanguages(): readonly string[] {
  if (typeof navigator === 'undefined') return [];
  if (Array.isArray(navigator.languages) && navigator.languages.length > 0) {
    return navigator.languages;
  }
  return navigator.language ? [navigator.language] : [];
}

/** Saved choice first (when it is still supported), then the browser's language list. */
export function detectInitialLocale(supported: readonly LocaleMeta[] = SUPPORTED_LOCALES): string {
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved && saved.trim()) {
      const match = matchLocale([saved], supported);
      if (match) return match;
    }
  } catch {
    // Storage can be blocked (private mode, sandboxed iframes); use the browser languages.
  }
  return resolveLocale(browserLanguages(), supported);
}

function applyDocumentLocale(meta: LocaleMeta): void {
  if (typeof document === 'undefined') return;
  document.documentElement.lang = meta.code;
  document.documentElement.dir = meta.dir;
}

/**
 * Detects the locale and loads its catalog before React mounts, so the first paint is already
 * translated. English resolves without fetching anything.
 */
export async function preloadInitialLocale(): Promise<{
  locale: string;
  messages: LocaleMessages | null;
}> {
  const locale = detectInitialLocale();
  applyDocumentLocale(localeMeta(locale));
  const loader = LOCALE_LOADERS[locale];
  if (locale === DEFAULT_LOCALE || !loader) {
    return { locale: DEFAULT_LOCALE, messages: null };
  }
  try {
    const mod = await loader();
    return { locale, messages: mod.default };
  } catch {
    applyDocumentLocale(localeMeta(DEFAULT_LOCALE));
    return { locale: DEFAULT_LOCALE, messages: null };
  }
}

// ---------------------------------------------------------------------------------------------
// Translation
// ---------------------------------------------------------------------------------------------

const pluralRulesCache = new Map<string, Intl.PluralRules>();

function pluralRules(locale: string): Intl.PluralRules {
  let rules = pluralRulesCache.get(locale);
  if (!rules) {
    rules = new Intl.PluralRules(locale);
    pluralRulesCache.set(locale, rules);
  }
  return rules;
}

/**
 * CLDR plural category for `count`, with one correction: CLDR puts 0 in `one` for Portuguese,
 * which reads as "0 folha". Brazilian usage is "0 folhas", so 0 maps to `other` there.
 */
/** The locale's page reference around joined page runs: `p. 5`, `pp. 2–4, 7`, `S. 5`. */
export function pageRefFormatter(t: Translate): (runs: string, plural: boolean) => string {
  return (runs, plural) =>
    plural ? t('canvas.pageRange', { pages: runs }) : t('canvas.pageNum', { page: runs });
}

export function pluralCategory(locale: string, count: number): Intl.LDMLPluralRule {
  if (count === 0 && /^pt(?:-|$)/i.test(locale)) return 'other';
  return pluralRules(locale).select(count);
}

/**
 * Builds `t` / `tp` for one locale. Lookup goes active catalog → English → key, so a key missing
 * from a translation shows English rather than a raw key.
 */
export function createTranslator(
  locale: string,
  localeMessages: LocaleMessages | null,
): Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'> {
  const lookup = (key: string): string | undefined =>
    localeMessages?.[key as MessageKey] ?? enMessages[key as MessageKey];

  const t: Translate = (key, params) => interpolate(lookup(key) ?? key, params);

  const tp = (baseKey: string, count: number, params?: TemplateParams) => {
    const allParams = { count, ...params };
    if (count === 0) {
      const zeroKey = `${baseKey}.zero` as MessageKey;
      const zero = localeMessages ? localeMessages[zeroKey] : enMessages[zeroKey];
      if (zero !== undefined) return interpolate(zero, allParams);
    }
    const exactKey = `${baseKey}.${pluralCategory(locale, count)}` as MessageKey;
    const fallbackKey = `${baseKey}.other` as MessageKey;
    // The active locale's `.other` wins over English's exact category, so a CLDR category the
    // translation does not define (e.g. `many`) never drops back to English text.
    const template =
      localeMessages?.[exactKey] ??
      localeMessages?.[fallbackKey] ??
      enMessages[exactKey] ??
      enMessages[fallbackKey] ??
      baseKey;
    return interpolate(template, allParams);
  };

  const formatNumber = (
    value: number,
    maxFractionDigits = 1,
    minFractionDigits?: number,
  ): string => numberFormat(locale, maxFractionDigits, minFractionDigits).format(value);

  return { t, tp, formatNumber };
}

// Building Intl formatters costs far more than formatting with one, and long chapter lists
// format thousands of values per render: keep one formatter per locale and setting.
const numberFormats = new Map<string, Intl.NumberFormat>();
const dateFormats = new Map<string, Intl.DateTimeFormat>();

export function numberFormat(
  locale: string,
  maxFractionDigits: number,
  minFractionDigits?: number,
): Intl.NumberFormat {
  const min =
    minFractionDigits !== undefined ? Math.min(minFractionDigits, maxFractionDigits) : undefined;
  const key = `${locale}|${maxFractionDigits}|${min ?? ''}`;
  let fmt = numberFormats.get(key);
  if (!fmt) {
    fmt = new Intl.NumberFormat(locale, {
      maximumFractionDigits: maxFractionDigits,
      ...(min !== undefined ? { minimumFractionDigits: min } : {}),
    });
    numberFormats.set(key, fmt);
  }
  return fmt;
}

export function dateFormat(locale: string): Intl.DateTimeFormat {
  let fmt = dateFormats.get(locale);
  if (!fmt) {
    fmt = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' });
    dateFormats.set(locale, fmt);
  }
  return fmt;
}

const relativeFormats = new Map<string, Intl.RelativeTimeFormat>();

function relativeFormat(locale: string): Intl.RelativeTimeFormat {
  let fmt = relativeFormats.get(locale);
  if (!fmt) {
    fmt = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' });
    relativeFormats.set(locale, fmt);
  }
  return fmt;
}

const AGE_STEPS: ReadonlyArray<readonly [Intl.RelativeTimeFormatUnit, number]> = [
  ['minute', 60],
  ['hour', 3600],
  ['day', 86_400],
  ['week', 604_800],
  ['month', 2_592_000],
  ['year', 31_536_000],
];

/**
 * How long ago `unixSeconds` was, in the largest whole unit ("yesterday", "3 days ago"). Under a
 * minute, and any future time, reads as "now". Returns '' for a non-finite input.
 */
export function formatRelativeAge(locale: string, unixSeconds: number, nowMs: number): string {
  if (typeof unixSeconds !== 'number' || !Number.isFinite(unixSeconds)) return '';
  const elapsed = Math.max(0, Math.floor(nowMs / 1000 - unixSeconds));
  const fmt = relativeFormat(locale);
  let chosen: readonly [Intl.RelativeTimeFormatUnit, number] | null = null;
  for (const step of AGE_STEPS) {
    if (elapsed >= step[1]) chosen = step;
  }
  if (!chosen) return fmt.format(0, 'second');
  return fmt.format(-Math.floor(elapsed / chosen[1]), chosen[0]);
}

export interface I18nContextValue {
  locale: string;
  dir: 'ltr' | 'rtl';
  locales: readonly LocaleMeta[];
  setLocale: (code: string) => Promise<void>;
  t: Translate;
  tp: (baseKey: string, count: number, params?: TemplateParams) => string;
  formatNumber: (value: number, maxFractionDigits?: number, minFractionDigits?: number) => string;
  formatDate: (unixSeconds: number) => string;
  /** Relative time since `unixSeconds` ("3 days ago"); '' for an invalid input. */
  formatAge: (unixSeconds: number) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

/** Standalone English translator for non-React store defaults and unit tests. */
export const defaultTranslator: Pick<I18nContextValue, 't' | 'tp' | 'formatNumber'> =
  createTranslator(DEFAULT_LOCALE, null);

interface CatalogState {
  locale: string;
  messages: LocaleMessages | null;
}

export function I18nProvider({
  children,
  initialLocale,
  initialMessages,
}: {
  children: React.ReactNode;
  /** Locale already resolved by {@link preloadInitialLocale}; detected on mount when omitted. */
  initialLocale?: string;
  /** Catalog already loaded for `initialLocale`; skips the mount-time fetch. */
  initialMessages?: LocaleMessages | null;
}) {
  // Locale and catalog change together, so a render never pairs one locale with another's text.
  const [state, setState] = useState<CatalogState>(() => {
    const locale = matchLocale([initialLocale ?? detectInitialLocale()]) ?? DEFAULT_LOCALE;
    if (locale === DEFAULT_LOCALE || !LOCALE_LOADERS[locale]) {
      return { locale: DEFAULT_LOCALE, messages: null };
    }
    const preloaded = initialLocale !== undefined && initialMessages ? initialMessages : null;
    return { locale, messages: preloaded };
  });
  const { locale, messages } = state;
  const loadSeqRef = useRef(0);
  const meta = localeMeta(locale);

  // Load a non-English catalog that was detected here rather than preloaded by main.tsx.
  const needsMountLoad = locale !== DEFAULT_LOCALE && messages === null;
  useEffect(() => {
    if (!needsMountLoad) return;
    const seq = ++loadSeqRef.current;
    void LOCALE_LOADERS[locale]()
      .then((mod) => {
        if (loadSeqRef.current === seq) setState({ locale, messages: mod.default });
      })
      .catch(() => {
        if (loadSeqRef.current === seq) setState({ locale: DEFAULT_LOCALE, messages: null });
      });
    return () => {
      if (loadSeqRef.current === seq) loadSeqRef.current += 1;
    };
  }, [locale, needsMountLoad]);

  useEffect(() => {
    applyDocumentLocale(meta);
  }, [meta]);

  const setLocale = useCallback(async (code: string) => {
    const target = matchLocale([code]);
    if (!target) return;
    const seq = ++loadSeqRef.current;
    let next: LocaleMessages | null = null;
    if (target !== DEFAULT_LOCALE) {
      const loader = LOCALE_LOADERS[target];
      if (!loader) return;
      try {
        next = (await loader()).default;
      } catch {
        // Keep the current catalog when the chunk fails to load.
        return;
      }
    }
    if (loadSeqRef.current !== seq) return;
    setState({ locale: target, messages: next });
    try {
      window.localStorage.setItem(STORAGE_KEY, target);
    } catch {
      // Ignore storage errors.
    }
  }, []);

  const { t, tp } = useMemo(() => createTranslator(locale, messages), [locale, messages]);

  const formatNumber = useCallback(
    (value: number, maxFractionDigits = 1, minFractionDigits?: number) => {
      const normalized = Object.is(value, -0) || Math.abs(value) < 1e-12 ? 0 : value;
      return numberFormat(locale, maxFractionDigits, minFractionDigits).format(normalized);
    },
    [locale],
  );

  const formatDate = useCallback(
    (unixSeconds: number) => {
      if (typeof unixSeconds !== 'number' || !Number.isFinite(unixSeconds)) {
        return '';
      }
      const date = new Date(unixSeconds * 1000);
      if (Number.isNaN(date.getTime())) {
        return '';
      }
      return dateFormat(locale).format(date);
    },
    [locale],
  );

  const formatAge = useCallback(
    (unixSeconds: number) => formatRelativeAge(locale, unixSeconds, Date.now()),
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
      formatAge,
    }),
    [locale, meta.dir, setLocale, t, tp, formatNumber, formatDate, formatAge],
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) throw new Error('useI18n must be used inside I18nProvider');
  return ctx;
}
