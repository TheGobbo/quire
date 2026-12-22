import { readFileSync } from 'node:fs';
import { expect, type Page, test } from './test';
import { buildBrokenEpub, buildSamplePdf } from './fixtures';
import { importPdfFromWelcome, openStudio, openTab } from './helpers';

const en = JSON.parse(
  readFileSync(new URL('../src/i18n/locales/en.json', import.meta.url), 'utf8'),
) as Record<string, string>;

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

async function importManuscript(
  page: Page,
  name: string,
  mimeType: string,
  content: string | Buffer,
  expectedTitle?: string,
) {
  const buffer = typeof content === 'string' ? Buffer.from(content, 'utf8') : content;
  await page.getByTestId('input-import-file').setInputFiles({ name, mimeType, buffer });
  if (expectedTitle) {
    await expect(page.getByTestId('project-title')).toHaveText(expectedTitle, { timeout: 30_000 });
  }
}

test.describe('Dual-door Welcome & manuscript importers (Markdown, Plain Text, HTML)', () => {
  test('renders the first-visit pair cleanly across desktop, compact, and phone with a Format Guide dialog', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });

    const importCard = page.getByTestId('welcome-import-file');
    const startCard = page.getByTestId('welcome-tutorial-card');
    await expect(importCard).toBeVisible();
    await expect(startCard).toBeVisible();
    // One picker serves every format; the old per-format doors are gone.
    await expect(page.getByTestId('input-import-file')).toHaveCount(1);
    await expect(page.getByTestId('input-import-file')).toHaveAttribute('accept', /\.pdf/);
    await expect(page.getByTestId('input-import-file')).toHaveAttribute('accept', /\.quire/);

    // Desktop: Import first, side by side.
    const importDesktop = (await importCard.boundingBox())!;
    const startDesktop = (await startCard.boundingBox())!;
    expect(startDesktop.x).toBeGreaterThan(importDesktop.x + importDesktop.width * 0.5);

    // The Format Guide is a dialog that lists every accepted format and closes with Escape.
    const guideToggle = page.getByTestId('welcome-format-guide-toggle');
    await expect(page.getByTestId('welcome-format-guide')).toHaveCount(0);
    await guideToggle.click();
    const guide = page.getByTestId('welcome-format-guide');
    await expect(guide).toBeVisible();
    const accept = await page.getByTestId('input-import-file').getAttribute('accept');
    const extensions = accept!.split(',').filter((token) => token.startsWith('.'));
    const mentioned = (await guide.innerText()).match(/\.[a-z]+\b/g);
    expect(mentioned).toEqual(expect.arrayContaining(extensions));
    for (const format of await guide.locator('dt').allInnerTexts()) expect(extensions).toContain(format);
    await page.keyboard.press('Escape');
    await expect(guide).toHaveCount(0);

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      await expect(page.getByTestId('ribbon-panel-file')).toHaveCount(0);
      const report = await auditLayout(page);
      expect(report.clippedControls, `clipped @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.horizontalOverflows, `overflow @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.contrastIssues, `contrast @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.overlappingControls, `overlaps @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.occludedControls, `occluded @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.runtimeErrors, `errors @ ${vp.width}x${vp.height}`).toEqual([]);
    }

    // Phone (390x844): the pair stacks, Import first.
    const importPhone = (await importCard.boundingBox())!;
    const startPhone = (await startCard.boundingBox())!;
    expect(startPhone.y).toBeGreaterThanOrEqual(importPhone.y + importPhone.height - 1);

    // Audit the first visit in German (`de`) with the Format Guide open across all 3 viewports.
    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'de');
    });
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await page.getByTestId('welcome-format-guide-toggle').click();
    const guideDe = page.getByTestId('welcome-format-guide');
    await expect(guideDe).toBeVisible();
    await expect(guideDe).toContainText('AO3-HTML-Downloads');
    await page.keyboard.press('Escape');
    await expect(guideDe).toHaveCount(0);

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
      { width: 390, height: 844 },
    ]) {
      await page.setViewportSize(vp);
      const report = await auditLayout(page);
      expect(report.clippedControls, `de clipped @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.horizontalOverflows, `de overflow @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.contrastIssues, `de contrast @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.overlappingControls, `de overlaps @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.occludedControls, `de occluded @ ${vp.width}x${vp.height}`).toEqual([]);
      expect(report.runtimeErrors, `de errors @ ${vp.width}x${vp.height}`).toEqual([]);
    }
  });

  test('imports Markdown with Parts/Chapters, copies import report on desktop and phone (390x844), and compiles', async ({
    page,
  }) => {
    await page.addInitScript(() => {
      const w = window as unknown as { __copiedReport?: string };
      w.__copiedReport = '';
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
          writeText: async (text: string) => {
            w.__copiedReport = text;
          },
        },
      });
    });
    await openStudio(page);

    const md = [
      '---',
      'title: Press & Folio',
      'author: Ada Printer',
      '---',
      '',
      '# Part I: The Paper Mill',
      '',
      '## Chapter 1: Cotton Rags',
      '',
      'Fresh sheets dry near the [foundry](https://example.test/foundry) while the press cools.',
      '',
      '![Plate](./local-plate.png)',
      '',
      '```',
      'colophon line one',
      '```',
      '',
      '# Part II: The Bindery',
      '',
      '## Chapter 2: Kettle Stitch',
      '',
      'Linen thread binds every folded signature tightly.',
    ].join('\n');

    await importManuscript(page, 'press-and-folio.md', 'text/markdown', md, 'Press & Folio');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    // Open Craft Inspector -> Layout & Binding auto-opens with structured import warnings & Copy Import Report.
    await page.getByTestId('status-inspector-toggle').click();
    const warningsSection = page.getByTestId('inspector-section-warnings');
    await expect(warningsSection).toBeVisible();
    await expect(warningsSection).toContainText('Markdown');
    await expect(warningsSection).toContainText('local-plate.png');

    // Click Copy Import Report and verify both clipboard payload and toast feedback.
    const copyBtn = page.getByTestId('inspector-copy-import-report');
    await expect(copyBtn).toBeVisible();
    await copyBtn.click();
    await expect(page.getByTestId('toast-stack')).toContainText('Import report copied');
    const copiedDesktop = await page.evaluate(
      () => (window as unknown as { __copiedReport: string }).__copiedReport,
    );
    expect(copiedDesktop).toContain('Press & Folio');
    expect(copiedDesktop).toContain('Markdown');
    expect(copiedDesktop).toContain('local-plate.png');
    expect(copiedDesktop).not.toContain('—');

    // Exercise Craft Inspector import report inside the 390x844 phone sheet with zero layout defects.
    // Narrowing past the drawer breakpoint closes the pinned nav pane instead of turning it into a
    // modal drawer that leaves the open inspector inert.
    await expect(page.getByTestId('left-pane')).toBeVisible();
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.getByTestId('left-pane-drawer')).toHaveCount(0);
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(warningsSection).toBeVisible();
    await expect(copyBtn).toBeVisible();
    await copyBtn.click();
    const copiedPhone = await page.evaluate(
      () => (window as unknown as { __copiedReport: string }).__copiedReport,
    );
    expect(copiedPhone).toContain('Press & Folio');
    const phoneReport = await auditLayout(page);
    expect(phoneReport.clippedControls, 'phone inspector clipped').toEqual([]);
    expect(phoneReport.horizontalOverflows, 'phone inspector overflow').toEqual([]);
    expect(phoneReport.contrastIssues, 'phone inspector contrast').toEqual([]);
    expect(phoneReport.overlappingControls, 'phone inspector overlaps').toEqual([]);
    expect(phoneReport.occludedControls, 'phone inspector occluded').toEqual([]);
    expect(phoneReport.runtimeErrors, 'phone inspector errors').toEqual([]);

    await page.getByTestId('craft-inspector-close').click();
    await page.setViewportSize({ width: 1280, height: 800 });
    await expect(page.getByTestId('left-pane')).toBeVisible();

    // Compile full book to prove end-to-end Markdown -> Typst PDF parity.
    await page.getByTestId('ribbon-compile-book').click();
    const telemetry = await page.evaluate(async () => {
      const bridge = (
        window as unknown as {
          __quireAgent: {
            waitForCompile: (ms: number) => Promise<{ compileState: string; pages: number }>;
          };
        }
      ).__quireAgent;
      return bridge.waitForCompile(30_000);
    });
    expect(telemetry.compileState).toBe('ready');
    expect(telemetry.pages).toBeGreaterThanOrEqual(4);
  });

  test('enforces Plain Text Zero Invisible Magic (single chapter notice vs explicit # headings)', async ({
    page,
  }) => {
    await openStudio(page);

    const noHashTxt = [
      'Chapter 1',
      '',
      'This plain text file intentionally omits hash headings so Quire never guesses.',
      '',
      'Chapter 2',
      '',
      'Still the same single chapter until the author adds explicit # headings.',
    ].join('\n');

    await importManuscript(page, 'field-notes.txt', 'text/plain', noHashTxt, 'field-notes');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    // Must be 1 chapter, with a notice in Craft Inspector that says why and where to split it.
    const chapters = page.getByTestId('literary-tree').locator('[data-testid^="tree-node-"]');
    await expect(chapters).toHaveCount(1);
    await page.getByTestId('status-inspector-toggle').click();
    const warningsSection = page.getByTestId('inspector-section-warnings');
    await expect(warningsSection).toBeVisible();
    await expect(warningsSection).toContainText(
      en['warn.importNoHeadingsSingleChapter'].replace('{format}', en['import.format.plain_text']),
    );

    // Close and import a .txt with explicit `# ` headings -> 2 chapters.
    await openTab(page, 'file');
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    const hashTxt = [
      '# Dawn on the River',
      '',
      'Mist rose from the pier.',
      '',
      '# Dusk in the Harbour',
      '',
      'Lanterns flickered across the hull.',
    ].join('\n');

    await importManuscript(page, 'river-log.txt', 'text/plain', hashTxt, 'river-log');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await expect(chapters).toHaveText([/Dawn on the River/, /Dusk in the Harbour/]);
  });

  test('imports clean AO3-style HTML and fails loud on legacy .doc and broken HTML5 tag soup', async ({
    page,
    runtimeErrors,
  }) => {
    runtimeErrors.allow(/status of 400|status of 422/);
    await openStudio(page);

    const prefaceWords = Array.from({ length: 130 }, (_, i) => `note${i}`).join(' ');
    const ao3Html = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8"/>
  <title>Lanterns of the North</title>
  <meta name="author" content="M. Archivist"/>
</head>
<body>
  <div id="preface">
    <h1>Lanterns of the North</h1>
    <p>${prefaceWords}</p>
  </div>
  <div id="chapters">
    <h2>Chapter 1: First Watch</h2>
    <p>Cold wind swept across the stone battlements.</p>
    <h2>Chapter 2: Second Watch</h2>
    <p>A distant signal answered from the ridge.</p>
  </div>
</body>
</html>`;

    await importManuscript(page, 'lanterns.html', 'text/html', ao3Html, 'Lanterns of the North');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('left-pane')).toContainText('Chapter 1: First Watch');
    await expect(page.getByTestId('left-pane')).toContainText('Chapter 2: Second Watch');

    // Return to welcome and verify self-service errors on OLE2 .doc and HTML5 tag soup.
    await openTab(page, 'file');
    await page.getByTestId('ribbon-close-book').click();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    const ole2Doc = Buffer.from([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0x00, 0x00]);
    await importManuscript(page, 'old-draft.doc', 'application/msword', ole2Doc);
    await expect(page.getByTestId('toast-stack')).toContainText('.doc');

    const badSoup = '<html><body><div><p><b><i>Cross-nested</div></b></i></body></html>';
    await importManuscript(page, 'messy.html', 'text/html', badSoup);
    await expect(page.getByTestId('toast-stack')).toContainText('HTML5');
  });

  test('a failed EPUB import names its cause in Diagnostics, never a pointer back to Details', async ({
    page,
    runtimeErrors,
  }) => {
    runtimeErrors.allow(/status of 400|status of 422/);
    await openStudio(page);
    const cases = [
      { file: 'not-a-zip.epub', kind: 'not_zip', cause: 'not a valid ZIP/EPUB archive' },
      { file: 'no-container.epub', kind: 'no_container', cause: 'damaged or unreadable' },
    ] as const;
    for (const { file, kind, cause } of cases) {
      await importManuscript(page, file, 'application/epub+zip', buildBrokenEpub(kind));
      const toast = page.getByTestId('toast-danger').last();
      await expect(toast).toContainText(cause, { timeout: 30_000 });
      await toast.getByTestId('toast-action-danger').click();
      const entry = page.getByTestId('settings-problem-log').locator(':scope > div').first();
      await expect(entry).toContainText(file);
      await expect(entry.locator('strong')).toContainText(cause);
      await expect(entry).not.toContainText('Choose Details');
      // The engine's own words stay one click away.
      await expect(entry.locator('details')).not.toHaveAttribute('open', '');
      await expect(entry.locator('summary')).toHaveText('Engine message');
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('settings-dialog')).toBeHidden();
    }
  });

  test('gates Copy Import Report off for Pre-Typeset PDF projects', async ({ page }) => {
    await openStudio(page);
    const pdfBuf = buildSamplePdf({
      pages: 8,
      widthMm: 220,
      heightMm: 290,
      title: 'Pre-Typeset Folio',
    });
    await importPdfFromWelcome(page, 'folio.pdf', pdfBuf, 'Pre-Typeset Folio');

    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    const warningsSection = page.getByTestId('inspector-section-warnings');
    if (!(await warningsSection.isVisible())) {
      await page.getByTestId('inspector-tab-warnings').click();
    }
    await expect(warningsSection).toBeVisible();
    await expect(page.getByTestId('inspector-copy-import-report')).toHaveCount(0);
  });
});
