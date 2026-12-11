import type { MessageKey } from '@/i18n';

export type AccentPresetId = 'garnet' | 'forest' | 'indigo' | 'mulberry' | 'ochre' | 'slate';
export type AccentPreference = AccentPresetId | `custom:#${string}`;

export const DEFAULT_ACCENT: AccentPresetId = 'garnet';
export const ACCENT_STORAGE_KEY = 'quire.accent';

export interface AccentPreset {
  id: AccentPresetId;
  labelKey: MessageKey;
  /** Light-mode ink/icon seed (`--q-accent` in `tokens.css`). */
  light: string;
  /** Light-mode filled-control seed (`--q-accent-fill` in `tokens.css`). */
  lightFill: string;
  /** Dark-mode ink/icon seed (`--q-accent` in `tokens.css`). */
  dark: string;
  /** Dark-mode filled-control seed (`--q-accent-fill` in `tokens.css`). */
  darkFill: string;
}

/**
 * Curated bookcloth accent presets. Seed values mirror `web/src/styles/tokens.css` so every
 * swatch and contrast test shares one source of truth.
 */
export const ACCENT_PRESETS: readonly AccentPreset[] = [
  { id: 'garnet', labelKey: 'settings.accentGarnet', light: '#83291d', lightFill: '#83291d', dark: '#f6a27e', darkFill: '#ad4129' },
  { id: 'forest', labelKey: 'settings.accentForest', light: '#20533d', lightFill: '#20533d', dark: '#72cba1', darkFill: '#26664b' },
  { id: 'indigo', labelKey: 'settings.accentIndigo', light: '#284d7a', lightFill: '#284d7a', dark: '#84b6ee', darkFill: '#2f578a' },
  { id: 'mulberry', labelKey: 'settings.accentMulberry', light: '#742d5a', lightFill: '#742d5a', dark: '#e799cc', darkFill: '#843667' },
  { id: 'ochre', labelKey: 'settings.accentOchre', light: '#74420d', lightFill: '#74420d', dark: '#eab36a', darkFill: '#844c11' },
  { id: 'slate', labelKey: 'settings.accentSlate', light: '#354f62', lightFill: '#354f62', dark: '#96bcd4', darkFill: '#406075' },
];

const PRESET_IDS = new Set<string>(ACCENT_PRESETS.map((p) => p.id));
const HEX6_RE = /^#[0-9a-f]{6}$/i;

export function isAccentPresetId(value: string): value is AccentPresetId {
  return PRESET_IDS.has(value);
}

/** Parses and validates a persisted `quire.accent` value, falling back safely to Garnet. */
export function parseAccentPreference(raw: string | null | undefined): AccentPreference {
  if (typeof raw !== 'string') return DEFAULT_ACCENT;
  const trimmed = raw.trim().toLowerCase();
  // Legacy preference persisted before the default preset was renamed from oxblood to garnet.
  if (trimmed === 'oxblood') return 'garnet';
  if (isAccentPresetId(trimmed)) return trimmed;
  if (trimmed.startsWith('custom:')) {
    const hex = trimmed.slice('custom:'.length);
    if (HEX6_RE.test(hex)) return `custom:${hex}` as AccentPreference;
  }
  return DEFAULT_ACCENT;
}

export function serializeAccentPreference(pref: AccentPreference): string {
  return parseAccentPreference(pref);
}

export function customAccentHex(pref: AccentPreference): string | null {
  if (!pref.startsWith('custom:')) return null;
  const hex = pref.slice('custom:'.length).toLowerCase();
  return HEX6_RE.test(hex) ? hex : null;
}

export function makeCustomAccent(hex: string): AccentPreference {
  const normalized = hex.trim().toLowerCase();
  return HEX6_RE.test(normalized) ? (`custom:${normalized}` as AccentPreference) : DEFAULT_ACCENT;
}
