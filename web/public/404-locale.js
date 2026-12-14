/* Locale glue for the static 404 page. External file because `_headers` forbids inline scripts. */
/* global document, navigator, localStorage */
(() => {
  'use strict';
  const STORAGE_KEY = 'quire.locale'; // Shared with the Studio (src/i18n/index.tsx).

  const COPY = {
    en: {
      title: 'Page not found | Quire',
      themeAria: 'Switch light / dark theme',
      languageAria: 'Language',
      heading: 'This page isn\u2019t in the binding.',
      body: 'The link you followed doesn\u2019t exist on this site.',
      navAria: 'Recovery',
      studio: 'Open Studio \u2192',
      overview: 'Overview',
      overviewHref: '/',
      download: 'Download App',
    },
    'pt-BR': {
      title: 'P\u00e1gina n\u00e3o encontrada | Quire',
      themeAria: 'Alternar tema claro / escuro',
      languageAria: 'Idioma',
      heading: 'Esta p\u00e1gina n\u00e3o est\u00e1 na encaderna\u00e7\u00e3o.',
      body: 'O link que voc\u00ea seguiu n\u00e3o existe neste site.',
      navAria: 'Navega\u00e7\u00e3o de recupera\u00e7\u00e3o',
      studio: 'Abrir Studio \u2192',
      overview: 'Vis\u00e3o geral',
      overviewHref: '/pt-br/',
      download: 'Baixar aplicativo',
    },
    es: {
      title: 'P\u00e1gina no encontrada | Quire',
      themeAria: 'Cambiar tema claro / oscuro',
      languageAria: 'Idioma',
      heading: 'Esta p\u00e1gina no est\u00e1 en la encuadernaci\u00f3n.',
      body: 'El enlace que seguiste no existe en este sitio.',
      navAria: 'Navegaci\u00f3n de recuperaci\u00f3n',
      studio: 'Abrir Studio \u2192',
      overview: 'Resumen',
      overviewHref: '/es/',
      download: 'Descargar app',
    },
    fr: {
      title: 'Page introuvable | Quire',
      themeAria: 'Basculer th\u00e8me clair / sombre',
      languageAria: 'Langue',
      heading: 'Cette page ne figure pas dans la reliure.',
      body: 'Le lien que vous avez suivi n\u2019existe pas sur ce site.',
      navAria: 'Navigation de secours',
      studio: 'Ouvrir le Studio \u2192',
      overview: 'Pr\u00e9sentation',
      overviewHref: '/fr/',
      download: 'T\u00e9l\u00e9charger l\u2019application',
    },
    de: {
      title: 'Seite nicht gefunden | Quire',
      themeAria: 'Helles / dunkles Design wechseln',
      languageAria: 'Sprache',
      heading: 'Diese Seite fehlt in der Bindung.',
      body: 'Der ge\u00f6ffnete Link existiert auf dieser Website nicht.',
      navAria: 'Wiederherstellungsnavigation',
      studio: 'Studio \u00f6ffnen \u2192',
      overview: '\u00dcbersicht',
      overviewHref: '/de/',
      download: 'App herunterladen',
    },
  };

  const SUPPORTED = Object.keys(COPY);

  function matchLocale(candidates) {
    for (const raw of candidates) {
      if (typeof raw !== 'string') continue;
      const tag = raw.trim().replace(/_/g, '-').toLowerCase();
      if (!tag) continue;
      const primary = tag.split('-')[0];
      const match =
        SUPPORTED.find((code) => code.toLowerCase() === tag) ||
        SUPPORTED.find((code) => code.toLowerCase() === primary) ||
        SUPPORTED.find((code) => code.toLowerCase().split('-')[0] === primary);
      if (match) return match;
    }
    return 'en';
  }

  function readSaved() {
    try {
      return localStorage.getItem(STORAGE_KEY);
    } catch {
      return null;
    }
  }
  const saved = readSaved();
  const browser = navigator.languages?.length ? [...navigator.languages] : [navigator.language];
  const locale = matchLocale(saved ? [saved, ...browser] : browser);
  const copy = COPY[locale] || COPY.en;

  document.documentElement.lang = locale;
  document.title = copy.title;
  const heading = document.getElementById('err-heading');
  const body = document.getElementById('err-body');
  const nav = document.getElementById('err-nav');
  const studio = document.getElementById('err-studio');
  const overview = document.getElementById('err-overview');
  const download = document.getElementById('err-download');
  if (heading) heading.textContent = copy.heading;
  if (body) body.textContent = copy.body;
  if (nav) nav.setAttribute('aria-label', copy.navAria);
  if (studio) studio.textContent = copy.studio;
  if (overview) {
    overview.textContent = copy.overview;
    overview.setAttribute('href', copy.overviewHref);
  }
  if (download) download.textContent = copy.download;

  const themeLabel = document.querySelector('.masthead-cta label.theme');
  const themeInput = document.getElementById('theme');
  if (themeLabel) themeLabel.setAttribute('title', copy.themeAria);
  if (themeInput) themeInput.setAttribute('aria-label', copy.themeAria);

  const langSummary = document.querySelector('.lang-menu > summary');
  if (langSummary) {
    langSummary.setAttribute('title', copy.languageAria);
    langSummary.setAttribute('aria-label', copy.languageAria);
  }

  document.querySelectorAll('.lang-list a[data-locale]').forEach((link) => {
    if (link.getAttribute('data-locale') === locale) {
      link.setAttribute('aria-current', 'page');
    } else {
      link.removeAttribute('aria-current');
    }
  });
})();
