import { expect, type Page, test } from './test';
import { expectBackLayerReleased, openStudio } from './helpers';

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

function crc32(bytes: Uint8Array): number {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) {
    crc ^= bytes[i]!;
    for (let bit = 0; bit < 8; bit += 1) {
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function buildStoredZipBuffer(entries: Array<{ name: string; content: string }>): Buffer {
  const enc = new TextEncoder();
  const prepared = entries.map((e) => {
    const nameBytes = enc.encode(e.name);
    const data = enc.encode(e.content);
    return { nameBytes, data, crc: crc32(data) };
  });
  let localSize = 0;
  let cdSize = 0;
  for (const item of prepared) {
    localSize += 30 + item.nameBytes.length + item.data.length;
    cdSize += 46 + item.nameBytes.length;
  }
  const out = new Uint8Array(localSize + cdSize + 22);
  const view = new DataView(out.buffer);
  const offsets: number[] = [];
  let pos = 0;

  for (const item of prepared) {
    offsets.push(pos);
    view.setUint32(pos, 0x04034b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 0x0800, true);
    view.setUint16(pos + 8, 0, true);
    view.setUint16(pos + 12, 0x0021, true);
    view.setUint32(pos + 14, item.crc, true);
    view.setUint32(pos + 18, item.data.length, true);
    view.setUint32(pos + 22, item.data.length, true);
    view.setUint16(pos + 26, item.nameBytes.length, true);
    pos += 30;
    out.set(item.nameBytes, pos);
    pos += item.nameBytes.length;
    out.set(item.data, pos);
    pos += item.data.length;
  }

  const cdOffset = pos;
  for (let i = 0; i < prepared.length; i += 1) {
    const item = prepared[i]!;
    view.setUint32(pos, 0x02014b50, true);
    view.setUint16(pos + 4, 20, true);
    view.setUint16(pos + 6, 20, true);
    view.setUint16(pos + 8, 0x0800, true);
    view.setUint16(pos + 12, 0x0021, true);
    view.setUint32(pos + 16, item.crc, true);
    view.setUint32(pos + 20, item.data.length, true);
    view.setUint32(pos + 24, item.data.length, true);
    view.setUint16(pos + 28, item.nameBytes.length, true);
    view.setUint32(pos + 42, offsets[i]!, true);
    pos += 46;
    out.set(item.nameBytes, pos);
    pos += item.nameBytes.length;
  }

  view.setUint32(pos, 0x06054b50, true);
  view.setUint16(pos + 8, prepared.length, true);
  view.setUint16(pos + 10, prepared.length, true);
  view.setUint32(pos + 12, cdSize, true);
  view.setUint32(pos + 16, cdOffset, true);
  return Buffer.from(out);
}

function buildSampleDocx(title: string, chapters: Array<[string, string]>): Buffer {
  const body = chapters
    .map(
      ([heading, prose]) =>
        `<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>${heading}</w:t></w:r></w:p>` +
        `<w:p><w:r><w:t>${prose}</w:t></w:r></w:p>`,
    )
    .join('');
  return buildStoredZipBuffer([
    {
      name: '[Content_Types].xml',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' +
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>' +
        '<Default Extension="xml" ContentType="application/xml"/>' +
        '</Types>',
    },
    {
      name: '_rels/.rels',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
        '<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>' +
        '<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>' +
        '</Relationships>',
    },
    {
      name: 'docProps/core.xml',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        `<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>${title}</dc:title><dc:creator>Ada Binder</dc:creator></cp:coreProperties>`,
    },
    {
      name: 'word/styles.xml',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        '<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">' +
        '<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>' +
        '</w:styles>',
    },
    {
      name: 'word/_rels/document.xml.rels',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">' +
        '<Relationship Id="rStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>' +
        '</Relationships>',
    },
    {
      name: 'word/document.xml',
      content:
        '<?xml version="1.0" encoding="UTF-8"?>' +
        `<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>${body}</w:body></w:document>`,
    },
  ]);
}

const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

/** Desktop, small desktop, and phone sheet: every viewport the combine dialog is audited at. */
const AUDIT_VIEWPORTS = [
  { width: 1366, height: 768 },
  { width: 1024, height: 768 },
  { width: 390, height: 844 },
] as const;

/** One level 1 heading over two level 2 headings: Auto makes a part, Level 1 one chapter. */
const PART_ONE_MD = '# First\n\n## Opening\n\nOne.\n\n## Closing\n\nTwo.\n';

test.describe('Word (.docx) importer & Multi-file CombineImportBody', () => {
  test('imports .docx from Welcome Screen, shows .docx in Format Guide, and compiles cleanly', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });

    await page.getByTestId('welcome-format-guide-toggle').click();
    await expect(page.getByTestId('welcome-format-guide')).toContainText('.docx');
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('welcome-format-guide')).toHaveCount(0);

    const docx = buildSampleDocx('Pressroom Draft', [
      ['Chapter One', 'Type metal gleams along the composing stick.'],
      ['Chapter Two', 'Signature sheets dry across the wooden racks.'],
    ]);
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'pressroom-draft.docx',
      mimeType: DOCX_MIME,
      buffer: docx,
    });

    await expect(page.getByTestId('project-title')).toHaveText('Pressroom Draft', {
      timeout: 30_000,
    });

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
    expect(telemetry.pages).toBeGreaterThanOrEqual(2);
  });

  test('keyboard focus follows the moved file or the nearest survivor after removal', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    const control = (name: string) => page.getByTestId(`combine-${name}`);
    const names = ['part-2.md', 'part-2.md', 'part-10.md', 'part-3.md', 'part-1.md'];
    await page.getByTestId('input-import-file').setInputFiles(
      names.map((name, i) => ({
        name,
        mimeType: 'text/markdown',
        buffer: Buffer.from(`# Chapter ${i}`),
      })),
    );

    // Start with identical names and sizes, then cross the scroll edge without refocusing.
    await control('move-down-0').focus();
    for (let i = 1; i < names.length; i++) {
      await page.keyboard.down('Enter');
      await expect(control(`move-down-${i}`)).toBeFocused();
      await expect(control(`move-down-${i}`)).toBeInViewport({ ratio: 1 });
      await expect(control(`file-row-${i}`)).toContainText(names[0]);
    }
    await page.keyboard.up('Enter');
    await page.keyboard.press('Shift+Tab');
    await page.keyboard.press('Space');
    await expect(control('move-up-3')).toBeFocused();
    await control('natural-sort').press('Enter');
    await expect(control('natural-sort')).toBeFocused();
    await expect(control('file-row-0')).toContainText('part-1.md');

    let pickerOpened = false;
    page.on('filechooser', () => { pickerOpened = true; });
    const rows = control('file-list').getByRole('listitem');
    for (const [i, remaining, target] of [
      [1, 4, 'remove-1'],
      [3, 3, 'remove-2'],
      [2, 2, 'remove-1'],
      [0, 1, 'remove-0'],
      [0, 0, 'add-files'],
    ] as const) {
      await control(`remove-${i}`).focus();
      await page.keyboard.down('Enter');
      await expect(control(target)).toBeFocused();
      // A held Move repeats on its own button. Remove must never repeat on the next file.
      await page.keyboard.down('Enter');
      await page.keyboard.up('Enter');
      await expect(rows).toHaveCount(remaining);
      await expect(control(target)).toBeFocused();
    }
    expect(pickerOpened).toBe(false);
  });

  test('the summary totals exactly the files still listed as they are removed and added', async ({ page }) => {
    await openStudio(page, { width: 1366, height: 860 });
    const control = (name: string) => page.getByTestId(`combine-${name}`);
    const file = (name: string, bytes: number) => ({ name, mimeType: 'text/markdown', buffer: Buffer.alloc(bytes, 'a') });
    await page.getByTestId('input-import-file').setInputFiles([
      file('a.md', 600), file('b.md', 3000), file('c.md', 2 * 1024 * 1024),
    ]);
    const rows = control('file-list').getByRole('listitem');
    await expect(rows).toHaveCount(3);
    // Each step lists the files left and the total they add up to.
    const steps: Array<[() => Promise<void>, number, string]> = [
      [async () => {}, 3, '2.0 MB'],
      [() => control('remove-2').click(), 2, '4 KB'],
      [() => control('remove-1').click(), 1, '1 KB'],
      [() => control('remove-0').click(), 0, '0 KB'],
      [() => control('add-files-input').setInputFiles([file('d.md', 5000)]), 1, '5 KB'],
      [() => control('add-files-input').setInputFiles([file('e.md', 1)]), 2, '5 KB'],
    ];
    for (const [act, count, size] of steps) {
      await act();
      await expect(rows).toHaveCount(count);
      await expect(control('summary')).toContainText(`(${size} of `);
    }
  });

  test('opens CombineImportBody for multi-file picks, runs Natural Sort, audits Light/Dark on desktop and phone, and combines mixed .docx + .md files', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });

    const docxPart = buildSampleDocx('Book Ten', [['Finale', 'The tenth installment closes.']]);
    await page.getByTestId('input-import-file').setInputFiles([
      { name: 'part-10.docx', mimeType: DOCX_MIME, buffer: docxPart },
      { name: 'part-2.md', mimeType: 'text/markdown', buffer: Buffer.from('# Second\n\nTwo.\n') },
      { name: 'part-1.md', mimeType: 'text/markdown', buffer: Buffer.from(PART_ONE_MD) },
    ]);

    const dialog = page.getByTestId('combine-import-dialog');
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('combine-file-row-0')).toContainText('part-10.docx');

    // Natural sort reorders 10, 2, 1 -> 1, 2, 10!
    await page.getByTestId('combine-natural-sort').click();
    await expect(page.getByTestId('combine-file-row-0')).toContainText('part-1.md');
    await expect(page.getByTestId('combine-file-row-1')).toContainText('part-2.md');
    await expect(page.getByTestId('combine-file-row-2')).toContainText('part-10.docx');

    // Cancel routes through QDialog dirty guard on both desktop and phone.
    await page.getByTestId('combine-cancel').click();
    await expect(page.getByTestId('dialog-dirty-guard')).toBeVisible();
    await page.getByTestId('dialog-dirty-keep').click();
    await expect(page.getByTestId('dialog-dirty-guard')).toHaveCount(0);
    await expect(dialog).toBeVisible();

    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByTestId('combine-cancel').click();
    await expect(page.getByTestId('dialog-dirty-guard')).toBeVisible();
    await page.getByTestId('dialog-dirty-keep').click();
    await expect(page.getByTestId('dialog-dirty-guard')).toHaveCount(0);
    await expect(dialog).toBeVisible();
    await page.setViewportSize({ width: 1366, height: 768 });

    // Audit Light & Dark across desktop (1366x768) and phone (390x844).
    // Reduced motion zeroes color transitions (global.css) so theme audits never sample mid-fade.
    const shotsDir = process.env.QUIRE_SHOTS_DIR;
    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      for (const vp of AUDIT_VIEWPORTS) {
        await page.setViewportSize(vp);
        await expect(dialog).toBeVisible();
        if (shotsDir) {
          await page.screenshot({
            path: `${shotsDir}/combine-en-${vp.width}x${vp.height}-${theme}.png`,
          });
        }
        const report = await auditLayout(page);
        expect(report.clippedControls, `${theme} clipped @ ${vp.width}x${vp.height}`).toEqual([]);
        expect(report.horizontalOverflows, `${theme} overflow @ ${vp.width}x${vp.height}`).toEqual([]);
        expect(report.contrastIssues, `${theme} contrast @ ${vp.width}x${vp.height}`).toEqual([]);
        expect(report.overlappingControls, `${theme} overlaps @ ${vp.width}x${vp.height}`).toEqual([]);
        expect(report.occludedControls, `${theme} occluded @ ${vp.width}x${vp.height}`).toEqual([]);
        expect(report.runtimeErrors, `${theme} errors @ ${vp.width}x${vp.height}`).toEqual([]);
      }
    }
    await page.emulateMedia({ reducedMotion: 'no-preference' });

    // Also audit German (`de`) inside CombineImportBody on desktop and phone for long-string fit.
    // Wait for the phone back-dismiss history entry to clear after leaving phone layout before reload.
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'de');
    });
    await expectBackLayerReleased(page);
    await page.reload();
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    await page.getByTestId('input-import-file').setInputFiles([
      { name: 'teil-10.docx', mimeType: DOCX_MIME, buffer: docxPart },
      { name: 'teil-2.md', mimeType: 'text/markdown', buffer: Buffer.from('# Zwei\n\nZwei.\n') },
      { name: 'teil-1.md', mimeType: 'text/markdown', buffer: Buffer.from(PART_ONE_MD) },
    ]);
    await expect(dialog).toBeVisible();
    await page.getByTestId('combine-natural-sort').click();
    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      for (const vp of AUDIT_VIEWPORTS) {
        await page.setViewportSize(vp);
        await expect(dialog).toBeVisible();
        if (shotsDir) {
          await page.screenshot({
            path: `${shotsDir}/combine-de-${vp.width}x${vp.height}-${theme}.png`,
          });
        }
        const at = `${theme} @ ${vp.width}x${vp.height}`;
        const reportDe = await auditLayout(page);
        expect(reportDe.clippedControls, `de clipped ${at}`).toEqual([]);
        expect(reportDe.horizontalOverflows, `de overflow ${at}`).toEqual([]);
        expect(reportDe.contrastIssues, `de contrast ${at}`).toEqual([]);
        expect(reportDe.overlappingControls, `de overlaps ${at}`).toEqual([]);
        expect(reportDe.occludedControls, `de occluded ${at}`).toEqual([]);
        expect(reportDe.runtimeErrors, `de errors ${at}`).toEqual([]);
      }
    }
    await page.emulateMedia({ reducedMotion: 'no-preference' });

    // Return to English desktop Light, set custom series title, combine & open!
    await page.evaluate(() => {
      window.localStorage.setItem('quire.locale', 'en');
      document.documentElement.dataset.theme = 'light';
    });
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.getByTestId('combine-title-input').fill('Three Part Saga');
    // Auto wraps part 1 as a part over its two level 2 chapters; Level 1 chapters keeps it one
    // chapter. The dialog still reads German here: the locale switch above applies on next load.
    const policySelect = page.getByTestId('combine-structure-policy-select');
    await expect(policySelect).toContainText('Automatisch');
    await policySelect.click();
    await page.getByRole('option', { name: 'Kapitel auf Ebene 1', exact: true }).click();
    await expect(policySelect).toContainText('Kapitel auf Ebene 1');
    await page.getByTestId('combine-submit').click();

    await expect(dialog).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByTestId('project-title')).toHaveText('Three Part Saga', {
      timeout: 30_000,
    });
    // Auto would give four chapters (part 1 as a part over two); Level 1 chapters gives three.
    await expect(page.getByTestId('toast-stack')).toContainText(
      '„Three Part Saga“ importiert (3 Kapitel)',
    );
    // The phone-size passes above can leave the navigator closed; open it to read the tree.
    if (!(await page.getByTestId('left-pane').isVisible())) {
      await page.getByTestId('toggle-left-pane').click();
    }
    const treeNode = (title: RegExp) =>
      page.getByTestId('literary-tree').locator('[data-testid^="tree-node-"]', { hasText: title });
    await expect(treeNode(/^First/)).toHaveCount(1);
    await expect(treeNode(/^Opening/)).toHaveCount(0);
    await expect(treeNode(/^Closing/)).toHaveCount(0);
  });

  test('combines 9 loose files (> 8 Stored-ZIP batch threshold on HTTP) and appends a manuscript via ribbon-input-append', async ({
    page,
  }, testInfo) => {
    const studio = await openStudio(page, { width: 1366, height: 768 });

    const nineFiles = Array.from({ length: 9 }, (_, i) => ({
      name: `episode-${i + 1}.md`,
      mimeType: 'text/markdown',
      buffer: Buffer.from(`# Episode ${i + 1}\n\nParagraph for episode ${i + 1}.\n`),
    }));
    await page.getByTestId('input-import-file').setInputFiles(nineFiles);

    const dialog = page.getByTestId('combine-import-dialog');
    await expect(dialog).toBeVisible();
    await page.getByTestId('combine-title-input').fill('Nine Episode Serial');
    await page.getByTestId('combine-submit').click();

    await expect(dialog).toHaveCount(0, { timeout: 30_000 });
    await expect(page.getByTestId('project-title')).toHaveText('Nine Episode Serial', {
      timeout: 30_000,
    });

    // The title appears while the initial preview still owns the file inputs.
    await expect(studio).toHaveAttribute('data-quire-busy', '', { timeout: 30_000 });

    // Append a 10th chapter into the open literary book without renumbering existing chapters.
    const extraDocx = buildSampleDocx('Episode Ten', [
      ['Episode 10', 'Appended seamlessly at the end.'],
    ]);
    await page.getByTestId('ribbon-input-append').setInputFiles({
      name: 'episode-10.docx',
      mimeType: DOCX_MIME,
      buffer: extraDocx,
    });

    await expect(page.getByTestId('left-pane')).toContainText('Episode 10', { timeout: 30_000 });
    await expect(studio).toHaveAttribute('data-quire-busy', '', { timeout: 30_000 });

    // The append is unsaved on Local Native. Browser Storage keeps it, so leave an open text draft.
    if (testInfo.project.name === 'browser-wasm') {
      await page.getByTestId('view-mode-edit').click();
      await page.locator('[data-testid^="block-prose-"]').first().click();
      await page.locator('[data-testid^="block-editor-"]').first().fill('Unapplied episode edit');
    }

    // Cancelling the Replace confirmation preserves the reordered file list and custom title.
    await page.getByTestId('input-import-file').setInputFiles([
      { name: 'vol-2.md', mimeType: 'text/markdown', buffer: Buffer.from('# Vol 2\n\nTwo.\n') },
      { name: 'vol-1.md', mimeType: 'text/markdown', buffer: Buffer.from('# Vol 1\n\nOne.\n') },
    ]);
    await expect(dialog).toBeVisible();
    await page.getByTestId('combine-natural-sort').click();
    await expect(page.getByTestId('combine-file-row-0')).toContainText('vol-1.md');
    await page.getByTestId('combine-title-input').fill('Preserved Anthology');
    await page.getByTestId('combine-submit').click();

    const replaceConfirm = page.getByTestId('replace-book-confirm');
    await expect(replaceConfirm).toBeVisible();
    // Click Cancel on replace-book-confirm -> Combine dialog re-opens with edits intact!
    await replaceConfirm.getByRole('button', { name: 'Cancel' }).click();
    await expect(replaceConfirm).toHaveCount(0);
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('combine-file-row-0')).toContainText('vol-1.md');
    await expect(page.getByTestId('combine-file-row-1')).toContainText('vol-2.md');
    await expect(page.getByTestId('combine-title-input')).toHaveValue('Preserved Anthology');
  });
});
