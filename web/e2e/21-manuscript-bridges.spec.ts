import { expect, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf } from './fixtures';
import {
  dismissVisibleNotices,
  expectBackLayerReleased,
  importEpubFromWelcome,
  importPdfFromWelcome,
  markPrinterChecked,
  openOptionsSection,
  openStudio,
  readDownloadBuffer,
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

async function importMarkdownFromWelcome(page: Page, name: string, markdown: string, title: string) {
  await page.getByTestId('input-import-file').setInputFiles({
    name,
    mimeType: 'text/markdown',
    buffer: Buffer.from(markdown, 'utf8'),
  });
  await expect(page.getByTestId('project-title')).toHaveText(title, { timeout: 30_000 });
}

test.describe('Style & Imposition Presets and Staged Replace Manuscript Source', () => {
  for (const operation of ['split', 'append', 'replace'] as const) {
    test(`${operation} discloses changed print selections and Undo restores both choices`, async ({ page }) => {
      const id = (name: string) => page.getByTestId(name);
      const source = '---\ntitle: The Binding\n---\n# First\n\nOpening.\n\n# Second\n\nEnding.';
      const added = '\n\n# Third\n\nMore text.';
      const file = (text: string) => ({
        name: 'revision.md', mimeType: 'text/markdown', buffer: Buffer.from(text),
      });
      const options = async () => {
        await id('ribbon-tab-impose').click();
        await id('ribbon-impose-options').click();
        await openOptionsSection(page, 'signatures', 'impose-options-dialog');
      };
      await openStudio(page);
      await importMarkdownFromWelcome(page, 'original.md', source, 'The Binding');
      await options();
      const range = id('input-page-range');
      const schedule = id('input-custom-signatures');
      await range.fill('1-2');
      await range.press('Enter');
      await schedule.fill('2, 1');
      await schedule.press('Enter');
      await id('impose-options-close').click();
      await dismissVisibleNotices(page);
      const change = 'Book 1 · Page range and custom signatures reset.';
      if (operation === 'split') {
        await id('ribbon-tab-structure').click();
        await id('ribbon-split-books').click();
        const second = page.getByTestId(/^split-node-/).filter({ hasText: 'Second' }).first();
        await second.hover();
        await second.getByTestId(/^split-here-/).click();
        await expect(id('splits-impact')).toContainText(change);
        await id('confirm-split-books').click();
      } else if (operation === 'append') {
        await id('ribbon-input-append').setInputFiles(file(added));
      } else {
        await id('ribbon-tab-file').click();
        await id('ribbon-replace-source').click();
        await id('replace-source-input').setInputFiles(file(source + added));
        await expect(id('replace-preview-import-warnings')).toContainText(change);
        await id('replace-source-apply').click();
      }
      await expect(id('toast-warn')).toContainText(change);
      await dismissVisibleNotices(page);
      await options();
      await expect(range).toHaveValue('');
      await expect(schedule).toHaveValue('');
      await id('impose-options-close').click();
      await id('btn-undo').click();
      await options();
      await expect(range).toHaveValue('1-2');
      await expect(schedule).toHaveValue(/^2,\s*1$/);
    });
  }

  test('only the latest applicable preset can replace the print setup', async ({ page }) => {
    await openStudio(page, { width: 1024, height: 768 });
    const title = 'Press proof';
    await importPdfFromWelcome(page, 'press.pdf', buildSamplePdf({ title, pages: 16 }), title);
    await markPrinterChecked(page);
    const id = (name: string) => page.getByTestId(name);
    await id('ribbon-tab-file').click();
    await id('ribbon-style-presets').click();
    await id('preset-tab-apply').click();
    const summary = id('preset-apply-summary');
    const apply = id('preset-apply-submit');
    const select = (input: unknown) => id('preset-apply-input').setInputFiles({
      name: 'recipe.json',
      mimeType: 'application/json',
      buffer: Buffer.isBuffer(input) ? input : Buffer.from(JSON.stringify(input)),
    });
    await select({ schema_version: 1, imposition: { format: 'quarto' } });
    await expect(summary).toContainText('Quarto');
    await expect(summary).toContainText(/Sheet .+ mm/);
    await expect(summary).toContainText('Both sides');
    // Printer offsets belong to the book's own printer: the summary never offers them, and the
    // book says it keeps its own.
    await expect(summary).not.toContainText('Back ΔX');
    await expect(id('preset-kept')).toContainText('Printer check: Paper middle and Back');
    await expect(id('preset-apply-dropzone')).toContainText('defaults');
    await expect(apply).toBeEnabled();

    // Hold one actual drop in flight while replacing it with a different file.
    const release = await id('preset-apply-dropzone').evaluateHandle((zone) => {
      const file = new File(['{"schema_version":1,"name":"Stale","paper_caliper_mm":0.1}'], 'slow.json');
      const read = file.arrayBuffer.bind(file);
      let finish!: () => void;
      const gate = new Promise<void>((resolve) => { finish = resolve; });
      file.arrayBuffer = async () => { await gate; return read(); };
      const transfer = new DataTransfer();
      transfer.items.add(file);
      zone.dispatchEvent(new DragEvent('drop', { dataTransfer: transfer, bubbles: true, cancelable: true }));
      return finish;
    });
    await expect(id('preset-apply-dropzone')).toContainText('slow.json');
    await expect(apply).toBeDisabled();
    await expect(summary).toHaveCount(0);
    await select({
      schema_version: 2, name: 'Current',
      layout: { font_family: 'Ignored typeface' },
      imposition: { duplex_mode: 'fronts_only', flip_edge: 'unknown_edge', back_offset_x_mm: 1.25 },
    });
    await expect(summary).toContainText('Fronts only');
    await expect(summary).not.toContainText('Back ΔX');
    await expect(id('preset-kept')).toContainText('Printer check: Paper middle and Back');
    await expect(summary).toContainText('unknown_edge');
    await expect(summary).not.toContainText('Ignored typeface');
    await release.evaluate((finish) => finish());
    await expect(summary).toContainText('Current');
    for (const invalid of [
      { schema_version: 1, name: 'Ink', sheets: [{}] },
      { schema_version: 1, layout: { font_size_pt: 12 } },
      { schema_version: 1, imposition: { unknown: true } },
      { schema_version: 1, imposition: { sheet_width_mm: 1 } },
      Buffer.from('{"schema_version":1,"paper_caliper_mm":0.1,"schema_version":1}'),
      Buffer.from([0xff, 0xfe]),
    ]) {
      await select(invalid);
      await expect(id('preset-apply-error')).toBeVisible();
      await expect(summary).toHaveCount(0);
      await expect(apply).toBeDisabled();
    }
    await id('preset-dialog-close').click();
    await expect(id('preset-dialog')).toHaveCount(0);
    await id('ribbon-tab-impose').click();
    await expect(id('select-impose-format')).toContainText('Folio');
  });

  test('a preset names the print settings a book keeps before and after Apply', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 768 });
    const title = 'Kept press proof';
    await importPdfFromWelcome(page, 'kept.pdf', buildSamplePdf({ title, pages: 16 }), title);
    const id = (name: string) => page.getByTestId(name);
    const options = async () => {
      await id('ribbon-tab-impose').click();
      await id('ribbon-impose-options').click();
      await openOptionsSection(page, 'signatures', 'impose-options-dialog');
    };
    const load = async () => {
      await id('ribbon-tab-file').click();
      await id('ribbon-style-presets').click();
      await id('preset-tab-apply').click();
      await id('preset-apply-input').setInputFiles({
        name: 'four.json',
        mimeType: 'application/json',
        buffer: Buffer.from('{"schema_version":1,"name":"Four","imposition":{"sheets_per_signature":4}}'),
      });
    };

    // A book without settings of its own takes the preset whole.
    await load();
    await expect(id('preset-apply-summary')).toContainText('4 sh/sig');
    await expect(id('preset-kept')).toHaveCount(0);
    await id('preset-dialog-close').click();
    await page.getByRole('button', { name: 'Discard', exact: true }).click();

    await options();
    const range = id('input-page-range');
    const schedule = id('input-custom-signatures');
    await range.fill('1-12');
    await range.press('Enter');
    await schedule.fill('2, 1');
    await schedule.press('Enter');
    await id('impose-options-close').click();
    await dismissVisibleNotices(page);

    await load();
    const kept = id('preset-kept');
    await expect(kept).toContainText('2, 1');
    await expect(kept).toContainText('1-12');
    await expect(id('preset-apply-summary')).not.toContainText('sh/sig');
    await id('preset-apply-submit').click();
    await expect(id('preset-dialog-close')).toHaveText('Close');
    await expect(kept).toContainText('2, 1');
    await expect(kept).toContainText('1-12');
    expectCleanAudit(await auditLayout(page), 'preset with kept settings');
    await id('preset-dialog-close').click();
    await options();
    await expect(range).toHaveValue('1-12');
    await expect(schedule).toHaveValue(/^2,\s*1$/);
  });

  test('exports and applies .quire-preset.json across literary RTL and pre-typeset PDF books with Preset Report', async ({
    page,
    context,
  }) => {
    try {
      await context.grantPermissions(['clipboard-read', 'clipboard-write']);
    } catch {
      // Non-Chromium engines ignore clipboard permission grants.
    }

    await openStudio(page, { width: 1366, height: 768 });
    const srcMd = [
      '---',
      'title: House Source',
      '---',
      '# Opening Chapter',
      '',
      'Prose configured for our reusable house style.',
      '',
    ].join('\n');
    await importMarkdownFromWelcome(page, 'house-source.md', srcMd, 'House Source');

    // Customize typography (font size -> 12 pt) and imposition (format -> Quarto).
    await page.getByTestId('ribbon-tab-typeset').click();
    const fontSizeInput = page.getByTestId('input-font-size');
    await fontSizeInput.fill('12');
    await fontSizeInput.press('Enter');
    await expect(fontSizeInput).toHaveValue('12');

    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await expect(page.getByTestId('select-impose-format')).toContainText(/Quarto/);

    // 1. Export portable preset from File ribbon (opt-in direction included).
    await page.getByTestId('ribbon-tab-file').click();
    const presetBtn = page.getByTestId('ribbon-style-presets');
    await expect(presetBtn).toBeEnabled();
    await presetBtn.click();

    const presetDialog = page.getByTestId('preset-dialog');
    await expect(presetDialog).toBeVisible();
    await page.getByTestId('preset-export-name').fill('House Quarto');
    await page.getByTestId('preset-export-description').fill('A5 trade quarto house style');
    await page.getByTestId('preset-export-include-direction').click();

    const [presetDownload] = await Promise.all([
      page.waitForEvent('download'),
      page.getByTestId('preset-export-submit').click(),
    ]);
    expect(presetDownload.suggestedFilename()).toMatch(/\.quire-preset\.json$/i);
    const exportedJsonText = (await readDownloadBuffer(presetDownload)).toString('utf8');
    const exportedObj = JSON.parse(exportedJsonText) as Record<string, unknown>;
    expect(exportedObj.schema_version).toBe(1);
    expect(exportedObj.name).toBe('House Quarto');
    expect((exportedObj.layout as Record<string, unknown>).font_size_pt).toBe(12);
    expect((exportedObj.imposition as Record<string, unknown>).format).toBe('quarto');
    expect(exportedObj.direction).toEqual({
      text_direction: 'ltr',
      page_direction: 'ltr',
    });
    expect(exportedJsonText).not.toContain('House Source');
    await expect(presetDialog).toHaveCount(0);

    // Prepare a preset copy referencing an uninstalled font so the Preset Report card surfaces.
    const presetWithMissingFont = JSON.stringify(
      {
        ...exportedObj,
        layout: {
          ...(exportedObj.layout as Record<string, unknown>),
          font_family: 'Uninstalled House Serif',
        },
      },
      null,
      2,
    );

    // 2. Open a fresh book, set it to RTL binding direction, then apply the LTR preset WITHOUT
    //    checking `apply_direction`: typography & imposition apply while RTL survives!
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const dstMd = [
      '---',
      'title: Target Codex',
      '---',
      '# Chapter One',
      '',
      'Fresh manuscript starting from default settings.',
      '',
    ].join('\n');
    await importMarkdownFromWelcome(page, 'target-codex.md', dstMd, 'Target Codex');

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await openOptionsSection(page, 'pages');
    await page.getByTestId('select-page-direction').click();
    await page.getByRole('option', { name: /RTL|Right/i }).click();
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().pageDirection))
      .toBe('rtl');
    await page.keyboard.press('Escape');

    // Open Style Presets via Command Palette (Ctrl+K).
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('Style');
    await page.getByTestId('palette-item-style-presets').click();
    await expect(presetDialog).toBeVisible();

    await page.getByTestId('preset-tab-apply').click();
    await page.getByTestId('preset-apply-input').setInputFiles({
      name: 'house-quarto.quire-preset.json',
      mimeType: 'application/json',
      buffer: Buffer.from(presetWithMissingFont, 'utf8'),
    });
    await expect(page.getByTestId('preset-apply-summary')).toBeVisible();
    await expect(page.getByTestId('preset-apply-summary')).toContainText('House Quarto');
    // Direction switch starts unchecked by default even when preset carries direction.
    await expect(page.getByTestId('preset-apply-direction')).toHaveAttribute('aria-checked', 'false');

    await page.getByTestId('preset-apply-submit').click();

    // Missing font note keeps dialog open with Preset Report + Copy Report button.
    const reportCard = page.getByTestId('preset-apply-report');
    await expect(reportCard).toBeVisible();
    await expect(reportCard).toContainText('Uninstalled House Serif');
    const copyBtn = page.getByTestId('preset-apply-copy-report');
    await copyBtn.click();
    await expect(copyBtn).toContainText(/copied/i);

    // RTL direction MUST still be intact when `apply_direction` was left unchecked!
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().pageDirection))
      .toBe('rtl');

    // Now opt-in `preset-apply-direction` and apply again -> direction switches to LTR!
    await page.getByTestId('preset-apply-direction').click();
    await page.getByTestId('preset-apply-submit').click();
    await expect
      .poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().pageDirection))
      .toBe('ltr');
    await page.getByTestId('preset-dialog-close').click();
    await expect(presetDialog).toHaveCount(0);

    // Verify font size transferred (12 pt) and imposition switched to Quarto.
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(page.getByTestId('input-font-size')).toHaveValue('12');
    await page.getByTestId('ribbon-tab-impose').click();
    await expect(page.getByTestId('select-impose-format')).toContainText(/Quarto/);

    // 3. Pre-Typeset PDF parity: Style Presets works on PDF (imposition-only + PDF notice/report).
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const pdf = buildSamplePdf({ title: 'Fixed Plate Proof', pages: 8 });
    await importPdfFromWelcome(page, 'fixed-plate.pdf', pdf, 'Fixed Plate Proof');

    await page.getByTestId('ribbon-tab-file').click();
    await expect(page.getByTestId('ribbon-style-presets')).toBeEnabled();
    await page.getByTestId('ribbon-style-presets').click();
    await expect(presetDialog).toBeVisible();
    await page.getByTestId('preset-tab-apply').click();
    await expect(page.getByTestId('preset-pdf-notice')).toBeVisible();
    await page.getByTestId('preset-apply-input').setInputFiles({
      name: 'house-quarto.quire-preset.json',
      mimeType: 'application/json',
      buffer: Buffer.from(exportedJsonText, 'utf8'),
    });
    await page.getByTestId('preset-apply-submit').click();
    await expect(page.getByTestId('preset-apply-report')).toBeVisible();
    await expect(page.getByTestId('preset-apply-report')).toContainText(/PDF/i);
    await page.getByTestId('preset-dialog-close').click();

    await page.getByTestId('ribbon-tab-impose').click();
    await expect(page.getByTestId('select-impose-format')).toContainText(/Quarto/);
  });

  test('stages, re-stages policies, applies, undoes, discards Replace Source and gates PDF projects', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    const v1Md = [
      '---',
      'title: Revision Chronicle',
      '---',
      '# Chapter One',
      '',
      'Original first chapter prose.',
      '',
      '# Chapter Two',
      '',
      'Original second chapter prose.',
      '',
    ].join('\n');
    const v2Md = [
      '---',
      'title: Revision Chronicle',
      '---',
      '# Chapter One',
      '',
      'Revised first chapter prose.',
      '',
      '# Chapter Two',
      '',
      'Revised second chapter prose.',
      '',
      '# Chapter Three',
      '',
      'Brand new third chapter added in revision two.',
      '',
    ].join('\n');

    await importMarkdownFromWelcome(page, 'v1.md', v1Md, 'Revision Chronicle');
    await expect(page.getByTestId('literary-tree')).toContainText('Chapter Two');
    await expect(page.getByTestId('literary-tree')).not.toContainText('Chapter Three');
    await markPrinterChecked(page);

    // Customize typography so we verify settings survive Replace Source.
    await page.getByTestId('ribbon-tab-typeset').click();
    const fontSizeInput = page.getByTestId('input-font-size');
    await fontSizeInput.fill('11.5');
    await fontSizeInput.press('Enter');
    await expect(fontSizeInput).toHaveValue('11.5');

    // Open Replace Source from File ribbon.
    await page.getByTestId('ribbon-tab-file').click();
    const replaceBtn = page.getByTestId('ribbon-replace-source');
    await expect(replaceBtn).toBeEnabled();
    await replaceBtn.click();

    const dialog = page.getByTestId('replace-source-dialog');
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('replace-source-apply')).toBeDisabled();

    // Without a picked file, a changed heading policy is not a draft: Escape closes at once.
    const policySelect = page.getByTestId('replace-opt-structure-policy');
    await expect(policySelect).toContainText('Auto');
    await policySelect.click();
    await page.getByRole('option', { name: 'Level 2 chapters', exact: true }).click();
    await expect(policySelect).toContainText('Level 2 chapters');
    await page.keyboard.press('Escape');
    await expect(dialog).toHaveCount(0);
    await expect(page.getByTestId('dialog-dirty-guard')).toHaveCount(0);
    await replaceBtn.click();
    await expect(dialog).toBeVisible();
    await expect(policySelect).toContainText('Auto');

    // Stage v2 manuscript and inspect dry-run preview card.
    await page.getByTestId('replace-source-input').setInputFiles({
      name: 'v2.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(v2Md, 'utf8'),
    });

    const preview = page.getByTestId('replace-source-preview');
    await expect(preview).toBeVisible({ timeout: 20_000 });
    await expect(page.getByTestId('replace-preview-chapters')).toContainText('2 → 3');
    await expect(page.getByTestId('replace-preview-splits')).toContainText(/preserved/i);
    await expect(page.getByTestId('replace-preview-added')).toContainText('Chapter Three');

    // Toggle migration policy control -> triggers live re-stage cleanly.
    const preserveNudges = page.getByTestId('replace-opt-preserve-nudges');
    await preserveNudges.click();
    await expect(preserveNudges).toHaveAttribute('aria-checked', 'true');
    await expect(page.getByTestId('replace-source-apply')).toBeEnabled();

    // Each heading policy re-stages the dry run with that policy: one chapter, then three.
    await policySelect.click();
    await page.getByRole('option', { name: 'Single chapter', exact: true }).click();
    await expect(page.getByTestId('replace-preview-chapters')).toContainText('2 → 1');
    await policySelect.click();
    await page.getByRole('option', { name: 'Level 1 chapters', exact: true }).click();
    await expect(policySelect).toContainText('Level 1 chapters');
    await expect(page.getByTestId('replace-preview-chapters')).toContainText('2 → 3');
    await expect(page.getByTestId('replace-source-apply')).toBeEnabled();

    // Apply staged replacement -> v2 chapters render while font size 11.5 pt is preserved!
    await page.getByTestId('replace-source-apply').click();
    await expect(dialog).toHaveCount(0);
    await expect(page.getByTestId('literary-tree')).toContainText('Chapter Three');
    await page.getByTestId('ribbon-tab-typeset').click();
    await expect(page.getByTestId('input-font-size')).toHaveValue('11.5');

    // Craft Inspector records the policy the replacement was imported with. The import summary
    // is not a warning, so a clean book leaves Layout & Binding closed until it is opened.
    await page.getByTestId('status-inspector-toggle').click();
    const warningsHead = page.getByTestId('inspector-tab-warnings');
    await expect(warningsHead).toHaveAttribute('aria-expanded', 'false');
    await warningsHead.click();
    const decision = page.getByTestId('inspector-structure-decision');
    await expect(decision).toContainText('3 chapters');
    await expect(decision).toHaveAttribute('data-q-tip', /Heading policy: Level 1 chapters · .*Chapters: 3/);
    await page.getByTestId('craft-inspector-close').click();

    // Undo restores v1 chapters cleanly!
    await page.getByTestId('btn-undo').click();
    await expect(page.getByTestId('literary-tree')).not.toContainText('Chapter Three');
    await expect(page.getByTestId('literary-tree')).toContainText('Chapter Two');

    // Cancel / Discard via Command Palette leaves v1 untouched.
    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('Replace Manuscript');
    await page.getByTestId('palette-item-replace-source').click();
    await expect(dialog).toBeVisible();
    await page.getByTestId('replace-source-input').setInputFiles({
      name: 'v2.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(v2Md, 'utf8'),
    });
    await expect(preview).toBeVisible({ timeout: 20_000 });
    // A picked manuscript is unsaved input: Cancel asks before dropping it.
    await page.getByTestId('replace-source-cancel').click();
    await dialog.getByTestId('dialog-dirty-discard').click();
    await expect(dialog).toHaveCount(0);
    await expect(page.getByTestId('literary-tree')).not.toContainText('Chapter Three');

    // Pre-Typeset PDF gating: disabled in ribbon with tooltip + hidden in Command Palette.
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const pdf = buildSamplePdf({ title: 'Fixed Plate Proof', pages: 6 });
    await importPdfFromWelcome(page, 'fixed-plate.pdf', pdf, 'Fixed Plate Proof');

    await page.getByTestId('ribbon-tab-file').click();
    await expect(page.getByTestId('ribbon-replace-source')).toBeDisabled();
    const tip = await page.getByTestId('ribbon-replace-source').getAttribute('data-q-tip');
    expect(tip).toBeTruthy();
    expect(tip!.toLowerCase()).toContain('pdf');

    await page.keyboard.press('Control+k');
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await page.getByTestId('command-palette-input').fill('Replace Manuscript');
    await expect(page.getByTestId('palette-item-replace-source')).toHaveCount(0);
  });

  test('passes auditLayout for PresetDialog and ReplaceSourceDialog across Light, Dark, and German at 1366x768, 1024x768, and 390x844', async ({
    page,
  }) => {
    const shotsDir = process.env.QUIRE_SHOTS_DIR;
    await openStudio(page, { width: 1366, height: 768 });
    const sample = buildSampleEpub({
      title: 'Bridge Audit Codex',
      chapters: 2,
      paragraphsPerChapter: 3,
    });
    await importEpubFromWelcome(page, 'bridge-audit.epub', sample, 'Bridge Audit Codex');

    const samplePreset = JSON.stringify({
      schema_version: 1,
      name: 'Audit House Style',
      description: 'Trade A5 preset for visual verification',
      layout: {
        trim_width_mm: 148,
        trim_height_mm: 210,
        font_family: 'Uninstalled Audit Serif',
        font_size_pt: 11,
      },
      imposition: {
        format: 'folio',
        sheets_per_signature: 4,
        sheet_width_mm: 297,
        sheet_height_mm: 210,
      },
      direction: { text_direction: 'ltr', page_direction: 'ltr' },
    });
    const sampleV2Md = [
      '# Chapter 1',
      '',
      'Updated first chapter text.',
      '',
      '# Chapter 2',
      '',
      'Updated second chapter text.',
      '',
      '# Bonus Epilogue',
      '',
      'Extra chapter for dry-run preview verification.',
      '',
    ].join('\n');

    await page.emulateMedia({ reducedMotion: 'reduce' });

    // 1. Audit PresetDialog (Apply tab with summary card + Preset Report visible) in Light & Dark.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-style-presets').click();
    const presetDialog = page.getByTestId('preset-dialog');
    await expect(presetDialog).toBeVisible();
    await page.getByTestId('preset-tab-apply').click();
    await page.getByTestId('preset-apply-input').setInputFiles({
      name: 'audit.quire-preset.json',
      mimeType: 'application/json',
      buffer: Buffer.from(samplePreset, 'utf8'),
    });
    await page.getByTestId('preset-apply-submit').click();
    await expect(page.getByTestId('preset-apply-report')).toBeVisible();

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
        await expect(presetDialog).toBeVisible();
        if (shotsDir && (vp.width === 1366 || vp.width === 390)) {
          const kind = vp.width <= 640 ? 'phone' : 'desktop';
          await page.screenshot({ path: `${shotsDir}/preset-dialog-en-${kind}-${theme}.png` });
        }
        expectCleanAudit(await auditLayout(page), `preset en ${theme} @ ${vp.width}x${vp.height}`);
      }
    }
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.getByTestId('preset-dialog-close').click();
    await expect(presetDialog).toHaveCount(0);

    // 2. Audit ReplaceSourceDialog (with populated dry-run preview card) in Light & Dark.
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-replace-source').click();
    const replaceDialog = page.getByTestId('replace-source-dialog');
    await expect(replaceDialog).toBeVisible();
    await page.getByTestId('replace-source-input').setInputFiles({
      name: 'v2.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(sampleV2Md, 'utf8'),
    });
    await expect(page.getByTestId('replace-source-preview')).toBeVisible({ timeout: 20_000 });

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
        await expect(replaceDialog).toBeVisible();
        if (shotsDir && (vp.width === 1366 || vp.width === 390)) {
          const kind = vp.width <= 640 ? 'phone' : 'desktop';
          await page.screenshot({ path: `${shotsDir}/replace-source-en-${kind}-${theme}.png` });
        }
        expectCleanAudit(await auditLayout(page), `replace en ${theme} @ ${vp.width}x${vp.height}`);
      }
    }
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.getByTestId('replace-source-cancel').click();
    await replaceDialog.getByTestId('dialog-dirty-discard').click();
    await expect(replaceDialog).toHaveCount(0);

    // 3. German (`de`) audit across desktop, compact, and phone viewports for BOTH dialogs.
    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'de');
      document.documentElement.dataset.theme = 'light';
    });
    await expectBackLayerReleased(page);
    await page.reload();
    await page.setViewportSize({ width: 1366, height: 768 });
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await importEpubFromWelcome(page, 'bridge-audit-de.epub', sample, 'Bridge Audit Codex');

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-style-presets').click();
    await expect(presetDialog).toBeVisible();
    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await expect(presetDialog).toBeVisible();
      expectCleanAudit(await auditLayout(page), `preset de light @ ${vp.width}x${vp.height}`);
    }
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.getByTestId('preset-dialog-close').click();

    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-replace-source').click();
    await expect(replaceDialog).toBeVisible();
    await page.getByTestId('replace-source-input').setInputFiles({
      name: 'v2-de.md',
      mimeType: 'text/markdown',
      buffer: Buffer.from(sampleV2Md, 'utf8'),
    });
    await expect(page.getByTestId('replace-source-preview')).toBeVisible({ timeout: 20_000 });
    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await expect(replaceDialog).toBeVisible();
      expectCleanAudit(await auditLayout(page), `replace de light @ ${vp.width}x${vp.height}`);
    }

    await page.emulateMedia({ reducedMotion: 'no-preference' });
  });

  test('reviews a positional chapter match, keeps it, migrates the exclusion on apply, and undoes cleanly', async ({
    page,
  }) => {
    const v1Md = [
      '---',
      'title: Review Ledger',
      '---',
      '# Chapter One',
      '',
      'Opening chapter prose that stays the same.',
      '',
      '# Chapter Two',
      '',
      'The original second chapter prose.',
      '',
      '# Chapter Three',
      '',
      'The original third chapter prose.',
      '',
      '# Chapter Four',
      '',
      'The original fourth chapter prose.',
      '',
      '# Chapter Five',
      '',
      'The original fifth chapter prose.',
      '',
    ].join('\n');
    const v2Md = [
      '---',
      'title: Review Ledger',
      '---',
      '# Chapter One',
      '',
      'Opening chapter prose that stays the same.',
      '',
      '# The Second Act',
      '',
      'A fully rewritten passage that shares nothing with the old second chapter.',
      '',
      '# The Third Act',
      '',
      'A fully rewritten passage that shares nothing with the old third chapter.',
      '',
      '# The Fourth Act',
      '',
      'A fully rewritten passage that shares nothing with the old fourth chapter.',
      '',
      '# The Fifth Act',
      '',
      'A fully rewritten passage that shares nothing with the old fifth chapter.',
      '',
    ].join('\n');
    const shotsDir = process.env.QUIRE_SHOTS_DIR;
    const viewports = [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ];
    const settle = () =>
      page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));

    // Imports v1, excludes Chapters Two..Five (so v2 produces a scrollable 4-row review list),
    // and stages v2; returns Chapter Two's node id.
    const stageReviewScenario = async (): Promise<string> => {
      await importMarkdownFromWelcome(page, 'ledger-v1.md', v1Md, 'Review Ledger');
      const tree = page.getByTestId('literary-tree');
      let ch2Id = '';
      for (const title of ['Chapter Two', 'Chapter Three', 'Chapter Four', 'Chapter Five']) {
        const row = tree.locator('[data-testid^="tree-node-"]', { hasText: title }).first();
        const nodeId = /^tree-node-(\d+)$/.exec((await row.getAttribute('data-testid')) ?? '')?.[1];
        expect(nodeId).toBeTruthy();
        if (title === 'Chapter Two') ch2Id = nodeId!;
        await page.getByTestId(`toggle-exclude-${nodeId}`).click();
        await expect(page.getByTestId(`excluded-badge-${nodeId}`)).toBeVisible();
      }
      await dismissVisibleNotices(page);

      await page.getByTestId('ribbon-tab-file').click();
      await page.getByTestId('ribbon-replace-source').click();
      await expect(page.getByTestId('replace-source-dialog')).toBeVisible();
      await page.getByTestId('replace-source-input').setInputFiles({
        name: 'ledger-v2.md',
        mimeType: 'text/markdown',
        buffer: Buffer.from(v2Md, 'utf8'),
      });
      await expect(page.getByTestId('replace-preview-review')).toBeVisible({ timeout: 20_000 });
      return ch2Id;
    };

    const preview = page.getByTestId('replace-source-preview');
    const reviewRow = page.getByTestId('replace-review-row-0');
    const keep = page.getByTestId('replace-review-keep-0');
    const drop = page.getByTestId('replace-review-drop-0');

    await openStudio(page, { width: 1366, height: 768 });
    await page.emulateMedia({ reducedMotion: 'reduce' });
    const nodeId = await stageReviewScenario();

    // All 4 uncorroborated pairings default to Drop, so only Chapter One matches.
    await expect(reviewRow).toContainText('Chapter Two → The Second Act');
    await expect(page.getByTestId('replace-review-row-3')).toContainText(
      'Chapter Five → The Fifth Act',
    );
    await expect(drop).toHaveAttribute('aria-checked', 'true');
    await expect(keep).toHaveAttribute('aria-checked', 'false');
    await expect(page.getByTestId('replace-preview-stats')).toContainText('1 matched');
    await expect(page.getByTestId('replace-preview-positional')).toHaveCount(0);

    // Keep re-stages live: the row stays, the pair counts as matched by position.
    await keep.click();
    await expect(keep).toHaveAttribute('aria-checked', 'true');
    await expect(preview).not.toHaveAttribute('aria-busy', 'true');
    await expect(page.getByTestId('replace-preview-stats')).toContainText('2 matched');
    await expect(page.getByTestId('replace-preview-positional')).toContainText('1 by position');
    await expect(reviewRow).toContainText('Chapter Two → The Second Act');

    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await settle();
      for (const vp of viewports) {
        await page.setViewportSize(vp);
        await expect(reviewRow).toBeVisible();
        if (shotsDir && (vp.width === 1366 || vp.width === 390)) {
          const kind = vp.width <= 640 ? 'phone' : 'desktop';
          await reviewRow.scrollIntoViewIfNeeded();
          await page.screenshot({ path: `${shotsDir}/replace-review-en-${kind}-${theme}.png` });
        }
        expectCleanAudit(await auditLayout(page), `review en ${theme} @ ${vp.width}x${vp.height}`);
      }
    }
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });
    await page.setViewportSize({ width: 1366, height: 768 });

    // Apply carries the exclusion to the renamed chapter; Undo restores the old title.
    await page.getByTestId('replace-source-apply').click();
    await expect(page.getByTestId('replace-source-dialog')).toHaveCount(0);
    await expect(page.getByTestId(`tree-node-${nodeId}`)).toContainText('The Second Act');
    await expect(page.getByTestId(`excluded-badge-${nodeId}`)).toBeVisible();
    await expect(page.getByTestId('literary-tree')).not.toContainText('Chapter Two');

    await page.getByTestId('btn-undo').click();
    await expect(page.getByTestId(`tree-node-${nodeId}`)).toContainText('Chapter Two');
    await expect(page.getByTestId(`excluded-badge-${nodeId}`)).toBeVisible();
    await expect(page.getByTestId('literary-tree')).not.toContainText('The Second Act');

    // German and French labels on the scrolling 4-row review list stay clean at every viewport.
    for (const locale of ['de', 'fr'] as const) {
      await page.setViewportSize({ width: 1366, height: 768 });
      await page.evaluate((loc) => {
        window.localStorage.setItem('quire.locale', loc);
      }, locale);
      await expectBackLayerReleased(page);
      await page.reload();
      await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
      await stageReviewScenario();
      await page.getByTestId('replace-review-keep-0').click();
      await expect(keep).toHaveAttribute('aria-checked', 'true');
      await expect(preview).not.toHaveAttribute('aria-busy', 'true');
      for (const vp of viewports) {
        await page.setViewportSize(vp);
        await expect(reviewRow).toBeVisible();
        if (shotsDir && vp.width === 390) {
          await reviewRow.scrollIntoViewIfNeeded();
          await page.screenshot({
            path: `${shotsDir}/replace-review-${locale}-phone-light.png`,
          });
        }
        expectCleanAudit(await auditLayout(page), `review ${locale} light @ ${vp.width}x${vp.height}`);
      }
    }

    await page.emulateMedia({ reducedMotion: 'no-preference' });
  });
});

