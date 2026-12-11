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
    // No inline code (the CSP forbids it); the only scripts are the same-origin theme, locale and
    // hero stage glue.
    expect(seoMeta.inlineScripts).toBe(0);
    expect(seoMeta.execScriptSrcs).toEqual(['/theme-init.js', '/landing-locale.js', '/landing-wipe.js']);
    expect(seoMeta.ldTypes).toContain('SoftwareApplication');
    expect(seoMeta.ldTypes).toContain('FAQPage');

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

    // 5. CTA: Try the Tutorial -> /studio?tutorial=1 auto-loads tutorial & strips query string.
    await page.getByTestId('landing-try-tutorial').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Canterville Ghost', {
      timeout: 40_000,
    });
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '1');
    await expect(page.getByTestId('tutorial-dock')).toBeVisible();
    await expect(page.getByTestId('tutorial-title')).toHaveText('Turn the pages');
    await expect(page).toHaveURL(/\/studio$/);
  });

  test('hero stage keeps both drawings on one paper box, blurs only the seam sliver, and fits above the fold (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    const viewports = [
      // At 760x700 the hero is one column and the stage follows the copy below the fold.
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
        .poll(async () => papers.evaluateAll((imgs) => imgs.every((img) => (img as HTMLImageElement).naturalWidth > 0)))
        .toBe(true);

      const layout = await page.evaluate(() => {
        const box = (el: Element | null) => {
          const r = el?.getBoundingClientRect();
          return r ? { x: r.x, y: r.y, width: r.width, height: r.height, bottom: r.bottom } : null;
        };
        const blurred = Array.from(document.querySelectorAll('*'))
          .filter((el) => getComputedStyle(el).backdropFilter !== 'none')
          .map((el) => el.getAttribute('class'));
        return {
          papers: Array.from(document.querySelectorAll('[data-paper]')).map((el) => {
            const img = el as HTMLImageElement;
            return { ...box(el)!, naturalWidth: img.naturalWidth, naturalHeight: img.naturalHeight };
          }),
          pills: document.querySelectorAll('[data-wipe-to], .wp-pill, [data-wipe] [aria-pressed]').length,
          blurred,
          stage: box(document.querySelector('[data-wipe]')),
          copy: ['h1', '.lead', '.note'].map((s) => box(document.querySelector(s))),
          ctas: ['landing-open-studio', 'landing-download-app', 'landing-try-tutorial'].map((id) =>
            box(document.querySelector(`[data-testid="${id}"]`)),
          ),
          scrollWidth: document.documentElement.scrollWidth,
        };
      });
      const label = `${width}x${height}`;

      // The spread and the imposed sheet share one pixel frame and one rendered box so the wipe
      // compares like with like.
      const [spread, sheet] = layout.papers;
      expect(spread!.naturalWidth, `${label}: natural width parity`).toBe(sheet!.naturalWidth);
      expect(spread!.naturalHeight, `${label}: natural height parity`).toBe(sheet!.naturalHeight);
      for (const key of ['x', 'y', 'width', 'height'] as const) {
        expect(Math.abs(spread![key] - sheet![key]), `${label}: paper ${key}`).toBeLessThanOrEqual(0.5);
      }
      expect(layout.pills, `${label}: no seam buttons`).toBe(0);
      expect(layout.blurred, `${label}: only the seam sliver is blurred`).toEqual(['wp-sliver']);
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

  test('hero stage is one keyboard stop whose arrows and Space move the seam and announce it (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    await page.clock.install();
    await page.goto('/');
    const stage = page.locator('[data-wipe]');
    const status = stage.locator('[role="status"][aria-live="polite"]');
    const spreadAlt = await page.locator('figure.shot-frame img').getAttribute('alt');
    const sheetAlt = await page.locator('figure.sheet-frame img').getAttribute('alt');
    expect(spreadAlt).toBeTruthy();
    expect(sheetAlt).toBeTruthy();
    await expect(stage).toHaveAttribute('role', 'group');
    await expect(stage).toHaveAttribute('tabindex', '0');
    await expect(stage).toHaveAccessibleName(spreadAlt!);

    // The idle sweep starts once the stage has rested.
    await page.clock.runFor(1_500);
    await expect(stage).toHaveClass(/\bis-idle\b/);

    const seam = () => stage.evaluate((el) => Number.parseFloat((el as HTMLElement).style.getPropertyValue('--wipe')));
    await stage.focus();
    await expect(stage).toBeFocused();
    await page.keyboard.press('ArrowRight');
    const right = await seam();
    await expect(stage).not.toHaveClass(/\bis-idle\b/);
    await page.keyboard.press('ArrowLeft');
    expect(await seam()).toBeCloseTo(right - 8, 5);
    await expect(status).not.toBeEmpty();
    // The seam never leaves 24-76 %, so neither drawing is hidden whole.
    for (let i = 0; i < 5; i += 1) await page.keyboard.press('ArrowRight');
    expect(await seam()).toBe(76);

    // Space cycles the three stops: back to the middle, then Imposed (24 %), then Spread (76 %).
    await page.keyboard.press('Space');
    expect(await seam()).toBe(50);
    await expect(status).toHaveText(`${spreadAlt} ${sheetAlt}`);
    await page.keyboard.press('Space');
    expect(await seam()).toBe(24);
    await expect(status).toHaveText(sheetAlt!);
    await page.keyboard.press('Space');
    expect(await seam()).toBe(76);
    await expect(status).toHaveText(spreadAlt!);
    expect(await page.evaluate(() => window.scrollY), 'Space and arrows do not scroll the page').toBe(0);
  });

  test('hero stage rests at 50 % with no animation under reduced motion (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.clock.install();
    await page.goto('/');
    const stage = page.locator('[data-wipe]');
    await page.clock.runFor(5_000);
    await expect(stage).not.toHaveClass(/\bis-idle\b/);
    const rest = await stage.evaluate((el) => ({
      wipe: getComputedStyle(el).getPropertyValue('--wipe').trim(),
      animations: el.getAnimations().length,
    }));
    expect(rest).toEqual({ wipe: '50%', animations: 0 });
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
    await expect(brand.getByTestId('topbar-brand-mark')).toBeVisible();
    await expect(page.getByTestId('download-version-badge')).toContainText(/Installed \d{4}\./);
    await expect(page.getByTestId('download-back-studio')).toHaveText('Back to Studio');
    await brand.click();
    await expect(page).toHaveURL(/\/$/);
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  });
});
