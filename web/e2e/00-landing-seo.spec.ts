import { expect, test } from './test';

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
    expect(await robotsResp.text()).toContain('Sitemap: https://quire.magician.party/sitemap.xml');

    const sitemapResp = await request.get('/sitemap.xml');
    expect(sitemapResp.status()).toBe(200);
    const sitemapXml = await sitemapResp.text();
    expect(sitemapXml).toContain('https://quire.magician.party/');
    expect(sitemapXml).toContain('https://quire.magician.party/studio');
    expect(sitemapXml).toContain('https://quire.magician.party/download');
    expect(sitemapXml).toContain('https://quire.magician.party/pt-br/');
    expect(sitemapXml).toContain('https://quire.magician.party/es/');
    expect(sitemapXml).toContain('https://quire.magician.party/fr/');
    expect(sitemapXml).toContain('https://quire.magician.party/de/');

    const ogResp = await request.get('/og-image.png');
    expect(ogResp.status()).toBe(200);
    expect(ogResp.headers()['content-type']).toContain('image/png');

    // Missing hashed assets must return 404 (never HTML fallback).
    const missingAssetResp = await request.get('/assets/nonexistent-chunk-seo-check.js');
    expect(missingAssetResp.status()).toBe(404);

    // 2. Landing page at / renders pure static HTML with zero JS execution.
    await page.goto('/');
    await expect(page).toHaveTitle(/Quire.*Bookbinding.*Bookbinder-JS/i);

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
    expect(seoMeta.canonical).toBe('https://quire.magician.party/');
    expect(seoMeta.ogTitle).toContain('Quire');
    expect(seoMeta.ogImage).toBe('https://quire.magician.party/og-image.png');
    expect(seoMeta.twitterCard).toBe('summary_large_image');
    // No inline code (the CSP forbids it); the only scripts are the same-origin theme and locale glue.
    expect(seoMeta.inlineScripts).toBe(0);
    expect(seoMeta.execScriptSrcs).toEqual(['/theme-init.js', '/landing-locale.js']);
    expect(seoMeta.ldTypes).toContain('SoftwareApplication');
    expect(seoMeta.ldTypes).toContain('FAQPage');

    // Landing copy naturally covers Bookbinder-JS / bookbinding js / bookbind js comparison.
    await expect(page.locator('body')).toContainText(/bookbinder-js/i);
    await expect(page.locator('body')).toContainText(/bookbinding js/i);
    await expect(page.locator('body')).toContainText(/bookbind js/i);

    // Real Studio screenshots load cleanly (scroll lazy image into view first).
    const imgs = page.locator('figure.shot-frame img');
    await expect(imgs).toHaveCount(2);
    for (let i = 0; i < 2; i++) {
      await imgs.nth(i).scrollIntoViewIfNeeded();
      await expect
        .poll(async () => imgs.nth(i).evaluate((el: HTMLImageElement) => el.naturalWidth))
        .toBeGreaterThan(500);
    }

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
    // The brand in the bare header carries the Quire SVG mark and links to the overview.
    const bareBrand = page.getByTestId('bare-brand-home');
    await expect(bareBrand).toHaveAttribute('href', '/');
    const brandLogo = bareBrand.locator('img[src="/favicon.svg"]');
    await expect(brandLogo).toBeVisible();
    await expect
      .poll(async () => brandLogo.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(0);
    await expect(page.getByTestId('download-version-badge')).toBeVisible();
    // Arriving directly from the landing page labels the CTA "Open Studio", not "Back to Studio".
    await expect(page.getByTestId('download-back-studio')).toHaveText('Open Studio');
    await expect(page.getByTestId('download-home-link')).toBeVisible();
    await page.getByTestId('download-home-link').click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByTestId('landing-open-studio')).toBeVisible();

    // 5. CTA: Try the Tutorial -> /studio?tutorial=1 auto-loads tutorial & strips query string.
    await page.getByTestId('landing-try-tutorial').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man', {
      timeout: 40_000,
    });
    await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '1');
    await expect(page).toHaveURL(/\/studio$/);
  });

  test('landing pages and the Studio share one saved theme (Browser Mode)', async ({ page }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    const html = page.locator('html');
    const savedTheme = () => page.evaluate(() => window.localStorage.getItem('quire.theme'));
    await page.emulateMedia({ colorScheme: 'light' });

    await page.goto('/');
    await expect(html).toHaveAttribute('data-theme', 'light');
    await page.locator('label.theme').click();
    await expect(html).toHaveAttribute('data-theme', 'dark');
    expect(await savedTheme()).toBe('dark');

    await page.reload();
    await expect(html).toHaveAttribute('data-theme', 'dark');
    await expect(page.locator('#theme')).toBeChecked();

    for (const route of ['/pt-br/', '/es/', '/fr/', '/de/']) {
      await page.goto(route);
      await expect(html).toHaveAttribute('data-theme', 'dark');
    }

    await page.goto('/studio');
    await expect(html).toHaveAttribute('data-theme', 'dark');
    await page.getByTestId('btn-theme-toggle').click();
    await expect(html).toHaveAttribute('data-theme', 'light');

    await page.goto('/');
    await expect(html).toHaveAttribute('data-theme', 'light');
    await expect(page.locator('#theme')).not.toBeChecked();
  });

  test('Local Native mode opens directly into Studio at / without the marketing landing page', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'local-native', 'Local Native direct-to-Studio check');

    await page.goto('/');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-runtime',
      'local_native',
    );
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await expect(page.getByTestId('landing-open-studio')).toHaveCount(0);

    // With no overview page to go to, the brand on /download is a button back to the Studio.
    await page.goto('/download');
    await expect(page.getByTestId('download-view')).toBeVisible();
    const brand = page.getByTestId('bare-brand-home');
    await expect(brand).not.toHaveAttribute('href');
    const nativeLogo = brand.locator('img[src="/favicon.svg"]');
    await expect(nativeLogo).toBeVisible();
    await expect
      .poll(async () => nativeLogo.evaluate((el: HTMLImageElement) => el.naturalWidth))
      .toBeGreaterThan(0);
    await expect(page.getByTestId('download-version-badge')).toContainText(/Installed \d{4}\./);
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    await brand.click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  });
});
