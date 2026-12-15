import { SUPPORTED_LOCALES } from '../i18n/registry';

// Only named fixtures go into links. Live edits stay in the demo.
export const sampleText = {
  compound: 'Farbabstimmungsprofil',
  phrase: 'Page registration settings',
  short: 'P',
  token: 'Druckbogenzusammenstellungsübersicht',
};

export interface KitchenCase {
  sample: 'commands' | 'ribbon' | 'notices';
  locale: string;
  width?: number;
  size?: number;
  count?: number;
  text?: keyof typeof sampleText | 'expanded';
  dir?: 'rtl';
}

// Constrain the available space inside the sample frame, without changing the viewport.
export function toolbarStyle(width?: number) {
  return width ? { maxWidth: width, boxSizing: 'content-box' as const } : undefined;
}

export function kitchenPath(example: KitchenCase) {
  const query = new URLSearchParams({ locale: example.locale });
  for (const key of ['width', 'size', 'count', 'text', 'dir'] as const) {
    if (example[key] !== undefined) query.set(key, String(example[key]));
  }
  return `/kitchen-sink?${query}#${example.sample}`;
}

export function readKitchenCase({ hash, search }: Location): KitchenCase | undefined {
  const sample = hash.slice(1);
  if (sample !== 'commands' && sample !== 'ribbon' && sample !== 'notices') return;
  const query = new URLSearchParams(search);
  const locale = SUPPORTED_LOCALES.find(({ code }) => code === query.get('locale'))?.code;
  if (!locale) return;

  const positive = (key: string) => {
    const value = Number(query.get(key));
    return Number.isFinite(value) && value > 0 ? value : undefined;
  };
  const example: KitchenCase = { sample, locale, size: positive('size') };
  const text = query.get('text');
  if (sample !== 'notices') example.width = positive('width');
  if (sample === 'commands') {
    if (query.get('dir') === 'rtl') example.dir = 'rtl';
    if (text && (text === 'expanded' || Object.hasOwn(sampleText, text))) {
      example.text = text as KitchenCase['text'];
    }
  } else if (sample === 'notices') {
    const count = query.get('count');
    if (count && /^\d+$/.test(count) && Number.isSafeInteger(+count)) example.count = +count;
    if (text === 'token') example.text = text;
  }
  return example;
}
