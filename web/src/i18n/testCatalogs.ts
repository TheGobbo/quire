import { createTranslator, type LocaleMessages, SUPPORTED_LOCALES } from './index';

const catalogs = import.meta.glob<{ default: LocaleMessages }>('./locales/*.json', { eager: true });

export const testCatalogs = SUPPORTED_LOCALES.map(({ code: locale }) => {
  const catalog = catalogs[`./locales/${locale}.json`];
  if (!catalog) throw new Error(`Missing Studio catalog for ${locale}`);
  const messages = locale === 'en' ? null : catalog.default;
  return { locale, messages, i18n: createTranslator(locale, messages) };
});
