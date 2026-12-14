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

    // 2. Landing page at / renders pure static HTML with zero inline scripts.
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
    await expect(page.getByTestId('tutorial-title')).toHaveText('Turn the pages');
    await expect(page).toHaveURL(/\/studio$/);
  });

  test('hero stage keeps both drawings on one flat paper box with endpaper band, hard seam without blur, and fits above the fold (Browser Mode)', async ({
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
        .poll(async () =>
          papers.evaluateAll((imgs) => imgs.every((img) => (img as HTMLImageElement).naturalWidth > 0)),
        )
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
          hasEndpaper: !!document.querySelector('.hero-band.q-ground-endpaper'),
          stage: box(document.querySelector('[data-wipe]')),
          copy: ['h1', '.lead', '.note'].map((s) => box(document.querySelector(s))),
          ctas: ['landing-open-studio', 'landing-download-app'].map((id) =>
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
      expect(layout.blurred, `${label}: hard seam uses no backdrop blur`).toEqual([]);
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

  test('hero seam reaches both ends of its range by pointer and by keyboard (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/');
    const stage = page.locator('[data-wipe]');
    const frame = page.locator('[data-wipe-frame]');
    const handle = page.locator('[data-wipe-handle]');
    const grip = handle.locator('.seam-grip');
    const min = Number(await handle.getAttribute('aria-valuemin'));
    const max = Number(await handle.getAttribute('aria-valuemax'));
    expect([min, max]).toEqual([10, 90]);

    const valueNow = () => handle.evaluate((el) => Number(el.getAttribute('aria-valuenow')));
    const wipe = () => stage.evaluate((el) => el.style.getPropertyValue('--wipe'));
    const paper = (await frame.boundingBox())!;
    // Drag well past each paper edge: the seam stops exactly at the end of its range.
    for (const [past, end] of [
      [paper.x - paper.width, min],
      [paper.x + paper.width * 2, max],
    ] as const) {
      const box = (await grip.boundingBox())!;
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.move(past, box.y + box.height / 2, { steps: 8 });
      await page.mouse.up();
      expect(await valueNow(), `pointer reaches ${end}`).toBe(end);
      expect(await wipe()).toBe(`${end}%`);
    }

    await handle.focus();
    await page.keyboard.press('Home');
    expect(await valueNow(), 'Home reaches the minimum').toBe(min);
    for (let i = 0; i < 20; i++) await page.keyboard.press('ArrowRight');
    expect(await valueNow(), 'arrow steps stop at the maximum').toBe(max);
    for (let i = 0; i < 20; i++) await page.keyboard.press('ArrowLeft');
    expect(await valueNow(), 'arrow steps stop at the minimum').toBe(min);
    await page.keyboard.press('End');
    expect(await valueNow(), 'End reaches the maximum').toBe(max);
  });

  test('hero seam slider moves only by click-and-drag or keyboard and shows focus ring for keyboard only (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    await page.setViewportSize({ width: 1366, height: 768 });
    await page.goto('/');
    const stage = page.locator('[data-wipe]');
    const frame = page.locator('[data-wipe-frame]');
    const handle = page.locator('[data-wipe-handle]');
    const grip = handle.locator('.seam-grip');
    const spreadAlt = await page.locator('figure.shot-frame img').getAttribute('alt');
    const sheetAlt = await page.locator('figure.sheet-frame img').getAttribute('alt');
    expect(spreadAlt).toBeTruthy();
    expect(sheetAlt).toBeTruthy();

    // Stage is not focusable and has no live status region; the seam handle is the slider stop.
    await expect(stage).not.toHaveAttribute('role');
    await expect(stage).not.toHaveAttribute('tabindex');
    await expect(page.locator('[data-wipe-status]')).toHaveCount(0);

    await expect(handle).toHaveAttribute('role', 'slider');
    await expect(handle).toHaveAttribute('tabindex', '0');
    await expect(handle).toHaveAttribute('aria-orientation', 'horizontal');
    await expect(handle).toHaveAttribute('aria-valuemin', '10');
    await expect(handle).toHaveAttribute('aria-valuemax', '90');
    await expect(handle).toHaveAttribute('aria-valuenow', '50');
    await expect(handle).toHaveAttribute('aria-valuetext', `${spreadAlt} ${sheetAlt}`);
    await expect(handle).toHaveAccessibleName('Compare spread and sheet');
    await expect(handle).toHaveAttribute('title', 'Drag to compare');

    const valueNow = () => handle.evaluate((el) => Number(el.getAttribute('aria-valuenow')));
    const focusRings = () =>
      handle.evaluate((el) => {
        const g = el.querySelector('.seam-grip')!;
        return {
          isPointer: el.classList.contains('is-pointer'),
          hitOutline: getComputedStyle(el).outlineStyle,
          gripOutline: getComputedStyle(g).outlineStyle,
          gripOutlineWidth: getComputedStyle(g).outlineWidth,
        };
      });

    // Hover across the stage moves nothing; press off the seam moves nothing.
    const paperBox = (await frame.boundingBox())!;
    await page.mouse.move(paperBox.x + paperBox.width * 0.2, paperBox.y + paperBox.height * 0.5);
    await page.mouse.move(paperBox.x + paperBox.width * 0.8, paperBox.y + paperBox.height * 0.5);
    expect(await valueNow()).toBe(50);

    await page.mouse.move(paperBox.x + paperBox.width * 0.2, paperBox.y + paperBox.height * 0.5);
    await page.mouse.down();
    await page.mouse.move(paperBox.x + paperBox.width * 0.1, paperBox.y + paperBox.height * 0.5);
    await page.mouse.up();
    expect(await valueNow()).toBe(50);

    // Dragging the handle left moves the seam and leaves it there without a stuck focus ring.
    const gripBox = (await grip.boundingBox())!;
    const cx = gripBox.x + gripBox.width / 2;
    const cy = gripBox.y + gripBox.height / 2;
    await page.mouse.move(cx, cy);
    await page.mouse.down();
    await page.mouse.move(cx - paperBox.width * 0.15, cy + 120);
    await page.mouse.up();

    const afterDrag = await valueNow();
    expect(afterDrag).toBeCloseTo(35, 0);
    expect(await focusRings()).toMatchObject({
      isPointer: true,
      hitOutline: 'none',
      gripOutline: 'none',
    });

    // Pressing an arrow key after a drag clears is-pointer and shows the focus ring on the grip only.
    await page.keyboard.press('ArrowRight');
    expect(await valueNow()).toBeCloseTo(afterDrag + 8, 1);
    expect(await focusRings()).toMatchObject({
      isPointer: false,
      hitOutline: 'none',
      gripOutline: 'solid',
      gripOutlineWidth: '2px',
    });

    await page.keyboard.press('ArrowLeft');
    expect(await valueNow()).toBeCloseTo(afterDrag, 1);
    await page.keyboard.press('ArrowUp');
    expect(await valueNow()).toBeCloseTo(afterDrag + 8, 1);
    await page.keyboard.press('ArrowDown');
    expect(await valueNow()).toBeCloseTo(afterDrag, 1);

    // Home and End clamp to 10 and 90 and update aria-valuetext; slider keys do not scroll.
    await page.keyboard.press('Home');
    expect(await valueNow()).toBe(10);
    await expect(handle).toHaveAttribute('aria-valuetext', sheetAlt!);

    await page.keyboard.press('End');
    expect(await valueNow()).toBe(90);
    await expect(handle).toHaveAttribute('aria-valuetext', spreadAlt!);
    expect(await page.evaluate(() => window.scrollY), 'Slider keys do not scroll the page').toBe(0);

    // Space is not handled by the slider (no Space-cycle).
    await page.keyboard.press('Space');
    expect(await valueNow()).toBe(90);

    // Escape releases focus cleanly.
    await page.keyboard.press('Escape');
    await expect(handle).not.toBeFocused();
    expect(await focusRings()).toMatchObject({
      isPointer: false,
      hitOutline: 'none',
      gripOutline: 'none',
    });

    // Tabbing from Download reaches the slider with its keyboard focus ring visible on the grip.
    await page.getByTestId('landing-download-app').focus();
    await page.keyboard.press('Tab');
    await expect(handle).toBeFocused();
    expect(await focusRings()).toMatchObject({
      isPointer: false,
      hitOutline: 'none',
      gripOutline: 'solid',
      gripOutlineWidth: '2px',
    });
  });

  test.describe('coarse pointer seam slider', () => {
    test.use({ hasTouch: true, isMobile: true, viewport: { width: 390, height: 844 } });

    test('widens hit strip to 44px on coarse pointers and drags by touch without stuck focus ring (Browser Mode)', async ({
      page,
    }, testInfo) => {
      test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

      await page.goto('/');
      const frame = page.locator('[data-wipe-frame]');
      const handle = page.locator('[data-wipe-handle]');
      const grip = handle.locator('.seam-grip');

      const hitWidth = await handle.evaluate((el) => getComputedStyle(el).width);
      expect(hitWidth).toBe('44px');

      const paperBox = (await frame.boundingBox())!;
      const gripBox = (await grip.boundingBox())!;
      const startX = Math.round(gripBox.x + gripBox.width / 2);
      const startY = Math.round(gripBox.y + gripBox.height / 2);
      const endX = Math.round(startX - paperBox.width * 0.15);

      const cdp = await page.context().newCDPSession(page);
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchStart',
        touchPoints: [{ x: startX, y: startY, id: 1 }],
      });
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchMove',
        touchPoints: [{ x: endX, y: startY, id: 1 }],
      });
      await cdp.send('Input.dispatchTouchEvent', {
        type: 'touchEnd',
        touchPoints: [],
      });

      const afterTouch = await handle.evaluate((el) => ({
        value: Number(el.getAttribute('aria-valuenow')),
        gripOutline: getComputedStyle(el.querySelector('.seam-grip')!).outlineStyle,
      }));
      expect(afterTouch.value).toBeCloseTo(35, 0);
      expect(afterTouch.gripOutline).toBe('none');
    });
  });

  test('hero stage rests still at 50 % with no animation at rest or under reduced motion (Browser Mode)', async ({
    page,
  }, testInfo) => {
    test.skip(testInfo.project.name !== 'browser-wasm', 'Landing page is hosted on web/Cloudflare Pages');

    for (const reducedMotion of ['no-preference', 'reduce'] as const) {
      await page.emulateMedia({ reducedMotion });
      await page.clock.install();
      await page.goto('/');
      const stage = page.locator('[data-wipe]');
      const handle = page.locator('[data-wipe-handle]');
      await page.clock.runFor(5_000);
      const rest = await stage.evaluate((el) => ({
        wipe: getComputedStyle(el).getPropertyValue('--wipe').trim(),
        animations: el.getAnimations().length,
      }));
      expect(rest, `reducedMotion=${reducedMotion}`).toEqual({ wipe: '50%', animations: 0 });
      await expect(handle).toHaveAttribute('aria-valuenow', '50');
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

    const topBorder = await page.evaluate(() => getComputedStyle(document.body).borderTopWidth);
    expect(topBorder).toBe('0px');

    await page.locator('label.theme').click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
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
