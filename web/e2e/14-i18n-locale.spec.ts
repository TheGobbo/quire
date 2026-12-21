import { readFileSync } from 'node:fs';
import { readWorkspaceMeta } from '../scripts/workspace-meta.mjs';
import { expect, type Page, test } from './test';
import { buildSampleEpub } from './fixtures';
import {
  closeTutorialGuide,
  importEpubFromWelcome,
  openOptionsSection,
  openStudio,
  openTab,
  rowNodeId,
  settleAnimations,
  startTutorialFromWelcome,
} from './helpers';

/**
 * Locale coverage for `en`, `pt-BR`, `es`, `fr`, and `de`: static localized landing pages, the
 * landing language menu and its hand-off to the Studio and Download views, browser-language
 * detection, and live switching + diacritic/umlaut-insensitive Command Palette search in Studio.
 * Every test pins the browser locale, because Playwright otherwise uses the system one.
 */

const { homepage: SITE } = readWorkspaceMeta();
const STORAGE_KEY = 'quire.locale';

type Catalog = Record<string, string>;
const readCatalog = (rel: string): Catalog =>
  JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8')) as Catalog;
const en = readCatalog('../src/i18n/locales/en.json');
const pt = readCatalog('../src/i18n/locales/pt-BR.json');
const es = readCatalog('../src/i18n/locales/es.json');
const fr = readCatalog('../src/i18n/locales/fr.json');
const de = readCatalog('../src/i18n/locales/de.json');

const LOCALIZED_PAGES = [
  {
    code: 'pt-BR',
    label: 'Português (Brasil)',
    route: '/pt-br/',
    studio: pt,
    landing: readCatalog('../src/i18n/landing/pt-BR.json'),
  },
  {
    code: 'es',
    label: 'Español',
    route: '/es/',
    studio: es,
    landing: readCatalog('../src/i18n/landing/es.json'),
  },
  {
    code: 'fr',
    label: 'Français',
    route: '/fr/',
    studio: fr,
    landing: readCatalog('../src/i18n/landing/fr.json'),
  },
  {
    code: 'de',
    label: 'Deutsch',
    route: '/de/',
    studio: de,
    landing: readCatalog('../src/i18n/landing/de.json'),
  },
] as const;

const ALL_AUTONYMS = ['English', ...LOCALIZED_PAGES.map((l) => l.label)];

const EXPECTED_HREFLANGS: Record<string, string> = {
  en: `${SITE}/`,
  'pt-BR': `${SITE}/pt-br/`,
  es: `${SITE}/es/`,
  fr: `${SITE}/fr/`,
  de: `${SITE}/de/`,
  'x-default': `${SITE}/`,
};

/** Studio strings on the welcome screen; in a non-English locale none of the English ones may show. */
const WELCOME_KEYS = ['bookshelf.heading', 'canvas.shelfEmpty'];

const savedLocale = (page: Page) =>
  page.evaluate((key) => window.localStorage.getItem(key), STORAGE_KEY);

async function expectWelcomeIn(page: Page, catalog: Catalog, other: Catalog) {
  const welcome = page.getByTestId('welcome-dropzone');
  await expect(welcome).toBeVisible();
  for (const key of WELCOME_KEYS) {
    await expect(welcome).toContainText(catalog[key]);
    await expect(welcome).not.toContainText(other[key]);
  }
}

async function pickLandingLanguage(page: Page, label: string) {
  const menu = page.getByTestId('landing-lang-switcher');
  await menu.locator('summary').click();
  await menu.getByRole('link', { name: label, exact: true }).click();
}

