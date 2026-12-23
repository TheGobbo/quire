import { readWorkspaceMeta } from '../scripts/workspace-meta.mjs';
import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './test';

const { homepage: SITE } = readWorkspaceMeta();

// The SVG follows the live accent; the ICO and the 48px multiples serve browsers and search
// results that skip SVG icons.
const ICON_LINKS = [
  { href: '/favicon.ico', type: null, sizes: '32x32', mime: /^image\/(x-icon|vnd\.microsoft\.icon)/ },
  { href: '/favicon.svg', type: 'image/svg+xml', sizes: null, mime: /^image\/svg\+xml/ },
  { href: '/icon-48.png', type: 'image/png', sizes: '48x48', mime: /^image\/png/ },
  { href: '/icon-192.png', type: 'image/png', sizes: '192x192', mime: /^image\/png/ },
];

/**
 * The page declares the four icon links, and each icon URL serves its image type. In the Studio
 * the SVG link carries the live accent tile and the raster links stay as served.
 */
async function expectIconLinks(page: Page, request: APIRequestContext, { studio = false } = {}): Promise<void> {
  const links = await page
    .locator('link[rel="icon"]')
    .evaluateAll((els) =>
      els.map((el) => ({ href: el.getAttribute('href'), type: el.getAttribute('type'), sizes: el.getAttribute('sizes') })),
    );
  expect(links).toEqual(
    ICON_LINKS.map(({ href, type, sizes }) => ({
      href: studio && type === 'image/svg+xml' ? expect.stringMatching(/^data:image\/svg\+xml,/) : href,
      type,
      sizes,
    })),
  );
  for (const { href, mime } of ICON_LINKS) {
    const resp = await request.get(href);
    expect(resp.status(), href).toBe(200);
    expect(resp.headers()['content-type'], href).toMatch(mime);
  }
}

