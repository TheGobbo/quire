import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { expect, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf, extractZipEntries } from './fixtures';
import {
  chooseExport,
  dismissVisibleNotices,
  expectBackLayerReleased,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openOptionsSection,
  openStudio,
  openTab,
  readDownloadBuffer,
  settleRibbon,
} from './helpers';

interface AuditReport {
  clippedControls: Array<{ testId: string | null; reason: string; text: string }>;
  horizontalOverflows: Array<{ testId: string | null; scrollWidth: number; clientWidth: number }>;
  contrastIssues: Array<{ testId: string | null; ratio: number }>;
  overlappingControls: Array<{ a: string | null; b: string | null }>;
  occludedControls: Array<{ testId: string | null; coveredBy: string | null }>;
  runtimeErrors: string[];
}

async function auditLayout(page: Page): Promise<AuditReport> {
  await settleRibbon(page);
  return page.evaluate(() => {
    const bridge = (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } })
      .__quireAgent;
    return bridge.auditLayout();
  });
}

function expectCleanAudit(report: AuditReport, label: string) {
  expect(report.clippedControls, `${label} clipped`).toEqual([]);
  expect(report.horizontalOverflows, `${label} overflow`).toEqual([]);
  expect(report.contrastIssues, `${label} contrast`).toEqual([]);
  expect(report.overlappingControls, `${label} overlaps`).toEqual([]);
  expect(report.occludedControls, `${label} occluded`).toEqual([]);
  expect(report.runtimeErrors, `${label} errors`).toEqual([]);
}