test.describe('Locale: static landing pages', () => {
  test.use({ locale: 'en-US' });

  for (const loc of LOCALIZED_PAGES) {
    test(`serves ${loc.route} as a localized static page with hreflang, JSON-LD, and no inline scripts (Browser Mode)`, async ({
      page,
      request,
    }, testInfo) => {
      test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

      const resp = await request.get(loc.route);
      expect(resp.status()).toBe(200);
      expect(resp.headers()['content-type']).toContain('text/html');

      await page.goto(loc.route);
      await expect(page).toHaveURL(new RegExp(`${loc.route.replace(/\//g, '\\/')}$`));
      await expect(page).toHaveTitle(loc.landing['meta.title']);
      await expect(page.locator('html')).toHaveAttribute('lang', loc.code);
      await expect(page.locator('html')).toHaveAttribute('dir', 'ltr');

      const head = await page.evaluate(() => {
        const scripts = Array.from(document.querySelectorAll('script'));
        const exec = scripts.filter((s) => s.type !== 'application/ld+json');
        const ld = JSON.parse(
          document.querySelector('script[type="application/ld+json"]')?.textContent ?? '{}',
        ) as { '@graph'?: Array<Record<string, unknown>> };
        return {
          canonical: document.querySelector('link[rel="canonical"]')?.getAttribute('href'),
          ogUrl: document.querySelector('meta[property="og:url"]')?.getAttribute('content'),
          alternates: Object.fromEntries(
            Array.from(document.querySelectorAll('link[rel="alternate"][hreflang]')).map((l) => [
              l.getAttribute('hreflang'),
              l.getAttribute('href'),
            ]),
          ),
          execScriptSrcs: exec.map((s) => s.getAttribute('src')),
          inlineScripts: exec.filter((s) => !s.hasAttribute('src') || s.textContent?.trim()).length,
          graph: ld['@graph'] ?? [],
        };
      });

      expect(head.canonical).toBe(`${SITE}${loc.route}`);
      expect(head.ogUrl).toBe(`${SITE}${loc.route}`);
      expect(head.alternates).toEqual(EXPECTED_HREFLANGS);
      expect(head.inlineScripts).toBe(0);
      expect(head.execScriptSrcs).toEqual(['/theme-init.js', '/landing-locale.js']);

      const app = head.graph.find((n) => n['@type'] === 'SoftwareApplication');
      const faq = head.graph.find((n) => n['@type'] === 'FAQPage');
      expect(app?.description).toBe(loc.landing['meta.description']);
      expect(faq).toBeTruthy();
      const questions = (faq?.mainEntity ?? []) as Array<{ name: string }>;
      expect(questions.map((q) => q.name)).toContain(loc.landing['faq.q1']);

      const body = page.locator('body');
      await expect(body).toContainText(/bookbinder-js/i);
      await expect(body).toContainText(/bookbinding js/i);
      await expect(body).toContainText(/bookbind js/i);
    });
  }

  test('language menu lists all 5 native autonyms without flags and syncs across /, /studio, and /download (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

    await page.goto('/');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');

    // The menu lists each language by its own name, without flags.
    const menu = page.getByTestId('landing-lang-switcher');
    await menu.locator('summary').click();
    const labels = await menu.getByRole('link').allTextContents();
    expect(labels.map((l) => l.trim())).toEqual(ALL_AUTONYMS);
    for (const label of labels) {
      expect(label).not.toMatch(/\p{Extended_Pictographic}|\p{Regional_Indicator}/u);
    }
    // Close the menu before stepping through each language.
    await page.keyboard.press('Escape');

    for (const loc of LOCALIZED_PAGES) {
      await pickLandingLanguage(page, loc.label);
      await expect(page).toHaveURL(new RegExp(`${loc.route.replace(/\//g, '\\/')}$`));
      await expect(page.locator('html')).toHaveAttribute('lang', loc.code);
      expect(await savedLocale(page)).toBe(loc.code);

      // The Studio opens in the language of the page it was launched from.
      await page.getByTestId('landing-open-studio').click();
      await expect(page).toHaveURL(/\/studio$/);
      await expect(page.locator('html')).toHaveAttribute('lang', loc.code);
      await expectWelcomeIn(page, loc.studio, en);
      await expect(page.getByTestId('welcome-back-to-overview')).toHaveText(loc.studio['topbar.overview']);

      await page.getByTestId('welcome-back-to-overview').click();
      await expect(page).toHaveURL(new RegExp(`${loc.route.replace(/\//g, '\\/')}$`));

      // /download follows the saved language, and its brand and Overview link return to the locale route.
      await page.goto('/download');
      await expect(page.locator('html')).toHaveAttribute('lang', loc.code);
      await expect(page.getByTestId('download-view')).toContainText(loc.studio['download.title']);
      await expect(page.getByTestId('bare-brand-home')).toHaveAttribute('href', loc.route);
      await page.getByTestId('download-home-link').click();
      await expect(page).toHaveURL(new RegExp(`${loc.route.replace(/\//g, '\\/')}$`));
    }

    // Back to English: `/` keeps it, on reload too.
    await pickLandingLanguage(page, 'English');
    await expect(page).toHaveURL(/\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    expect(await savedLocale(page)).toBe('en');
    await page.reload();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  });
});

for (const autoDetect of [
  { browserLocale: 'pt-BR', code: 'pt-BR', route: '/pt-br/', studio: pt },
  { browserLocale: 'es-MX', code: 'es', route: '/es/', studio: es },
  { browserLocale: 'fr-CA', code: 'fr', route: '/fr/', studio: fr },
  { browserLocale: 'de-DE', code: 'de', route: '/de/', studio: de },
] as const) {
  test.describe(`Locale: ${autoDetect.browserLocale} browser auto-detect`, () => {
    test.use({ locale: autoDetect.browserLocale });

    test(`/ redirects to ${autoDetect.route}, /studio boots in ${autoDetect.code}, and choosing English sticks (Browser Mode)`, async ({
      page,
    }, testInfo) => {
      test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

      await page.goto('/');
      await expect(page).toHaveURL(new RegExp(`${autoDetect.route.replace(/\//g, '\\/')}$`));
      await expect(page.locator('html')).toHaveAttribute('lang', autoDetect.code);

      await page.goto('/studio');
      await expect(page.locator('html')).toHaveAttribute('lang', autoDetect.code);
      await expectWelcomeIn(page, autoDetect.studio, en);
      await expect(page.getByTestId('welcome-back-to-overview')).toHaveAttribute('href', autoDetect.route);

      // A saved English choice wins over the browser language, so `/` stops redirecting.
      await page.goto(autoDetect.route);
      await pickLandingLanguage(page, 'English');
      await expect(page).toHaveURL(/\/$/);
      expect(await savedLocale(page)).toBe('en');
      await page.reload();
      await expect(page).toHaveURL(/\/$/);
      await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    });
  });
}