test.describe('SEO Static Landing Page & Route Split', () => {
  // `/` redirects a Portuguese browser to `/pt-br/`; these checks are for the English page.
  test.use({ locale: 'en-US' });

  test('serves the SEO landing page at / without inline scripts with metadata, JSON-LD, screenshots, crawl files, and Studio CTAs (Browser Mode)', async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    // 1. Static crawl & social preview assets exist and return proper MIME/status.
    const robotsResp = await request.get('/robots.txt');
    expect(robotsResp.status()).toBe(200);
    expect(await robotsResp.text()).toContain(`Sitemap: ${SITE}/sitemap.xml`);

    const sitemapResp = await request.get('/sitemap.xml');
    expect(sitemapResp.status()).toBe(200);
    const sitemapXml = await sitemapResp.text();
    expect(sitemapXml).toContain(`${SITE}/`);
    expect(sitemapXml).toContain(`${SITE}/studio`);
    expect(sitemapXml).toContain(`${SITE}/download`);
    expect(sitemapXml).toContain(`${SITE}/pt-br/`);
    expect(sitemapXml).toContain(`${SITE}/es/`);
    expect(sitemapXml).toContain(`${SITE}/fr/`);
    expect(sitemapXml).toContain(`${SITE}/de/`);

    const ogResp = await request.get('/og-image.jpg');
    expect(ogResp.status()).toBe(200);
    expect(ogResp.headers()['content-type']).toContain('image/jpeg');

    // Missing hashed assets must return 404 (never HTML fallback).
    const missingAssetResp = await request.get('/assets/nonexistent-chunk-seo-check.js');
    expect(missingAssetResp.status()).toBe(404);

    // 2. Landing page at / renders pure static HTML with zero inline scripts.
    await page.goto('/');
    await expect(page).toHaveTitle(/Quire.*Bookbinding Studio/i);

    const seoMeta = await page.evaluate(() => {
      const desc = document.querySelector('meta[name="description"]')?.getAttribute('content') ?? '';
      const canonical = document.querySelector('link[rel="canonical"]')?.getAttribute('href') ?? '';
      const ogTitle = document.querySelector('meta[property="og:title"]')?.getAttribute('content') ?? '';
      const ogImage = document.querySelector('meta[property="og:image"]')?.getAttribute('content') ?? '';
      const twitterCard = document.querySelector('meta[name="twitter:card"]')?.getAttribute('content') ?? '';
      const execScripts = Array.from(document.querySelectorAll('script')).filter(
        (s) => s.type !== 'application/ld+json',
      );
      const ldRaw = document.querySelector('script[type="application/ld+json"]')?.textContent ?? '';
      const ld = JSON.parse(ldRaw) as { '@graph': Array<{ '@type': string }> };
      return {
        desc,
        canonical,
        ogTitle,
        ogImage,
        twitterCard,
        execScriptSrcs: execScripts.map((s) => s.getAttribute('src')),
        inlineScripts: execScripts.filter((s) => !s.hasAttribute('src') || s.textContent?.trim()).length,
        ldTypes: ld['@graph'].map((n) => n['@type']),
      };
    });

    expect(seoMeta.desc.length).toBeGreaterThan(80);
    expect(seoMeta.canonical).toBe(`${SITE}/`);
    expect(seoMeta.ogTitle).toContain('Quire');
    expect(seoMeta.ogImage).toBe(`${SITE}/og-image.jpg`);
    expect(seoMeta.twitterCard).toBe('summary_large_image');
    // No inline code (the CSP forbids it); the only scripts are the same-origin theme and locale
    // glue.
    expect(seoMeta.inlineScripts).toBe(0);
    expect(seoMeta.execScriptSrcs).toEqual(['/theme-init.js', '/landing-locale.js']);
    expect(seoMeta.ldTypes).toContain('SoftwareApplication');
    expect(seoMeta.ldTypes).toContain('FAQPage');
    await expectIconLinks(page, request);

    // Hero carries exactly two actions; Try the Tutorial lives in the footer after Download.
    await expect(page.locator('.cta-row a')).toHaveCount(2);
    await expect(page.locator('footer nav [data-testid="landing-try-tutorial"]')).toHaveCount(1);

    // Landing copy naturally covers Bookbinder-JS / bookbinding js / bookbind js comparison.
    await expect(page.locator('body')).toContainText(/bookbinder-js/i);
    await expect(page.locator('body')).toContainText(/bookbinding js/i);
    await expect(page.locator('body')).toContainText(/bookbind js/i);

    const spread = page.locator('figure.shot-frame img');
    await expect(spread).toHaveCount(1);
    await expect
      .poll(async () => spread.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(500);

    // 3. CTA: Open Studio in Browser -> /studio boots WASM Studio.
    await page.getByTestId('landing-open-studio').click();
    await expect(page).toHaveURL(/\/studio$/);
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-runtime',
      'browser_wasm',
    );
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    // 4. CTA: Download Native App -> /download, with Overview link back to /.
    await page.goto('/');
    await page.getByTestId('landing-download-app').click();
    await expect(page).toHaveURL(/\/download$/);
    await expect(page.getByTestId('download-view')).toBeVisible();
    // The brand in the bare header carries the Quire glyph and links to the overview.
    const bareBrand = page.getByTestId('bare-brand-home');
    await expect(bareBrand).toHaveAttribute('href', '/');
    await expect(bareBrand.getByTestId('topbar-brand-mark')).toBeVisible();
    await expect(page.getByTestId('download-version-badge')).toBeVisible();
    // Arriving directly from the landing page labels the CTA "Open Studio", not "Back to Studio".
    await expect(page.getByTestId('download-back-studio')).toHaveText('Open Studio');
    await expect(page.getByTestId('download-home-link')).toBeVisible();
    await page.getByTestId('download-home-link').click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByTestId('landing-open-studio')).toBeVisible();

    // 5. Footer CTA: Try the Tutorial -> /studio?tutorial=1 auto-loads tutorial & strips query string.
    await page.getByTestId('landing-try-tutorial').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost', {
      timeout: 40_000,
    });
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
    await expect(page.getByTestId('tutorial-dock')).toBeVisible();
    await expect(page.getByTestId('tutorial-title')).toHaveText('From text to print');
    await expect(page).toHaveURL(/\/studio$/);
  });

  test('hero stage stacks both flat plates inside the endpaper band without clipping or chrome and fits above the fold (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    const viewports = [
      // At 760x700 the hero is one column and the stage follows the copy below the fold.
      { width: 1920, height: 1080, stageAboveFold: true, copyAboveFold: true },
      { width: 1366, height: 768, stageAboveFold: true, copyAboveFold: true },
      { width: 1024, height: 768, stageAboveFold: true, copyAboveFold: true },
      { width: 760, height: 700, stageAboveFold: false, copyAboveFold: false },
      { width: 390, height: 844, stageAboveFold: true, copyAboveFold: false },
    ];
    for (const { width, height, stageAboveFold, copyAboveFold } of viewports) {
      await page.setViewportSize({ width, height });
      await page.goto('/');
      const papers = page.locator('[data-paper]');
      await expect(papers).toHaveCount(2);
      await expect
        .poll(async () =>
          papers.evaluateAll((imgs) => imgs.every((img) => (img as HTMLImageElement).naturalWidth > 0)),
        )
        .toBe(true);

      const layout = await page.evaluate(() => {
        const box = (el: Element | null) => {
          const r = el?.getBoundingClientRect();
          return r ? { x: r.x, y: r.y, right: r.right, bottom: r.bottom, width: r.width, height: r.height } : null;
        };
        const blurred = Array.from(document.querySelectorAll('*'))
          .filter((el) => getComputedStyle(el).backdropFilter !== 'none')
          .map((el) => el.getAttribute('class'));
        const stageEl = document.querySelector('[data-hero-stage]');
        return {
          plates: Array.from(document.querySelectorAll('[data-hero-stage] figure.plate')).map((el) => {
            const img = el.querySelector('img') as HTMLImageElement;
            return {
              ...box(el)!,
              naturalWidth: img.naturalWidth,
              naturalHeight: img.naturalHeight,
              zIndex: Number(getComputedStyle(el).zIndex) || 0,
            };
          }),
          stageControls: stageEl?.querySelectorAll('button, a, input, [role="slider"], [tabindex]').length ?? 0,
          blurred,
          hasEndpaper: !!document.querySelector('.hero-band.q-ground-endpaper'),
          masthead: box(document.querySelector('header.masthead')),
          mastheadIn: box(document.querySelector('.masthead-in')),
          band: box(document.querySelector('.hero-band')),
          faq: box(document.querySelector('.faq')),
          footer: box(document.querySelector('footer.foot')),
          footGroups: Array.from(document.querySelectorAll('footer.foot .foot-group')).map((el) => box(el)!),
          stage: box(stageEl),
          copy: ['h1', '.lead', '.note'].map((s) => box(document.querySelector(s))),
          ctas: ['landing-open-studio', 'landing-download-app'].map((id) =>
            box(document.querySelector(`[data-testid="${id}"]`)),
          ),
          scrollWidth: document.documentElement.scrollWidth,
        };
      });
      const label = `${width}x${height}`;

      // The hero bench plate stays inside the content column and shares its horizontal bounds with
      // the FAQ column and masthead, while the footer hairline spans the full viewport like masthead.
      expect(Math.abs(layout.band!.x - layout.faq!.x), `${label}: hero band aligns with FAQ left`).toBeLessThanOrEqual(1);
      expect(
        Math.abs(layout.band!.right - layout.faq!.right),
        `${label}: hero band aligns with FAQ right`,
      ).toBeLessThanOrEqual(1);
      expect(
        Math.abs(layout.band!.right - layout.mastheadIn!.right),
        `${label}: hero band aligns with masthead content right`,
      ).toBeLessThanOrEqual(1);
      expect(
        Math.abs(layout.footer!.width - layout.masthead!.width),
        `${label}: footer matches masthead width`,
      ).toBeLessThanOrEqual(1);
      expect(layout.footGroups, `${label}: footer splits product and project links`).toHaveLength(2);
      expect(
        Math.abs(layout.footGroups[0]!.x - layout.mastheadIn!.x),
        `${label}: footer left group aligns with masthead left`,
      ).toBeLessThanOrEqual(1);
      if (width >= 1024) {
        expect(
          Math.abs(layout.footGroups[1]!.right - layout.mastheadIn!.right),
          `${label}: footer right group aligns with masthead right`,
        ).toBeLessThanOrEqual(1);
      }

      // The spread sits above and to the left of the imposed sheet, overlapping only a corner so
      // both plates remain clearly visible and stay inside the bench band.
      const [spread, sheet] = layout.plates;
      expect(spread!.naturalWidth, `${label}: natural width parity`).toBe(sheet!.naturalWidth);
      expect(spread!.naturalHeight, `${label}: natural height parity`).toBe(sheet!.naturalHeight);
      expect(spread!.zIndex, `${label}: spread sits in front of sheet`).toBeGreaterThan(sheet!.zIndex);
      expect(sheet!.y, `${label}: sheet sits lower than spread`).toBeGreaterThan(spread!.y);
      expect(sheet!.x, `${label}: sheet sits right of spread`).toBeGreaterThan(spread!.x);
      expect(sheet!.bottom, `${label}: sheet extends clearly below spread`).toBeGreaterThan(
        spread!.bottom + sheet!.height * 0.45,
      );
      expect(spread!.x, `${label}: spread inside band left`).toBeGreaterThanOrEqual(layout.band!.x);
      expect(spread!.y, `${label}: spread inside band top`).toBeGreaterThanOrEqual(layout.band!.y);
      expect(sheet!.right, `${label}: sheet inside band right`).toBeLessThanOrEqual(layout.band!.right + 0.5);
      expect(sheet!.bottom, `${label}: sheet inside band bottom`).toBeLessThanOrEqual(layout.band!.bottom + 0.5);

      expect(layout.stageControls, `${label}: static stage has no interactive controls`).toBe(0);
      expect(layout.blurred, `${label}: flat plates use no backdrop blur`).toEqual([]);
      expect(layout.hasEndpaper, `${label}: bench band carries endpaper ground`).toBe(true);
      expect(layout.scrollWidth, `${label}: no horizontal scroll`).toBeLessThanOrEqual(width);
      if (stageAboveFold) {
        expect(layout.stage!.bottom, `${label}: stage above the fold`).toBeLessThanOrEqual(height);
      }
      if (copyAboveFold) {
        for (const el of [...layout.copy, ...layout.ctas]) {
          expect(el!.bottom, `${label}: hero copy and CTAs above the fold`).toBeLessThanOrEqual(height);
        }
      }
    }
  });

  test('a desktop window that can hold the page once its gaps shrink shows it without a vertical scroll, in every locale (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    // Each window is at least the tallest locale's natural page height less half its vertical
    // gaps, the most the page gives up. A tall window keeps the full 64px bench band.
    const windows = [
      { width: 1920, height: 960 },
      { width: 1440, height: 900 },
      { width: 1150, height: 940 },
      { width: 1024, height: 940 },
      { width: 950, height: 960 },
    ];
    for (const path of ['/', '/pt-br/', '/es/', '/fr/', '/de/']) {
      for (const size of [...windows, { width: 1920, height: 1200 }]) {
        await page.setViewportSize(size);
        await page.goto(path);
        const fit = await page.evaluate(() => ({
          overflow: document.documentElement.scrollHeight - window.innerHeight,
          footerPadding: ['padding-top', 'padding-bottom'].map((key) =>
            getComputedStyle(document.querySelector('footer')!).getPropertyValue(key),
          ),
          footerGap: window.innerHeight - document.querySelector('footer')!.getBoundingClientRect().bottom,
          band: getComputedStyle(document.querySelector('.hero-band')!).paddingTop,
        }));
        const label = `${path} ${size.width}x${size.height}`;
        expect(fit.overflow, `${label}: no vertical scroll`).toBeLessThanOrEqual(0);
        expect(fit.footerPadding[0], `${label}: balanced footer`).toBe(fit.footerPadding[1]);
        expect(Math.abs(fit.footerGap), `${label}: footer meets the viewport edge`).toBeLessThanOrEqual(1);
        if (size.height === 1200) expect(fit.band, `${label}: full gaps in a tall window`).toBe('64px');
      }
    }
  });

  test('hero plates are flat paper in one frame and the spread folds on a single hairline (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    await page.goto('/');
    const plates = await page.evaluate(async () => {
      // Both plates share a 1480x1050 paper box at (20, 5) in a 1520x1065 frame (see .wp-shot).
      const box = { x: 20, y: 5, w: 1480, h: 1050 };
      const read = async (selector: string) => {
        const img = new Image();
        img.src = (document.querySelector(selector) as HTMLImageElement).currentSrc;
        await img.decode();
        const canvas = document.createElement('canvas');
        canvas.width = img.naturalWidth;
        canvas.height = img.naturalHeight;
        const ctx = canvas.getContext('2d', { willReadFrequently: true })!;
        ctx.drawImage(img, 0, 0);
        return ctx.getImageData(0, 0, canvas.width, canvas.height);
      };
      const frame = (data: ImageData) => {
        let paintedOutside = 0;
        let clearInside = 0;
        for (let y = 0; y < data.height; y++) {
          for (let x = 0; x < data.width; x++) {
            const alpha = data.data[(y * data.width + x) * 4 + 3];
            const inside = x >= box.x && x < box.x + box.w && y >= box.y && y < box.y + box.h;
            if (inside && alpha < 255) clearInside++;
            if (!inside && alpha > 0) paintedOutside++;
          }
        }
        return { width: data.width, height: data.height, paintedOutside, clearInside };
      };
      // A baked gutter shade darkens a band of columns around the fold; flat paper leaves one.
      const fold = (data: ImageData) => {
        const centre = box.x + box.w / 2;
        const inked: Array<{ x: number; rows: number }> = [];
        for (let x = centre - 20; x < centre + 20; x++) {
          let rows = 0;
          for (let y = box.y; y < box.y + box.h; y++) {
            const i = (y * data.width + x) * 4;
            if (Math.min(data.data[i], data.data[i + 1], data.data[i + 2]) < 250) rows++;
          }
          if (rows > 0) inked.push({ x, rows });
        }
        return inked;
      };
      const spread = await read('figure.shot-frame img');
      const sheet = await read('figure.sheet-frame img');
      return { spread: frame(spread), sheet: frame(sheet), fold: fold(spread), paperHeight: box.h };
    });

    for (const [name, plate] of Object.entries({ spread: plates.spread, sheet: plates.sheet })) {
      expect(plate, `${name}: one frame, paper inside, nothing outside`).toEqual({
        width: 1520,
        height: 1065,
        paintedOutside: 0,
        clearInside: 0,
      });
    }
    expect(plates.fold, 'spread: one full-height hairline at the fold, blank paper beside it').toEqual([
      { x: expect.any(Number), rows: plates.paperHeight },
    ]);
  });

  test('hero plates rest still with no animation and carry accessible alt text (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    for (const reducedMotion of ['no-preference', 'reduce'] as const) {
      await page.emulateMedia({ reducedMotion });
      await page.clock.install();
      await page.goto('/');
      const stage = page.locator('[data-hero-stage]');
      await page.clock.runFor(5_000);
      const rest = await stage.evaluate((el) => ({
        animations: [el, ...el.querySelectorAll('*')].reduce((n, node) => n + node.getAnimations().length, 0),
        alts: Array.from(el.querySelectorAll('img')).map((img) => img.getAttribute('alt') ?? ''),
      }));
      expect(rest.animations, `reducedMotion=${reducedMotion}`).toBe(0);
      expect(rest.alts).toHaveLength(2);
      for (const alt of rest.alts) expect(alt.length).toBeGreaterThan(20);
    }
  });

  test('landing pages and the Studio share one saved theme and default action colour (Browser Mode)', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    const html = page.locator('html');
    const savedTheme = () => page.evaluate(() => window.localStorage.getItem('quire.theme'));
    const actionFill = () =>
      page.getByTestId('landing-open-studio').evaluate((el) => getComputedStyle(el).backgroundColor);
    await page.emulateMedia({ colorScheme: 'light' });

    await page.goto('/');
    await expect(html).toHaveAttribute('data-theme', 'light');
    const lightFill = await actionFill();
    await page.locator('label.theme').click();
    await expect(html).toHaveAttribute('data-theme', 'dark');
    expect(await savedTheme()).toBe('dark');

    await page.reload();
    await expect(html).toHaveAttribute('data-theme', 'dark');
    await expect(page.locator('#theme')).toBeChecked();
    const darkFill = await actionFill();
    expect(darkFill).not.toBe(lightFill);

    for (const route of ['/pt-br/', '/es/', '/fr/', '/de/']) {
      await page.goto(route);
      await expect(html).toHaveAttribute('data-theme', 'dark');
      expect(await actionFill()).toBe(darkFill);
    }

    await page.goto('/studio');
    await expect(html).toHaveAttribute('data-theme', 'dark');
    const startTutorial = page.getByTestId('welcome-tutorial-book');
    await expect(startTutorial).toHaveCSS('background-color', darkFill);
    await page.getByTestId('btn-theme-toggle').click();
    await expect(html).toHaveAttribute('data-theme', 'light');
    await expect(startTutorial).toHaveCSS('background-color', lightFill);

    await page.goto('/');
    await expect(html).toHaveAttribute('data-theme', 'light');
    await expect(page.locator('#theme')).not.toBeChecked();
  });

  test('404 page shares the landing masthead, theme sync, and recovery navigation (Browser Mode)', async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', '404 page is hosted on web/Cloudflare Pages');

    await page.emulateMedia({ colorScheme: 'light' });
    await page.goto('/404.html');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
    await expect(page.locator('#err-heading')).toHaveText(/binding/i);
    await expect(page.locator('#err-studio')).toHaveAttribute('href', '/studio');
    await expect(page.locator('#err-overview')).toHaveAttribute('href', '/');
    await expect(page.locator('#err-download')).toHaveAttribute('href', '/download');
    await expect(page.getByTestId('landing-lang-switcher').locator('a')).toHaveCount(5);
    await expectIconLinks(page, request);

    const topBorder = await page.evaluate(() => getComputedStyle(document.body).borderTopWidth);
    expect(topBorder).toBe('0px');

    await page.locator('label.theme').click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  });

  test('Local Native mode opens directly into Studio at / without the marketing landing page', async ({
    page,
    request,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Local Native direct-to-Studio check');

    await page.goto('/');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-runtime',
      'local_native',
    );
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('landing-open-studio')).toHaveCount(0);
    await expectIconLinks(page, request, { studio: true });

    // With no overview page to go to, the brand on /download is a button back to the Studio.
    await page.goto('/download');
    await expect(page.getByTestId('download-view')).toBeVisible();
    const brand = page.getByTestId('bare-brand-home');
    await expect(brand).not.toHaveAttribute('href');
    await expect(brand.getByTestId('topbar-brand-mark')).toBeVisible();
    await expect(page.getByTestId('download-version-badge')).toContainText(/Installed \d{4}\./);
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    await brand.click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  });
});