test.describe('Exit Doors manuscript export (EPUB, DOCX, Markdown, Typst)', () => {
  test('exports all 4 formats from ribbon and Command Palette, verifies archives, and surfaces Export Report + Copy', async ({
    page,
    context,
  }) => {
    try {
      await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    } catch {
      // Non-Chromium engines ignore clipboard permission grants.
    }

    await openStudio(page, { width: 1366, height: 768 });
    const sample = buildSampleEpub({
      title: 'Exit Doors Proof',
      chapters: 3,
      paragraphsPerChapter: 4,
    });
    await importEpubFromWelcome(page, 'exit-doors-proof.epub', sample, 'Exit Doors Proof');

    await page.keyboard.press('Control+k');
    await page.getByTestId('command-palette-input').fill('Format Guide');
    await page.getByTestId('palette-item-format-guide').click();
    await expect(page.getByTestId('welcome-format-guide')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('welcome-format-guide')).toBeHidden();

    // 1. Open from File ribbon and export Clean EPUB 3.3.
    await openTab(page, 'file');
    const ribbonBtn = page.getByTestId('ribbon-export');
    await expect(ribbonBtn).toBeEnabled();
    await ribbonBtn.click();

    const dialog = page.getByTestId('export-manuscript-dialog');
    await expect(dialog).toBeVisible();
    // Six choices of one size, two to a row.
    const cards = await dialog.getByTestId(/^export-format-/).evaluateAll((els) =>
      els.map((el) => {
        const r = el.getBoundingClientRect();
        return { x: Math.round(r.x), y: Math.round(r.y), size: `${Math.round(r.width)}x${Math.round(r.height)}` };
      }),
    );
    expect(cards).toHaveLength(6);
    expect(new Set(cards.map((c) => c.size)).size, 'one card size').toBe(1);
    expect(new Set(cards.map((c) => c.x)).size, 'two columns').toBe(2);
    expect(new Set(cards.map((c) => c.y)).size, 'three rows').toBe(3);
    await expect(page.getByTestId('export-format-epub')).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('export-scope-control')).toBeVisible();
    await expect(page.getByTestId('export-opt-include-excluded')).toBeVisible();
    await expect(page.getByTestId('export-opt-include-hidden')).toBeVisible();

    const [epubDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(epubDownload.suggestedFilename()).toMatch(/\.epub$/i);
    const epubBytes = await readDownloadBuffer(epubDownload);
    // OCF strict mimetype check: stored first at offset 30 with zero extra field bytes.
    expect(epubBytes.subarray(0, 4)).toEqual(Buffer.from([0x50, 0x4b, 0x03, 0x04]));
    expect(epubBytes[28]).toBe(0);
    expect(epubBytes[29]).toBe(0);
    expect(epubBytes.subarray(30, 38).toString('ascii')).toBe('mimetype');
    const epubEntries = extractZipEntries(epubBytes);
    const epubNames = epubEntries.map((e) => e.name);
    expect(epubNames[0]).toBe('mimetype');
    expect(epubEntries[0]!.data.toString('ascii')).toBe('application/epub+zip');
    expect(epubNames).toContain('META-INF/container.xml');
    expect(epubNames).toContain('OEBPS/content.opf');
    expect(epubNames).toContain('OEBPS/nav.xhtml');
    expect(epubNames.some((n) => n.startsWith('OEBPS/images/'))).toBe(true);
    // Zero-warning export closes the dialog cleanly.
    await expect(dialog).toHaveCount(0);

    // 2. Open via Command Palette and export Styled .docx.
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('Export Manuscript');
    await page.getByTestId('palette-item-export').click();
    await expect(dialog).toBeVisible();

    await page.getByTestId('export-format-docx').click();
    await expect(page.getByTestId('export-format-docx')).toHaveAttribute('aria-checked', 'true');
    const [docxDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(docxDownload.suggestedFilename()).toMatch(/\.docx$/i);
    const docxBytes = await readDownloadBuffer(docxDownload);
    expect(docxBytes.subarray(0, 4)).toEqual(Buffer.from([0x50, 0x4b, 0x03, 0x04]));
    const docxNames = extractZipEntries(docxBytes).map((e) => e.name);
    expect(docxNames).toContain('[Content_Types].xml');
    expect(docxNames).toContain('_rels/.rels');
    expect(docxNames).toContain('word/document.xml');
    expect(docxNames).toContain('word/styles.xml');
    expect(docxNames.some((n) => n.startsWith('word/media/'))).toBe(true);
    await expect(dialog).toHaveCount(0);

    // 3a. Export Clean Markdown with bundled images (.zip containing manuscript.md + images/*).
    await ribbonBtn.click();
    await expect(dialog).toBeVisible();
    await page.getByTestId('export-format-markdown').click();
    await expect(page.getByTestId('export-opt-bundle-images')).toBeVisible();
    const [mdZipDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(mdZipDownload.suggestedFilename()).toMatch(/\.zip$/i);
    const mdZipEntries = extractZipEntries(await readDownloadBuffer(mdZipDownload));
    const mdEntry = mdZipEntries.find((e) => e.name === 'manuscript.md');
    expect(mdEntry).toBeDefined();
    expect(mdEntry!.data.toString('utf8')).toMatch(/^---\n/);
    expect(mdZipEntries.some((e) => e.name.startsWith('images/'))).toBe(true);
    await expect(dialog).toHaveCount(0);

    // 3b. Export single-file Markdown (bundleImages = off) -> triggers Export Report + Copy button.
    await ribbonBtn.click();
    await expect(dialog).toBeVisible();
    await page.getByTestId('export-format-markdown').click();
    await page.getByTestId('export-opt-bundle-images').click();
    const [mdSingleDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(mdSingleDownload.suggestedFilename()).toMatch(/\.md$/i);
    const mdText = (await readDownloadBuffer(mdSingleDownload)).toString('utf8');
    expect(mdText).toMatch(/^---\n/);
    expect(mdText).toContain('Exit Doors Proof');

    // Dialog stays open when structured export notes are returned.
    const reportCard = page.getByTestId('export-manuscript-report');
    await expect(reportCard).toBeVisible();
    await expect(reportCard).toContainText(/image/i);

    const copyBtn = page.getByTestId('export-manuscript-copy-report');
    await expect(copyBtn).toBeVisible();
    await copyBtn.click();
    await expect(copyBtn).toContainText(/copied/i);
    const clipText = await page.evaluate(async () => {
      try {
        return await navigator.clipboard.readText();
      } catch {
        return null;
      }
    });
    if (clipText !== null) {
      expect(clipText).toContain('Exit Doors Proof');
    }

    // Plain HTTP may only have the temporary-textarea copy path.
    await page.evaluate(() => Object.defineProperty(navigator, 'clipboard', { value: undefined }));
    await copyBtn.press('Enter');
    await expect(copyBtn).toBeFocused();
    const submit = page.getByTestId('export-manuscript-submit');
    await submit.evaluate((button) => {
      document.addEventListener('copy', () => button.focus(), { once: true });
    });
    await copyBtn.press('Enter');
    await expect(submit).toBeFocused();

    // 4. Switch to Self-Contained Typst Source (.zip): scope locks to single physical volume.
    await page.getByTestId('export-format-typst_bundle').click();
    await expect(page.getByTestId('export-scope-typst-note')).toBeVisible();
    await expect(page.getByTestId('export-scope-control')).toHaveCount(0);
    const runtime = await page.evaluate(() => window.__quireAgent.getCraftTelemetry().runtime);
    if (runtime === 'local_native') {
      await expect(page.getByTestId('export-opt-system-fonts')).toBeVisible();
    } else {
      await expect(page.getByTestId('export-opt-system-fonts')).toHaveCount(0);
    }
    await expect(page.getByTestId('export-opt-include-hidden')).toHaveCount(0);
    await expect(reportCard).toHaveCount(0);

    const [typstDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(typstDownload.suggestedFilename()).toMatch(/\.zip$/i);
    const typstEntries = extractZipEntries(await readDownloadBuffer(typstDownload));
    const typstNames = typstEntries.map((e) => e.name);
    expect(typstNames).toContain('main.typ');
    expect(typstNames).toContain('README.txt');
    expect(typstNames).toContain('fonts/LICENSE-Liberation.txt');
    expect(typstNames.some((n) => n.startsWith('assets/'))).toBe(true);
    const readme = typstEntries.find((e) => e.name === 'README.txt')!.data.toString('utf8');
    expect(readme).toContain('0.15.1');
  });

  test('only an opted-in Word file contains generated pages, running heads and Contents fields', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page);
    const title = 'Two Word editions';
    await importEpubFromWelcome(page, 'editions.epub', buildSampleEpub({ title, chapters: 2 }), title);
    const id = (name: string) => page.getByTestId(name);
    await openTab(page, 'design');
    await id('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await id('switch-toc-enabled').click();
    await expect(id('book-preview-toc-heading')).toBeVisible();
    await id('typeset-craft-dialog').getByRole('button', { name: 'Close Book Options' }).click();

    const layout = id('export-opt-book-layout');
    const dialog = id('export-manuscript-dialog');
    for (const exit of ['cancel', 'escape'] as const) {
      await chooseExport(page, 'docx');
      await expect(layout).not.toBeChecked();
      await layout.click();
      await expect(layout).toBeChecked();
      if (exit === 'cancel') await id('export-manuscript-close').click();
      else await page.keyboard.press('Escape');
      await expect(dialog).toBeHidden();
    }

    for (const include of [true, false]) {
      const submit = await chooseExport(page, 'docx');
      await expect(layout).toHaveAccessibleName('Include book layout');
      await expect(layout).not.toBeChecked();
      await layout.click();
      await expect(layout).toBeChecked();
      if (!include) await layout.click();
      await expect(layout).toBeChecked({ checked: include });
      const [download] = await Promise.all([page.waitForEvent('download'), submit.click()]);
      await expect(dialog).toBeHidden();
      const entries = extractZipEntries(await readDownloadBuffer(download));
      const xml = (path: string) => entries.find(({ name }) => name === path)!.data.toString('utf8');
      const document = xml('word/document.xml');
      expect(document).toContain('Folio 1');
      const margins = entries.filter(({ name }) => /^word\/(header|footer)\d+\.xml$/.test(name));
      expect(margins.some(({ name }) => name.startsWith('word/header'))).toBe(include);
      expect(margins.some(({ data }) => data.includes(' PAGE '))).toBe(include);
      expect(document.includes('<w:headerReference')).toBe(include);
      expect(document.includes(' TOC ')).toBe(include);
      expect(xml('word/settings.xml').includes('<w:updateFields')).toBe(include);
      expect(xml('word/styles.xml').includes('QuireGeneratedHeader')).toBe(include);
    }
  });

  test('DOCX guidance keeps the keyboard target in view on a short screen', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 844, height: 390 });
    const title = 'A short screen';
    await importEpubFromWelcome(page, 'screen.epub', buildSampleEpub({ title, chapters: 2 }), title);
    await openTab(page, 'file');
    await page.getByTestId('ribbon-export').click();
    await page.getByTestId('export-format-epub').press('ArrowRight');
    const card = page.getByTestId('export-format-docx');
    await expect(card).toBeFocused();
    await expect(card).toBeInViewport({ ratio: 1 });
    const layout = page.getByTestId('export-opt-book-layout');
    await layout.press('Space');
    await expect(layout).toBeChecked();
    await expect(layout).toBeFocused();
    await expect(layout).toBeInViewport({ ratio: 1 });
  });

  test('each new export report scrolls into the phone sheet without taking keyboard focus', async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem('quire.locale', 'de'));
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 320, height: 640 });
    const title = 'Folio'.repeat(14);
    await importEpubFromWelcome(page, 'folio.epub', buildSampleEpub({ title, chapters: 2 }), title);
    const id = (name: string) => page.getByTestId(name);
    await id('ribbon-tab-file').click();
    await id('ribbon-export').click();
    await id('export-format-markdown').click();
    const scopeEdge = await id('export-scope-control').evaluate((el) => el.getBoundingClientRect().right);
    for (const group of [/^export-format-/, /^export-opt-/]) {
      const edges = await id('export-manuscript-dialog')
        .getByTestId(group)
        .evaluateAll((controls) => controls.map((el) => el.getBoundingClientRect().right));
      expect(edges.length, String(group)).toBeGreaterThan(0);
      for (const edge of edges) expect(Math.abs(edge - scopeEdge), String(group)).toBeLessThanOrEqual(1);
    }
    await id('export-opt-bundle-images').click();
    const submit = id('export-manuscript-submit');
    const report = id('export-manuscript-report');
    const exportAndCheck = async () => {
      const [download] = await Promise.all([page.waitForEvent('download'), submit.press('Enter')]);
      await expect(report).toBeInViewport({ ratio: 0.99 });
      const lastNote = report.getByRole('listitem').last();
      expect(await lastNote.evaluate((el) => {
        const { left, width, bottom } = el.getBoundingClientRect();
        return el.contains(document.elementFromPoint(left + width / 2, bottom - 1));
      }), 'no receipt covers the last note').toBe(true);
      const filename = download.suggestedFilename();
      await expect(report).toContainText(filename);
      expect(await id('toast-stack').innerText()).not.toContain(filename);
      await expect(submit).toBeFocused();
    };
    await exportAndCheck();
    await id('export-format-epub').click();
    await expect(report).toBeHidden();
    await id('export-format-markdown').click();
    await exportAndCheck();
  });

  test('the excluded count matches the chapters restored to EPUB beyond the loaded outline', async ({ page }) => {
    await openStudio(page);
    const title = 'Long manuscript';
    const sample = buildSampleEpub({ title, chapters: 240, paragraphsPerChapter: 1, includeBoilerplate: true });
    await importEpubFromWelcome(page, 'long.epub', sample, title);
    await expect(page.getByTestId('btn-load-more-nodes')).toHaveCount(1);
    await openTab(page, 'file');

    const exportCount = async (includeExcluded: boolean) => {
      await page.getByTestId('ribbon-export').click();
      const dialog = page.getByTestId('export-manuscript-dialog');
      await expect(dialog).toContainText('Include 2 excluded chapters');
      if (includeExcluded) await dialog.getByTestId('export-opt-include-excluded').click();
      const [download] = await Promise.all([
        page.waitForEvent('download'),
        dialog.getByTestId('export-manuscript-submit').click(),
      ]);
      await expect(dialog).toBeHidden();
      const entries = extractZipEntries(await readDownloadBuffer(download));
      return entries.filter(({ name }) => name.startsWith('OEBPS/text/') && name.endsWith('.xhtml')).length;
    };

    const printed = await exportCount(false);
    expect(printed).toBe(240);
    expect(await exportCount(true)).toBe(printed + 2);
  });

  test('an imported PDF exports only its .quire file, from the ribbon and Command Palette', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    const pdf = buildSamplePdf({ title: 'Fixed Plate Proof', pages: 8 });
    await importPdfFromWelcome(page, 'fixed-plate.pdf', pdf, 'Fixed Plate Proof');
    const dialog = page.getByTestId('export-manuscript-dialog');
    const card = (choice: string) => dialog.getByTestId(`export-format-${choice}`);

    await openTab(page, 'file');
    await expect(page.getByTestId('ribbon-export')).toBeEnabled();
    await page.getByTestId('ribbon-export').click();
    await expect(dialog).toBeVisible();
    await expect(card('quire')).toHaveAttribute('aria-checked', 'true');
    await expect(card('quire')).not.toHaveAttribute('aria-disabled', 'true');
    for (const choice of ['reading_pdf', 'epub', 'docx', 'markdown', 'typst_bundle']) {
      await expect(card(choice), choice).toHaveAttribute('aria-disabled', 'true');
      expect((await card(choice).getAttribute('data-q-tip'))?.toLowerCase(), choice).toContain('pdf');
    }
    await card('epub').click({ force: true });
    await card('quire').press('ArrowRight');
    await expect(card('quire')).toHaveAttribute('aria-checked', 'true');
    await expect(dialog.getByTestId(/^export-(opt|scope)-/)).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();

    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('Export Manuscript');
    await page.getByTestId('palette-item-export').click();
    await expect(card('quire')).toHaveAttribute('aria-checked', 'true');
    const [download] = await Promise.all([
      page.waitForEvent('download'),
      dialog.getByTestId('export-manuscript-submit').click(),
    ]);
    expect(download.suggestedFilename()).toMatch(/\.quire$/);
    await expect(dialog).toBeHidden();
  });

  test('passes auditLayout across Light, Dark, and German at 1366x768, 1024x768, and 390x844', async ({
    page,
  }) => {
    const shotsDir = process.env.QUIRE_SHOTS_DIR;
    await openStudio(page, { width: 1366, height: 768 });
    const sample = buildSampleEpub({
      title: 'Audit Codex',
      chapters: 2,
      paragraphsPerChapter: 3,
    });
    await importEpubFromWelcome(page, 'audit-codex.epub', sample, 'Audit Codex');

    await openTab(page, 'file');
    await page.getByTestId('ribbon-export').click();
    const dialog = page.getByTestId('export-manuscript-dialog');
    await expect(dialog).toBeVisible();

    // Trigger single-file Markdown export once so the Export Report card is also audited.
    await page.getByTestId('export-format-markdown').click();
    await page.getByTestId('export-opt-bundle-images').click();
    await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('export-manuscript-submit').click(),
    ]);
    await expect(page.getByTestId('export-manuscript-report')).toBeVisible();

    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      for (const vp of [
        { width: 1366, height: 768 },
        { width: 1024, height: 768 },
        { width: 390, height: 844 },
      ]) {
        await page.setViewportSize(vp);
        await expect(dialog).toBeVisible();
        if (shotsDir && (vp.width === 1366 || vp.width === 390)) {
          const kind = vp.width <= 640 ? 'phone' : 'desktop';
          await page.screenshot({ path: `${shotsDir}/export-manuscript-en-${kind}-${theme}.png` });
        }
        expectCleanAudit(await auditLayout(page), `en ${theme} @ ${vp.width}x${vp.height}`);
      }
    }

    // German (`de`) audit across desktop, compact, and phone viewports.
    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'de');
      document.documentElement.dataset.theme = 'light';
    });
    await page.reload();
    await page.setViewportSize({ width: 1366, height: 768 });
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await importEpubFromWelcome(page, 'audit-codex-de.epub', sample, 'Audit Codex');
    await openTab(page, 'file');
    await page.getByTestId('ribbon-export').click();
    await expect(dialog).toBeVisible();

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await expect(dialog).toBeVisible();
      if (shotsDir && (vp.width === 1366 || vp.width === 390)) {
        const kind = vp.width <= 640 ? 'phone' : 'desktop';
        await page.screenshot({ path: `${shotsDir}/export-manuscript-de-${kind}-light.png` });
      }
      expectCleanAudit(await auditLayout(page), `de light @ ${vp.width}x${vp.height}`);
    }

    await page.emulateMedia({ reducedMotion: 'no-preference' });
  });
});