test.describe('Locale: unsupported browser language', () => {
  test.use({ locale: 'ja-JP' });

  test('/ stays English and /studio boots in en (Browser Mode)', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

    await page.goto('/');
    await expect(page).toHaveURL(/\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');

    await page.goto('/studio');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    await expectWelcomeIn(page, en, pt);
  });
});

test.describe('Locale: Studio Settings and Command Palette', () => {
  test.use({ locale: 'en-US' });

  test('the search shortcut toggles once per press and leaves composition alone', async ({ page }) => {
    await openStudio(page);
    const opener = page.getByTestId('btn-theme-toggle');
    const input = page.getByTestId('command-palette-input');
    await opener.focus();
    for (const modifier of ['Control', 'Meta']) {
      await page.keyboard.down(modifier);
      try {
        await page.keyboard.down('k');
        await expect(input).toBeFocused();
        await page.keyboard.down('k');
        await expect(input).toBeFocused();
        await page.keyboard.up('k');
        await input.dispatchEvent('keydown', {
          key: 'k', ctrlKey: modifier === 'Control', metaKey: modifier === 'Meta', isComposing: true,
        });
        await expect(input).toBeFocused();
        await page.keyboard.down('k');
        await expect(opener).toBeFocused();
        await page.keyboard.down('k');
        await expect(input).toBeHidden();
      } finally {
        await page.keyboard.up('k');
        await page.keyboard.up(modifier);
      }
    }
  });

  test('command results share one selection across pointer, arrows and Tab', async ({ page }) => {
    await openStudio(page);
    await page.keyboard.press('Control+k');
    const palette = page.getByTestId('command-palette');
    const input = palette.getByRole('combobox');
    const dismiss = palette.locator('[data-q-dialog-dismiss]');
    const clear = page.getByTestId('command-palette-clear');
    const options = palette.getByRole('option');
    await expect(input).toBeFocused();
    await options.nth(1).hover();
    await page.mouse.down();
    await options.first().hover();
    await page.mouse.up();
    await expect(input).toBeFocused();
    await expect(options.first()).toHaveAttribute('aria-selected', 'true');
    await page.keyboard.press('ArrowDown');
    const selected = options.nth(1);
    await expect(selected).toHaveAttribute('aria-selected', 'true');
    await expect(input).toHaveAttribute('aria-activedescendant', await selected.evaluate((row) => row.id));
    await page.keyboard.press('Tab');
    await expect(dismiss).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(input).toBeFocused();
    await expect(selected).toHaveAttribute('aria-selected', 'true');
    const fill = await selected.evaluate((row) => getComputedStyle(row).backgroundColor);
    await expect(options.first()).not.toHaveCSS('background-color', fill);
    for (const key of ['ArrowDown', 'ArrowUp', 'Enter']) {
      await input.dispatchEvent('keydown', { key, isComposing: true });
      await expect(selected).toHaveAttribute('aria-selected', 'true');
    }

    for (const query of ['a', 'unmatched-search-xyz']) {
      await input.fill(query);
      if (query === 'a') {
        await expect(options.first()).toHaveAttribute('aria-selected', 'true');
      } else {
        await expect(options).toHaveCount(0);
        await expect(input).not.toHaveAttribute('aria-activedescendant');
        await page.keyboard.press('Enter');
        await expect(input).toBeFocused();
      }
      await page.keyboard.press('Tab');
      await expect(clear).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(dismiss).toBeFocused();
      await page.keyboard.press('Tab');
      await expect(input).toBeFocused();
    }
    await page.keyboard.press('Tab');
    await page.keyboard.press('Enter');
    await expect(input).toBeFocused();
    await expect(input).toHaveValue('');
    await expect(options.first()).toHaveAttribute('aria-selected', 'true');
  });

  test('changing or clearing a search reveals the command Enter will run', async ({ page }) => {
    await openStudio(page);
    await page.clock.install();
    await page.clock.pauseAt((await page.evaluate(() => Date.now())) + 60_000);
    await importEpubFromWelcome(page, 'palette.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await page.keyboard.press('Control+k');
    const input = page.getByTestId('command-palette-input');
    const palette = page.getByTestId('command-palette');
    const options = palette.getByRole('option');
    await expect(input).toBeFocused();
    await page.clock.runFor(32);
    const notice = palette.getByTestId('toast-ok');
    await expect(notice).toBeVisible();
    await page.keyboard.press('Tab');
    await expect(notice).toBeFocused();
    await page.keyboard.press('Shift+Tab');
    await expect(input).toBeFocused();
    await page.clock.resume();
    for (const query of ['a', '']) {
      await options.last().scrollIntoViewIfNeeded();
      await expect(options.first()).not.toBeInViewport();
      if (query) await input.fill(query);
      else await page.getByTestId('command-palette-clear').click();
      await expect(input).toBeFocused();
      await expect(options.first()).toHaveAttribute('aria-selected', 'true');
      await expect(options.first()).toBeInViewport({ ratio: 1 });
    }

    const target = page.getByTestId('palette-item-margin-inner');
    const targetId = await target.evaluate((row) => row.id);
    await expect(target).not.toBeInViewport();
    const steps = await options.evaluateAll((rows, id) => rows.findIndex((row) => row.id === id), targetId);
    for (let i = 0; i < steps; i++) await page.keyboard.press('ArrowDown');
    await expect(target).toBeInViewport({ ratio: 1 });
    await expect(input).toHaveAttribute('aria-activedescendant', targetId);
    await page.keyboard.press('Enter');
    await expect(page.getByTestId('input-margin-inner-dialog')).toBeFocused();
  });

  test('chapter spacing search focuses the visible field for each chapter start', async ({ page }) => {
    await openStudio(page);
    await importEpubFromWelcome(page, 'spacing.epub', buildSampleEpub(), 'The Bindery Chronicles');
    await page.keyboard.press('Control+k');
    await page.getByTestId('palette-item-chapter-start').click();
    const start = page.getByTestId('select-chapter-start');
    const top = page.getByTestId('input-chapter-top-space');
    const gap = page.getByTestId('input-chapter-break-space');
    const search = page.getByTestId('command-palette-input');
    for (const key of ['typeset.chapterStartSame', 'typeset.chapterStartNext', 'typeset.chapterStartRecto']) {
      await start.click();
      await page.getByRole('option', { name: en[key], exact: true }).click();
      await expect(start).toContainText(en[key]);
      const same = key === 'typeset.chapterStartSame';
      const targets = [
        [en['palette.cmd.chapterSpacing.label'], same ? gap : top],
        [en['typeset.chapterTopSpace'], top],
        ...(same ? [[en['typeset.chapterBreakSpace'], gap] as const] : []),
      ] as const;
      for (const [query, field] of targets) {
        await page.keyboard.press('Escape');
        await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();
        await page.keyboard.press('Control+k');
        await search.fill(query);
        const command = field === gap ? 'chapter-break-spacing' : 'chapter-spacing';
        await expect(page.getByTestId(`palette-item-${command}`)).toHaveAttribute('aria-selected', 'true');
        if (!same) await expect(page.getByTestId('palette-item-chapter-break-spacing')).toHaveCount(0);
        await search.press('Enter');
        await expect(field).toBeFocused();
        await expect(start).toContainText(en[key]);
        await expect(field).toBeInViewport({ ratio: 1 });
        await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
      }
    }
  });

  const switchInSettings = async (page: Page, label: string, code: string, catalog: Catalog) => {
    await page.getByTestId('btn-settings').click();
    const settings = page.getByTestId('settings-dialog');
    await expect(settings).toBeVisible();
    await openOptionsSection(page, 'appearance', 'settings-dialog');
    await page.getByTestId('settings-locale-select').click();
    await page.getByRole('option', { name: label, exact: true }).click();
    await expect(page.locator('html')).toHaveAttribute('lang', code);
    await expect(settings).toContainText(catalog['settings.title']);
    expect(await savedLocale(page)).toBe(code);
    await page.keyboard.press('Escape');
    await expect(settings).toBeHidden();
  };

  test('a control is found by its plain name and its trade term in every locale', async ({ page }) => {
    test.setTimeout(120_000);
    await page.goto('/studio');
    await startTutorialFromWelcome(page);
    await closeTutorialGuide(page);
    const input = page.getByTestId('command-palette-input');
    const unaccented = (s: string) => s.normalize('NFD').replace(/[\u0300-\u036f]/g, '');
    for (const [label, code, catalog, tracking] of [
      ['Português (Brasil)', 'pt-BR', pt, 'tracking'], ['Español', 'es', es, 'interletraje'],
      ['Français', 'fr', fr, 'approche'], ['Deutsch', 'de', de, 'Laufweite'], ['English', 'en', en, 'tracking'],
    ] as const) {
      await switchInSettings(page, label, code, catalog);
      const searches = [
        { item: 'marks', terms: [catalog['impose.collationMarks'], catalog['impose.collationMarksPlain']] },
        { item: 'chapter-overrides', terms: [catalog['inspector.overrideTracking'], tracking] },
        // Leading was renamed in English only; every language still finds it by the English word.
        { item: 'leading', terms: [catalog['errors.field.leading'], 'leading'] },
      ];
      for (const { item, terms } of searches) {
        for (const term of terms.flatMap((t) => [t, unaccented(t)])) {
          await page.keyboard.press('Control+k');
          await input.fill(term);
          await expect(page.getByTestId(`palette-item-${item}`), `${code}: ${term}`).toBeVisible();
          if (item !== 'marks') {
            await page.keyboard.press('Escape');
            continue;
          }
          // The marks command aims at the switch the search named.
          await input.press('Enter');
          await expect(page.getByTestId('switch-collation-marks-dialog'), `${code}: ${term}`).toBeFocused();
          await page.keyboard.press('Escape');
          await expect(page.getByTestId('impose-options-dialog')).toBeHidden();
        }
      }
    }
  });

  test('Download follows locale changes during and after an update check without another request', async ({ page }) => {
    let requests = 0;
    let pending = Promise.resolve();
    await page.route('**/release.json', async (route) => {
      requests++;
      await pending;
      await route.fulfill({ json: {} });
    });
    await page.goto('/download');
    const check = page.getByTestId('download-check-updates');
    await expect(check).toBeEnabled();
    const initial = requests;
    const [during, after] = LOCALIZED_PAGES;
    let release!: () => void;
    pending = new Promise<void>((resolve) => { release = resolve; });
    try {
      await check.press('Enter');
      await switchInSettings(page, during.label, during.code, during.studio);
      await expect(check).toHaveText(during.studio['settings.checkingUpdates']);
    } finally {
      release();
    }
    const status = page.getByTestId('download-update-status');
    await expect(status).toHaveText(during.studio['settings.updateOffline']);
    await switchInSettings(page, after.label, after.code, after.studio);
    await expect(status).toHaveText(after.studio['settings.updateOffline']);
    expect(requests).toBe(initial + 1);
  });

  test('switches Studio language live across all 5 locales with diacritic/umlaut-insensitive Command Palette search', async ({
    page,
  }, testInfo) => {
    const isNative = testInfo.project.name === 'local-native';
    const shelfPaletteKey = isNative
      ? 'palette.cmd.bookshelf.label'
      : 'palette.cmd.browserShelf.label';
    await page.goto('/studio');
    await expectWelcomeIn(page, en, pt);

    const paletteChecks = [
      {
        label: 'Português (Brasil)',
        code: 'pt-BR',
        catalog: pt,
        foldedQuery: 'configuracoes',
        expectedItemId: 'palette-item-settings',
        expectedKey: 'palette.cmd.settings.label',
      },
      {
        label: 'Español',
        code: 'es',
        catalog: es,
        foldedQuery: 'estanteria',
        expectedItemId: 'palette-item-bookshelf',
        expectedKey: shelfPaletteKey,
      },
      {
        label: 'Français',
        code: 'fr',
        catalog: fr,
        foldedQuery: 'parametres',
        expectedItemId: 'palette-item-settings',
        expectedKey: 'palette.cmd.settings.label',
      },
      {
        label: 'Deutsch',
        code: 'de',
        catalog: de,
        foldedQuery: isNative ? 'stande' : 'bucher',
        expectedItemId: 'palette-item-bookshelf',
        expectedKey: shelfPaletteKey,
      },
    ] as const;

    const palette = page.getByTestId('command-palette');
    const input = page.getByTestId('command-palette-input');

    for (const check of paletteChecks) {
      await switchInSettings(page, check.label, check.code, check.catalog);
      await expectWelcomeIn(page, check.catalog, en);

      // Diacritics/umlauts are optional, and English keywords still match in every locale.
      await page.keyboard.press('Control+k');
      await expect(palette).toBeVisible();
      await input.fill(check.foldedQuery);
      await expect(page.getByTestId(check.expectedItemId)).toContainText(check.catalog[check.expectedKey]);
      await input.fill('settings');
      await expect(page.getByTestId('palette-item-settings')).toContainText(
        check.catalog['palette.cmd.settings.label'],
      );
      await input.fill('theme');
      await expect(page.getByTestId('palette-item-theme')).toContainText(
        check.catalog['palette.cmd.theme.label'],
      );
      await page.keyboard.press('Escape');
      await expect(palette).toBeHidden();
    }

    // With a book open in German, `ausschiessen` (ss) matches `Ausschießen` (ß) and `satzprufer` matches `Satzprüfer`.
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await closeTutorialGuide(page);

    await page.keyboard.press('Control+k');
    await expect(palette).toBeVisible();
    await input.fill('ausschiessen');
    await expect(page.getByTestId('palette-item-impose')).toContainText(de['impose.imposeAndView']);
    await input.fill('satzprufer');
    await expect(page.getByTestId('palette-item-inspector')).toContainText(de['palette.cmd.inspector.label']);
    await page.keyboard.press('Escape');
    await expect(palette).toBeHidden();

    // The complete word in "In-folio" wins over a partial match in "Folios".
    await switchInSettings(page, 'Français', 'fr', fr);
    await page.keyboard.press('Control+k');
    await input.fill('folio');
    await expect(page.getByTestId('palette-item-impose-format')).toHaveAttribute('aria-selected', 'true');
    await input.fill('folios');
    await expect(page.getByTestId('palette-item-pageNumbers')).toHaveAttribute('aria-selected', 'true');
    await page.keyboard.press('Escape');
    await expect(palette).toBeHidden();

    // And back to English.
    await switchInSettings(page, 'English', 'en', en);
    await page.getByTestId('btn-command-palette').click();
    await input.fill('settings');
    await expect(page.getByTestId('palette-item-settings')).toContainText(en['palette.cmd.settings.label']);
  });
});

test.describe('Locale: pt-BR Studio completeness and error framing', () => {
  test.use({ locale: 'pt-BR' });

  test('localizes ribbon units without clipping, UI aria-labels, enum copy, rename dialog, and corrupt EPUB errors', async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/studio');
    await expectWelcomeIn(page, pt, en);

    // Corrupt EPUB with ZIP magic exercises EpubImporter and surfaces translated framing without English tails.
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'corrompido.epub',
      mimeType: 'application/epub+zip',
      buffer: Buffer.concat([Buffer.from('PK\x03\x04'), Buffer.from('invalid-epub-payload', 'utf8')]),
    });
    const toast = page.getByTestId('toast-danger');
    await expect(toast).toBeVisible({ timeout: 15_000 });
    await expect(toast).toContainText('Não foi possível ler este manuscrito.');
    await expect(toast).toContainText('O arquivo não é um ZIP/EPUB válido.');
    await expect(toast).not.toContainText(/invalid Zip archive|central directory|ZIP\/EPUB archive/i);
    const toastDismiss = toast.getByRole('button', { name: pt['common.dismissNotice'] });
    await expect(toastDismiss).toHaveAttribute('aria-label', 'Dispensar aviso');
    await toastDismiss.click();
    await expect(toast).toBeHidden();

    // Open the tutorial book and close the tutorial.
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
    await closeTutorialGuide(page);

    // Ribbon units (pt, Ent, Rec) render without clipping at 1366px and 1024px, and QNumberInput
    // steppers carry pt-BR aria-labels.
    await openTab(page, 'design');

    for (const width of [1366, 1024]) {
      await page.setViewportSize({ width, height: 768 });
      const unitCheck = await page.getByTestId('ribbon-panel-design').evaluate((panel) => {
        const units = [...panel.querySelectorAll<HTMLElement>('[data-q-slot="number-input"] input + span')];
        return units.map((el) => {
          const range = document.createRange();
          range.selectNodeContents(el);
          const textWidth = range.getBoundingClientRect().width;
          const cs = getComputedStyle(el);
          const contentWidth =
            el.getBoundingClientRect().width -
            parseFloat(cs.paddingLeft || '0') -
            parseFloat(cs.paddingRight || '0');
          return {
            text: el.textContent?.trim() ?? '',
            scrollWidth: el.scrollWidth,
            clientWidth: el.clientWidth,
            textWidth: Number(textWidth.toFixed(2)),
            contentWidth: Number(contentWidth.toFixed(2)),
          };
        });
      });
      const texts = unitCheck.map((u) => u.text);
      for (const expected of ['pt', 'Ent', 'Rec']) {
        expect(texts, `typeset ribbon at ${width}px includes unit "${expected}"`).toContain(expected);
      }
      for (const u of unitCheck) {
        expect(
          u.scrollWidth,
          `unit "${u.text}" at ${width}px must not clip (scrollWidth=${u.scrollWidth}, clientWidth=${u.clientWidth})`,
        ).toBeLessThanOrEqual(u.clientWidth);
        expect(
          u.textWidth,
          `unit "${u.text}" at ${width}px fits inside content box (textWidth=${u.textWidth}, contentWidth=${u.contentWidth})`,
        ).toBeLessThanOrEqual(u.contentWidth + 0.5);
      }
    }

    await page.setViewportSize({ width: 1366, height: 768 });
    const sizeField = page
      .getByTestId('input-font-size')
      .locator('xpath=ancestor::*[@data-q-slot="number-input"]');
    await expect(sizeField.getByRole('button', { name: 'Aumentar Corpo (pt)' })).toBeVisible();
    await expect(sizeField.getByRole('button', { name: 'Diminuir Corpo (pt)' })).toBeVisible();

    // Book Options: QDialog dismiss aria-label and translated TOC style ("Clássico", not "classic").
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOpts = page.getByTestId('typeset-craft-dialog');
    await expect(bookOpts).toBeVisible();
    const bookOptsDismiss = bookOpts.locator('[data-q-dialog-dismiss]');
    await expect(bookOptsDismiss).toHaveAttribute('aria-label', 'Fechar janela');
    await openOptionsSection(page, 'pages');
    const tocSwitch = page.getByTestId('switch-toc-enabled');
    if ((await tocSwitch.getAttribute('aria-checked')) !== 'true') {
      await tocSwitch.click();
    }
    await expect(page.getByTestId('select-toc-style')).toContainText('Clássico');
    const bookPreview = page.getByTestId('book-options-preview');
    await expect(bookPreview).toContainText('Fora de escala');
    await expect(bookPreview).not.toContainText(/\bclassic\b/);
    await bookOptsDismiss.click();
    await expect(bookOpts).toBeHidden();

    // Text view header shows translated "Capítulo", never raw "chapter".
    await page.getByTestId('view-mode-edit').click();
    const textView = page.getByTestId('text-edit-view');
    await expect(textView).toBeVisible();
    await expect(textView).toContainText('Capítulo');
    await expect(textView).not.toContainText('· chapter ·');

    // The row's Section Menu and the dialog it opens use bookbinder copy ("Editar seção",
    // "Título da seção", "Tipo de seção").
    const rowId = await rowNodeId(page.locator('[data-testid^="tree-node-"]').first());
    await page.getByTestId(`section-menu-${rowId}`).click();
    await expect(page.getByTestId(`section-menu-edit-${rowId}`)).toHaveText('Editar seção…');
    await page.getByTestId(`section-menu-edit-${rowId}`).click();
    const rename = page.getByTestId('rename-node-dialog');
    await expect(rename).toBeVisible();
    await expect(rename.locator('[data-q-dialog-dismiss]')).toHaveAttribute('aria-label', 'Fechar janela');
    await expect(rename).toContainText('Editar seção');
    await expect(rename).toContainText('Título da seção');
    await expect(rename).toContainText('Tipo de seção');
    await expect(rename).not.toContainText(/nó literário|Título do nó|Tipo de nó/i);
  });
});

