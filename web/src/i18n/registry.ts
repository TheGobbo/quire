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
