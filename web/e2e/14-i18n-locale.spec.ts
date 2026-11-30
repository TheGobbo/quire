import { readFileSync } from 'node:fs';
import { expect, type Page, test } from './test';

/**
 * Locale coverage for `en` and `pt-BR`: the static `/pt-br/` landing page, the landing language
 * menu and its hand-off to the Studio, browser-language detection, and the live switch in Studio
 * Settings. Every test pins the browser locale, because Playwright otherwise uses the system one.
 */

const SITE = 'https://quire.magician.party';
const STORAGE_KEY = 'quire.locale';

type Catalog = Record<string, string>;
const readCatalog = (rel: string): Catalog =>
  JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8')) as Catalog;
const en = readCatalog('../src/i18n/locales/en.json');
const pt = readCatalog('../src/i18n/locales/pt-BR.json');
const landingPt = readCatalog('../src/i18n/landing/pt-BR.json');

/** Studio strings on the welcome screen; in Portuguese none of the English ones may show. */
const WELCOME_KEYS = ['canvas.welcomeTitle', 'canvas.welcomeBody'];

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

  test('serves /pt-br/ as a localized static page with hreflang, JSON-LD, and no inline scripts (Browser Mode)', async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

    const resp = await request.get('/pt-br/');
    expect(resp.status()).toBe(200);
    expect(resp.headers()['content-type']).toContain('text/html');

    await page.goto('/pt-br/');
    await expect(page).toHaveURL(/\/pt-br\/$/);
    await expect(page).toHaveTitle(landingPt['meta.title']);
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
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

    expect(head.canonical).toBe(`${SITE}/pt-br/`);
    expect(head.ogUrl).toBe(`${SITE}/pt-br/`);
    expect(head.alternates).toEqual({
      en: `${SITE}/`,
      'pt-BR': `${SITE}/pt-br/`,
      'x-default': `${SITE}/`,
    });
    expect(head.inlineScripts).toBe(0);
    expect(head.execScriptSrcs).toEqual(['/theme-init.js', '/landing-locale.js']);

    const app = head.graph.find((n) => n['@type'] === 'SoftwareApplication');
    const faq = head.graph.find((n) => n['@type'] === 'FAQPage');
    expect(app?.description).toBe(landingPt['ld.description']);
    expect(faq).toBeTruthy();
    const questions = (faq?.mainEntity ?? []) as Array<{ name: string }>;
    expect(questions.map((q) => q.name)).toContain(landingPt['faq.q1']);

    const body = page.locator('body');
    await expect(body).toContainText(/bookbinder-js/i);
    await expect(body).toContainText(/bookbinding js/i);
    await expect(body).toContainText(/bookbind js/i);
  });

  test('language menu switches landing pages and hands the choice to /studio and /download (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

    await page.goto('/');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');

    // The menu lists each language by its own name, without flags.
    const menu = page.getByTestId('landing-lang-switcher');
    await menu.locator('summary').click();
    const labels = await menu.getByRole('link').allTextContents();
    expect(labels.map((l) => l.trim())).toEqual(['English', 'Português (Brasil)']);
    for (const label of labels) {
      expect(label).not.toMatch(/\p{Extended_Pictographic}|\p{Regional_Indicator}/u);
    }
    await menu.getByRole('link', { name: 'Português (Brasil)', exact: true }).click();
    await expect(page).toHaveURL(/\/pt-br\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
    expect(await savedLocale(page)).toBe('pt-BR');

    // The Studio opens in the language of the page it was launched from.
    await page.getByTestId('landing-open-studio').click();
    await expect(page).toHaveURL(/\/studio$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
    await expectWelcomeIn(page, pt, en);
    await expect(page.getByTestId('welcome-back-to-overview')).toHaveText(pt['canvas.backToOverview']);

    await page.getByTestId('welcome-back-to-overview').click();
    await expect(page).toHaveURL(/\/pt-br\/$/);

    // /download follows the saved language, and its brand and Overview button return to /pt-br/.
    await page.goto('/download');
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
    await expect(page.getByTestId('download-view')).toContainText(pt['download.title']);
    await expect(page.getByTestId('bare-brand-home')).toHaveAttribute('href', '/pt-br/');
    await page.getByTestId('download-home-link').click();
    await expect(page).toHaveURL(/\/pt-br\/$/);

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

test.describe('Locale: Portuguese browser', () => {
  test.use({ locale: 'pt-BR' });

  test('/ redirects to /pt-br/, /studio boots in pt-BR, and choosing English sticks (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing pages are hosted on web/Cloudflare Pages');

    await page.goto('/');
    await expect(page).toHaveURL(/\/pt-br\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');

    await page.goto('/studio');
    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
    await expectWelcomeIn(page, pt, en);
    await expect(page.getByTestId('welcome-back-to-overview')).toHaveAttribute('href', '/pt-br/');

    // A saved English choice wins over the browser language, so `/` stops redirecting.
    await page.goto('/pt-br/');
    await pickLandingLanguage(page, 'English');
    await expect(page).toHaveURL(/\/$/);
    expect(await savedLocale(page)).toBe('en');
    await page.reload();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  });
});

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

  test('switches the Studio language live and finds commands by Portuguese and English words', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expectWelcomeIn(page, en, pt);

    await page.getByTestId('btn-settings').click();
    const settings = page.getByTestId('settings-dialog');
    await expect(settings).toContainText(en['settings.title']);
    await page.getByTestId('settings-locale-select').click();
    await page.getByRole('option', { name: 'Português (Brasil)' }).click();

    await expect(page.locator('html')).toHaveAttribute('lang', 'pt-BR');
    await expect(settings).toContainText(pt['settings.title']);
    expect(await savedLocale(page)).toBe('pt-BR');
    await page.keyboard.press('Escape');
    await expect(settings).toBeHidden();
    await expectWelcomeIn(page, pt, en);

    // Accents are optional, and the English keywords still match in Portuguese.
    await page.keyboard.press('Control+k');
    const palette = page.getByTestId('command-palette');
    await expect(palette).toBeVisible();
    const input = page.getByTestId('command-palette-input');
    await input.fill('configuracoes');
    await expect(page.getByTestId('palette-item-settings')).toContainText(pt['palette.cmd.settings.label']);
    await input.fill('settings');
    await expect(page.getByTestId('palette-item-settings')).toBeVisible();
    await input.fill('theme');
    await expect(page.getByTestId('palette-item-theme')).toContainText(pt['palette.cmd.theme.label']);
    await page.keyboard.press('Escape');
    await expect(palette).toBeHidden();

    // And back to English.
    await page.getByTestId('btn-settings').click();
    await page.getByTestId('settings-locale-select').click();
    await page.getByRole('option', { name: 'English' }).click();
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    await expect(settings).toContainText(en['settings.title']);
    expect(await savedLocale(page)).toBe('en');
    await page.keyboard.press('Escape');
    await expectWelcomeIn(page, en, pt);

    await page.getByTestId('btn-command-palette').click();
    await input.fill('settings');
    await expect(page.getByTestId('palette-item-settings')).toContainText(en['palette.cmd.settings.label']);
  });
});