const PREVIEW_SWITCHES = [
  ['design', 'btn-more-typeset-options', 'book-preview-mode', 3],
  ['print', 'ribbon-impose-options', 'impose-preview-mode', 4],
] as const;

for (const locale of ['en-US', 'pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`Locale: ${locale} Book and Impose preview tabs`, () => {
    test.use({ locale });

    test('preview tabs keep every label visible and reachable as the active tools change', async ({ page }) => {
      await openStudio(page, { width: 1366, height: 768 });
      await importEpubFromWelcome(page, 'preview.epub', buildSampleEpub(), 'The Bindery Chronicles');
      for (const [tab, open, switchId, count] of PREVIEW_SWITCHES) {
        await page.getByTestId(`ribbon-tab-${tab}`).click();
        await page.getByTestId(open).click();
        const control = page.getByTestId(switchId);
        const choices = control.getByRole('radio');
        await expect(choices).toHaveCount(count);
        for (const width of [390, 641, 760, 1024, 1366]) {
          await page.setViewportSize({ width, height: width === 390 ? 844 : 768 });
          await choices.first().click();
          for (let i = 0; i < count; i++) {
            if (i > 0) await choices.nth(i - 1).press('ArrowRight');
            await expect(choices.nth(i)).toHaveAttribute('aria-checked', 'true');
            await expect.poll(() => control.evaluate((el) => {
              const row = el.closest('[data-q-slot="preview-row"]')!;
              const bounds = el.getBoundingClientRect();
              if (row.scrollWidth > row.clientWidth + 1 || el.scrollWidth > el.clientWidth + 1) return false;
              return [...el.querySelectorAll('[role="radio"]')].every((item) => {
                const label = item.querySelector('[data-q-slot="segmented-label"]')!;
                const box = item.getBoundingClientRect();
                return label.clientWidth > 0 && label.scrollWidth <= label.clientWidth + 1 &&
                  box.left >= bounds.left - 0.5 && box.right <= bounds.right + 0.5 &&
                  item.contains(document.elementFromPoint(box.x + box.width / 2, box.y + box.height / 2));
              });
            }), `${locale} ${switchId} at ${width}px, mode ${i + 1}`).toBe(true);
          }
        }
        await page.keyboard.press('Escape');
        await expect(control).toBeHidden();
      }
    });
  });
}