test.describe('Format help on touch screens', () => {
  test.use({ hasTouch: true });

  test('choosing Word keeps the format cards in place until the layout switch changes', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 320, height: 640 });
    const title = 'Pocket edition';
    await importEpubFromWelcome(page, 'pocket.epub', buildSampleEpub({ title, chapters: 2 }), title);
    await dismissVisibleNotices(page);
    await openTab(page, 'file');
    await page.getByTestId('ribbon-export').tap();
    const first = page.getByTestId('export-format-quire');
    const word = page.getByTestId('export-format-docx');
    await expect(first).toBeInViewport({ ratio: 1 });
    await word.tap();
    await expect(word).toBeChecked();
    await expect(first).toBeInViewport({ ratio: 1 });
    const layout = page.getByTestId('export-opt-book-layout');
    const note = page.getByTestId('export-manuscript-note');
    for (const checked of [true, false]) {
      await layout.tap();
      await expect(layout).toBeChecked({ checked });
      await expect(note).toBeInViewport({ ratio: 1 });
    }
  });

  for (const { code: locale } of SUPPORTED_LOCALES) {
    test(`DOCX and its Format Guide keep the selection and fit at each width in ${locale}`, async ({ page }) => {
      await page.addInitScript((code) => localStorage.setItem('quire.locale', code), locale);
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await openStudio(page, { width: 1366, height: 768 });
      const title = 'Format Guide';
      await importEpubFromWelcome(page, 'guide.epub', buildSampleEpub({ title, chapters: 2 }), title);
      await dismissVisibleNotices(page);
      const id = (name: string) => page.getByTestId(name);
      await openTab(page, 'file');
      await id('ribbon-export').click();
      await id('export-format-docx').click();
      const note = id('export-manuscript-note');
      await expect(note).toContainText('PDF');
      await expect(note).toContainText('Typst');
      const layout = id('export-opt-book-layout');
      const layoutLabel = await layout.getAttribute('aria-label');
      const button = id('export-manuscript-format-guide');
      const guide = id('welcome-format-guide');
      for (const width of [1366, 1024, 390]) {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 768 });
        for (const theme of ['light', 'dark']) {
          await page.evaluate((value) => { document.documentElement.dataset.theme = value; }, theme);
          const where = `${locale} ${theme} at ${width}`;
          await expect(button).toBeInViewport({ ratio: 1 });
          await expect(id('export-manuscript-submit')).toBeInViewport({ ratio: 1 });
          await expect(layout).not.toBeChecked();
          await layout.click();
          await expect(layout).toBeChecked();
          await expect(note).toContainText('LibreOffice');
          await expect(note).toBeInViewport({ ratio: 1 });
          await expect(layout).toBeInViewport({ ratio: 1 });
          expectCleanAudit(await auditLayout(page), `book layout ${where}`);
          await button.click();
          await expect(guide).toBeVisible();
          await expect(guide.getByRole('heading', { level: 3 })).toHaveCount(2);
          await expect(guide).toContainText('LibreOffice');
          await expect(guide).toContainText(layoutLabel!);
          expectCleanAudit(await auditLayout(page), `guide ${where}`);
          if (width === 390 && theme === 'dark') await page.goBack();
          else await page.keyboard.press('Escape');
          await expect(guide).toHaveCount(0);
          await expect(button).toBeFocused();
          await expect(id('export-format-docx')).toHaveAttribute('aria-checked', 'true');
          await expect(layout).toBeChecked();
          await layout.click();
          await expect(layout).not.toBeChecked();
          await expect(note).toContainText('Typst');
          await expect(note).toBeInViewport({ ratio: 1 });
          await expect(layout).toBeInViewport({ ratio: 1 });
          expectCleanAudit(await auditLayout(page), `clean DOCX ${where}`);
        }
      }
      await page.keyboard.press('Escape');
      await expect(id('export-manuscript-dialog')).toHaveCount(0);
      await expectBackLayerReleased(page);
    });
  }
});