interface GuardAudit {
  contrastIssues: unknown[];
  clippedControls: unknown[];
  occludedControls: unknown[];
  horizontalOverflows: unknown[];
}

/** Unsaved-input guards and the export preflight fit and keep contrast in every locale. */
for (const locale of ['en-US', 'pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`Locale: ${locale} unsaved-input guards and export preflight`, () => {
    test.use({ locale });

    test('the guard bar and the export preflight pass the layout audit', async ({ page }) => {
      const audit = async (where: string) => {
        // Colours are read at rest: a guard bar that opens under the pointer is still easing into hover.
        await settleAnimations(page);
        const report = await page.evaluate(
          () =>
            (window as unknown as { __quireAgent: { auditLayout: () => GuardAudit } }).__quireAgent.auditLayout(),
        );
        expect(report.contrastIssues, `${locale} ${where}: contrast`).toEqual([]);
        expect(report.clippedControls, `${locale} ${where}: clipped`).toEqual([]);
        expect(report.occludedControls, `${locale} ${where}: occluded`).toEqual([]);
        expect(report.horizontalOverflows, `${locale} ${where}: overflow`).toEqual([]);
      };
      await page.setViewportSize({ width: 1366, height: 768 });
      await page.goto('/studio');
      await startTutorialFromWelcome(page);
      await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost');
      await closeTutorialGuide(page);

      for (const size of [
        { width: 1366, height: 768 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(size);
        const at = `${size.width}x${size.height}`;
        await openTab(page, 'file');
        await page.getByTestId('ribbon-style-presets').click();
        const preset = page.getByTestId('preset-dialog');
        await page.getByTestId('preset-export-description').fill('Draft');
        await page.keyboard.press('Escape');
        await expect(preset.getByTestId('dialog-dirty-guard')).toBeVisible();
        await audit(`Style Presets guard ${at}`);
        await preset.getByTestId('dialog-dirty-discard').click();
        await expect(preset).toBeHidden();

        await openTab(page, 'print');
        await page.getByTestId('ribbon-impose-download').click();
        const preflight = page.getByTestId('export-preflight-dialog');
        await expect(preflight).toBeVisible({ timeout: 60_000 });
        await audit(`export preflight ${at}`);
        await page.keyboard.press('Escape');
        await expect(preflight).toBeHidden();
      }
    });
  });
}

/**
 * The docked review panel that Smart Typography and Find & Replace share, at 760x700: there the
 * split pane holds it at its 260px floor, the narrowest width a user can drag it to. Every button
 * stays inside the panel and nothing Quire writes in it is cut, with a three- or four-digit change
 * count in the footer's apply label and the locale's own row action.
 */
const REVIEW_EPUB = buildSampleEpub();
const REVIEW_PANELS = [
  { name: 'Smart Typography', panel: 'smart-typography-dialog', apply: 'btn-smart-apply' },
  { name: 'Find & Replace', panel: 'find-replace-dialog', apply: 'btn-replace-apply' },
] as const;

/** Buttons that run past the panel's edge and audit-clipped controls inside it, in words. */
const reviewPanelMisfits = (page: Page, panelId: string) =>
  page.evaluate((id) => {
    const panel = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
    if (!panel) return ['panel not shown'];
    const box = panel.getBoundingClientRect();
    const problems: string[] = [];
    for (const button of panel.querySelectorAll('button')) {
      if (!button.checkVisibility()) continue;
      const b = button.getBoundingClientRect();
      if (b.left < box.left - 0.5 || b.right > box.right + 0.5) {
        problems.push(`"${button.textContent?.trim()}" spans ${b.left}..${b.right}, panel ${box.left}..${box.right}`);
      }
    }
    const report = (
      window as unknown as {
        __quireAgent: { auditLayout: () => { clippedControls: { testId: string | null; text: string; reason: string }[] } };
      }
    ).__quireAgent.auditLayout();
    for (const c of report.clippedControls) {
      if (c.testId !== null && (c.testId === id || panel.querySelector(`[data-testid="${c.testId}"]`))) {
        problems.push(`clipped ${c.reason}: ${c.testId} "${c.text}"`);
      }
    }
    return problems;
  }, panelId);

test.describe('French chapter grouping', () => {
  test.use({ locale: 'fr-FR' });

  test('the picker inflects selection, group size and word counts independently', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await id('input-import-file').setInputFiles({
      name: 'chapitres.md', mimeType: 'text/markdown',
      buffer: Buffer.from('# A\n\nDébut\n\n# B\n\nSuite\n\n# C\n\n# D\n\nLa fin'),
    });
    await id('tree-node-1').click();
    await id('ribbon-tab-manuscript').click();
    await id('ribbon-group-nodes').click();
    await id('confirm-group-nodes').click();
    const dialog = id('group-nodes-dialog');
    await expect(dialog).toBeHidden();
    await id('ribbon-group-nodes').click();
    for (const label of ['1 élément', '1 mot', '0 mot', '2 mots']) {
      await expect(id('group-node-picker').getByText(label, { exact: true })).toBeVisible();
    }
    const selected = dialog.getByRole('checkbox', { checked: true });
    await expect(dialog.getByText('1 sélectionné', { exact: true })).toBeVisible();
    await selected.click();
    await expect(dialog.getByText('0 sélectionné', { exact: true })).toBeVisible();
    await id('group-member-2').click();
    await id('group-member-3').click();
    await expect(dialog.getByText('2 sélectionnés', { exact: true })).toBeVisible();
  });
});

test.describe('German Smart Typography', () => {
  test.use({ locale: 'de' });

  test('compound rule names fit beside both fallback and manuscript examples', async ({ page }) => {
    await openStudio(page, { width: 760, height: 700 });
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'rules.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from('# Erstes Kapitel\n\nEin Buch...'),
    });
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('edit-totals')).toContainText('1');
    await expect.poll(() => reviewPanelMisfits(page, 'edit-rules-pane')).toEqual([]);
  });
});

for (const locale of ['en-US', 'pt-BR', 'es', 'fr', 'de'] as const) {
  test.describe(`Locale: ${locale} docked review panel`, () => {
    test.use({ locale });

    test('the review footer and change rows fit the panel at its narrowest docked width', async ({ page }) => {
      await openStudio(page, { width: 760, height: 700 });
      await importEpubFromWelcome(page, 'review.epub', REVIEW_EPUB, 'The Bindery Chronicles');
      await openTab(page, 'manuscript');

      for (const { name, panel, apply } of REVIEW_PANELS) {
        if (panel === 'smart-typography-dialog') {
          await page.getByTestId('ribbon-smart-typography').click();
        } else {
          await page.getByTestId('ribbon-find-replace').click();
          await page.getByTestId('input-find-text').fill('e');
          await page.getByTestId('input-replace-text').fill('E');
          await page.getByTestId('btn-quick-find-review').click();
        }
        const review = page.getByTestId(panel);
        await expect(review.locator('[data-testid^="diff-card-"]').first()).toBeVisible({ timeout: 30_000 });
        await expect(page.getByTestId(apply)).toHaveText(/\d{3}/);
        await expect
          .poll(() => reviewPanelMisfits(page, panel), { message: `${locale} ${name} at 760x700` })
          .toEqual([]);
        await page.keyboard.press('Escape');
        await expect(review).toHaveCount(0);
      }
    });
  });
}
