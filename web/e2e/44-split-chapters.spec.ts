import { expect, type Page, test } from './test';
import { buildZip } from './fixtures';
import {
  dismissVisibleNotices,
  expectBackLayerReleased,
  importEpubFromWelcome,
  openStudio,
  openTab,
  settleAnimations,
  settleEdit,
} from './helpers';

interface AuditReport {
  clippedControls: Array<{ testId: string | null; reason: string; text: string }>;
  horizontalOverflows: Array<{ testId: string | null; scrollWidth: number; clientWidth: number }>;
  contrastIssues: Array<{ testId: string | null; ratio: number }>;
  occludedControls: Array<{ testId: string | null; coveredBy: string | null }>;
  runtimeErrors: string[];
}

async function expectCleanAudit(page: Page, context: string) {
  await expect(page.getByTestId('busy-overlay')).toBeHidden({ timeout: 30_000 });
  await settleAnimations(page);
  const report = await page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } }).__quireAgent.auditLayout(),
  );
  expect(report.clippedControls, `${context} clipped`).toEqual([]);
  expect(report.horizontalOverflows, `${context} overflow`).toEqual([]);
  expect(report.contrastIssues, `${context} contrast`).toEqual([]);
  expect(report.occludedControls, `${context} occluded`).toEqual([]);
  expect(report.runtimeErrors, `${context} runtimeErrors`).toEqual([]);
}

const PROSE =
  'The ferry left the north quay before the light had settled on the water, and the passengers ' +
  'stood along the rail with their collars up, watching the town fold itself back into the fog.';

const prose = (n: number) => Array.from({ length: n }, () => `<p>${PROSE}</p>`).join('\n');

interface EpubFile {
  /** The file's `<title>`; the importer reads it only when the body has no heading. */
  title: string;
  body: string;
}

/** A minimal EPUB 3 with a contents page listing `navEntries` (each the label and file index). */
function buildEpub(title: string, files: EpubFile[], navEntries: Array<[string, number]>): Buffer {
  const xhtml = (file: EpubFile) => `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="en"><head><title>${file.title}</title></head>
<body>
${file.body}
</body></html>`;
  const nav = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en">
<head><title>Contents</title></head>
<body><nav epub:type="toc"><ol>
${navEntries.map(([label, i]) => `<li><a href="part${i + 1}.xhtml">${label}</a></li>`).join('\n')}
</ol></nav></body></html>`;
  const opf = `<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:quire-e2e-split-${title.toLowerCase().replace(/\W+/g, '-')}</dc:identifier>
    <dc:title>${title}</dc:title>
    <dc:creator>Wren Holloway</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    ${files.map((_, i) => `<item id="p${i + 1}" href="part${i + 1}.xhtml" media-type="application/xhtml+xml"/>`).join('\n    ')}
  </manifest>
  <spine>
    ${files.map((_, i) => `<itemref idref="p${i + 1}"/>`).join('\n    ')}
  </spine>
</package>`;
  return buildZip([
    { name: 'mimetype', data: Buffer.from('application/epub+zip', 'ascii') },
    {
      name: 'META-INF/container.xml',
      data: Buffer.from(
        `<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>`,
        'utf8',
      ),
    },
    { name: 'OEBPS/content.opf', data: Buffer.from(opf, 'utf8') },
    { name: 'OEBPS/nav.xhtml', data: Buffer.from(nav, 'utf8') },
    ...files.map((file, i) => ({ name: `OEBPS/part${i + 1}.xhtml`, data: Buffer.from(xhtml(file), 'utf8') })),
  ]);
}

const LONE_TITLE = 'The Lone Chapter';
/** One file, no headings: the body holds plain chapter labels and a prose line that starts like one. */
const LONE_EPUB = buildEpub(
  LONE_TITLE,
  [
    {
      title: LONE_TITLE,
      body: [
        '<p>Chapter 1</p>',
        prose(3),
        '<p>Chapter 2</p>',
        prose(3),
        '<p>Chapter 4 was his favorite part of the crossing, the one where the gulls gave up following the ' +
          'boat and the far shore came out of the fog one roof at a time.</p>',
        '<p>Chapter 3</p>',
        prose(3),
      ].join('\n'),
    },
  ],
  [[LONE_TITLE, 0]],
);

const SERIAL_TITLE = 'The Serial';
/** A contents page with one entry over four files; only the first file has a heading. */
const SERIAL_EPUB = buildEpub(
  SERIAL_TITLE,
  [1, 2, 3, 4].map((n) => ({
    title: SERIAL_TITLE,
    body: `${n === 1 ? '<h1>Start</h1>\n' : ''}<p>Chapter ${n}</p>\n${prose(2)}`,
  })),
  [['Start', 0]],
);

const RULES_TITLE = 'Harbour Notes';
/** One chapter whose openings are marked in every way a rule can find. */
const RULES_EPUB = buildEpub(
  RULES_TITLE,
  [
    {
      title: RULES_TITLE,
      body: [
        `<h1>${RULES_TITLE}</h1>`,
        prose(2),
        '<p style="text-align: center">The Lantern</p>',
        prose(2),
        '<p><b>The Harbour</b></p>',
        prose(2),
        '<h3>Low Tide</h3>',
        prose(2),
        '<p>IV</p>',
        prose(2),
        '<p>Episode 4</p>',
        prose(1),
        '<p>Episodes are short here.</p>',
        prose(2),
        '<p>Part B</p>',
        prose(2),
      ].join('\n'),
    },
  ],
  [[RULES_TITLE, 0]],
);

const id = (page: Page, testId: string) => page.getByTestId(testId);
const treeRows = (page: Page) => page.getByTestId('literary-tree').locator('[data-testid^="tree-node-"]');
const candidates = (page: Page) => page.locator('[data-testid^="split-candidate-"]');

/** The node id of the only chapter in the tree. */
async function loneChapterId(page: Page): Promise<number> {
  await expect(treeRows(page)).toHaveCount(1);
  const testId = await treeRows(page).first().getAttribute('data-testid');
  return Number(testId!.replace('tree-node-', ''));
}

async function compiledPages(page: Page): Promise<number> {
  await openTab(page, 'design');
  await id(page, 'ribbon-compile-book').click();
  const telemetry = await page.evaluate(() => window.__quireAgent.waitForCompile(30_000));
  expect(telemetry.compileState).toBe('ready');
  return telemetry.pages;
}

async function openSplitChaptersFromRibbon(page: Page) {
  await openTab(page, 'manuscript');
  await id(page, 'ribbon-split-chapters').click();
  await expect(id(page, 'split-chapters-panel')).toBeVisible();
}

/** Picks a rule kind in the rules pane. */
async function pickRule(page: Page, kind: string) {
  await id(page, 'split-rule-kind').click();
  await id(page, `split-rule-kind-${kind}`).click();
  await expect(id(page, 'split-rule-kind')).toBeFocused();
}

test.describe('Split Chapters', () => {
  test('a book imported as one chapter offers Split Chapters, plans from the dry run and splits in one Undo step', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
    const node = await loneChapterId(page);

    // Every place the book is described offers the tool.
    await expect(id(page, 'toast-action-ok')).toHaveText('Split Chapters');
    await expect(id(page, 'pane-split-chapters-hint')).toBeVisible();
    await openTab(page, 'manuscript');
    await expect(id(page, 'split-chapters-hint')).toBeVisible();
    await id(page, 'status-inspector-toggle').click();
    await expect(id(page, 'inspector-split-chapters-hint')).toBeVisible();
    const pagesBefore = await compiledPages(page);

    await id(page, 'inspector-split-chapters-hint-open').click();
    await expect(id(page, 'split-chapters-panel')).toBeVisible();
    await expect(candidates(page)).toHaveCount(3);
    await expect(id(page, 'btn-edit-open-rules')).toHaveAttribute('aria-expanded', 'false');
    await id(page, 'btn-edit-open-rules').click();
    await expect(id(page, 'split-rule-kind')).toHaveText(/Chapter labels/);

    // The labels, not the prose line that starts like one. The first renames the chapter it opens.
    await expect(candidates(page)).toHaveCount(3);
    await expect(candidates(page).nth(0)).toContainText('Chapter 1');
    await expect(candidates(page).nth(0)).toContainText('Renames chapter');
    await expect(candidates(page).nth(1)).toContainText('Chapter 2');
    await expect(candidates(page).nth(2)).toContainText('Chapter 3');
    await expect(page.locator('[data-testid^="split-candidate-"]', { hasText: 'favorite' })).toHaveCount(0);
    const apply = id(page, 'btn-split-chapters-apply');
    await expect(apply).toHaveText('Split into 3 chapters');

    // The dialog preview marks each break; leaving one out updates the divider and the planned count.
    await expect(page.locator('[data-testid^="chapter-break-"]')).toHaveCount(3);
    const second = await candidates(page).nth(1).getAttribute('data-testid');
    const secondBlock = Number(second!.split('-').pop());
    await id(page, `split-check-${node}-${secondBlock}`).click();
    await expect(apply).toHaveText('Split into 2 chapters');
    await page.keyboard.press('Escape');
    await expect(id(page, 'btn-edit-open-rules')).toHaveAttribute('aria-expanded', 'false');
    await expect(id(page, 'dialog-dirty-guard')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(id(page, 'dialog-dirty-guard')).toBeVisible();
    await id(page, 'dialog-dirty-keep').click();
    await expect(id(page, `chapter-break-${node}-${secondBlock}`)).toHaveAttribute('data-checked', 'false');
    const divider = id(page, `chapter-break-${node}-${secondBlock}`);
    await divider.click();
    await expect(apply).toHaveText('Split into 3 chapters');
    await divider.click();
    await expect(apply).toHaveText('Split into 2 chapters');
    await expectCleanAudit(page, 'review-desktop');

    await apply.click();
    await expect(treeRows(page)).toHaveCount(2);
    await expect(treeRows(page).nth(0)).toContainText('Chapter 1');
    await expect(treeRows(page).nth(1)).toContainText('Chapter 3');
    await expect(id(page, 'pane-split-chapters-hint')).toHaveCount(0);
    await openTab(page, 'manuscript');
    await expect(id(page, 'split-chapters-hint')).toHaveCount(0);

    // The new chapter opens on a page of its own.
    await expect.poll(() => compiledPages(page)).toBeGreaterThan(pagesBefore);

    await id(page, 'btn-undo').click();
    await expect(treeRows(page)).toHaveCount(1);
    await expect(id(page, 'pane-split-chapters-hint')).toBeVisible();
    await expect.poll(() => compiledPages(page)).toBe(pagesBefore);
  });

  test('a contents page with one entry over several files reports the joined files and splits at their labels', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'serial.epub', SERIAL_EPUB, SERIAL_TITLE);
    await loneChapterId(page);
    await id(page, 'status-inspector-toggle').click();
    await expect(id(page, 'inspector-joined-spine-files')).toHaveText(
      '3 untitled source files were joined into the book’s only chapter',
    );
    await id(page, 'craft-inspector-close').click();

    await openSplitChaptersFromRibbon(page);
    await expect(candidates(page)).toHaveCount(4);
    const apply = id(page, 'btn-split-chapters-apply');
    await expect(apply).toHaveText('Split into 4 chapters');
    await apply.click();
    await expect(treeRows(page)).toHaveCount(4);
    for (const [i, title] of ['Chapter 1', 'Chapter 2', 'Chapter 3', 'Chapter 4'].entries()) {
      await expect(treeRows(page).nth(i)).toContainText(title);
    }
    await expect(candidates(page)).toHaveCount(0);
  });

  test('each rule finds only the openings it describes, and a bad pattern shows the core reason', async ({
    page,
    runtimeErrors,
  }) => {
    // Local Native answers the bad pattern with HTTP 400, which Chrome logs.
    runtimeErrors.allow(/status of 400 \(Bad Request\) \(\S+\/api\/chapter-breaks\)$/);
    await openStudio(page, { width: 1366, height: 768 });
    await importEpubFromWelcome(page, 'rules.epub', RULES_EPUB, RULES_TITLE);
    await loneChapterId(page);
    await openSplitChaptersFromRibbon(page);
    const titles = async (expected: string[]) => {
      await expect(candidates(page)).toHaveCount(expected.length);
      for (const [i, title] of expected.entries()) await expect(candidates(page).nth(i)).toContainText(title);
    };

    await expect(id(page, 'split-totals')).toHaveAttribute('aria-busy', 'false');
    if (await id(page, 'btn-edit-open-rules').getAttribute('aria-expanded') === 'false') {
      await id(page, 'btn-edit-open-rules').click();
    }
    await pickRule(page, 'format');
    await titles(['The Lantern']);
    await id(page, 'split-rule-signal-bold').click();
    await titles(['The Harbour']);

    await pickRule(page, 'headings');
    await id(page, 'split-rule-level-3').click();
    await titles(['Low Tide']);

    await pickRule(page, 'numeral');
    await titles(['IV']);

    await pickRule(page, 'starts_with');
    await expect(id(page, 'split-chapters-panel')).toContainText('Type the text each chapter starts with.');
    await id(page, 'split-rule-prefix').fill('Episode');
    await id(page, 'split-rule-prefix').press('Enter');
    await titles(['Episode 4', 'Episodes are short here.']);
    await id(page, 'split-rule-prefix').fill('Episode ');
    await id(page, 'split-rule-prefix').press('Enter');
    await titles(['Episode 4']);

    await pickRule(page, 'regex');
    const pattern = id(page, 'split-rule-pattern');
    await pattern.fill('^Part [A-Z]$');
    await pattern.press('Enter');
    await titles(['Part B']);
    const maxChars = id(page, 'split-max-chars');
    const limitsTop = await maxChars.evaluate((el) => el.getBoundingClientRect().top);
    await pattern.fill('Part (');
    await pattern.press('Enter');
    const note = id(page, 'split-pattern-note');
    await expect(note).toHaveText(/^This pattern is not a valid regular expression \(.+\)\.$/);
    await expect(pattern).toHaveAttribute('aria-invalid', 'true');
    await expect(pattern).toHaveAttribute('aria-describedby', 'split-pattern-note');
    expect(await note.evaluate((el) => el.getBoundingClientRect().top)).toBeGreaterThanOrEqual(
      await pattern.evaluate((el) => el.getBoundingClientRect().bottom),
    );
    expect(await maxChars.evaluate((el) => el.getBoundingClientRect().top)).toBe(limitsTop);
    await expect(id(page, 'split-scan-error')).toHaveText('Pattern error');
    await expect(id(page, 'split-chapters-panel')).not.toContainText('No matching changes.');
    await expect(candidates(page)).toHaveCount(0);
    await expect(id(page, 'btn-split-chapters-apply')).toBeDisabled();
    await expectCleanAudit(page, 'invalid-pattern');
    await pattern.fill('^Part [A-Z]$');
    await pattern.press('Enter');
    await titles(['Part B']);
    await expect(pattern).not.toHaveAttribute('aria-invalid');
    await expect(note).not.toHaveAttribute('data-fault');
    await expect(id(page, 'split-scan-error')).toHaveCount(0);
  });

  test('a phone shows the pattern reason in Matches and Preview with Rules folded', async ({ page, runtimeErrors }) => {
    runtimeErrors.allow(/status of 400 \(Bad Request\) \(\S+\/api\/chapter-breaks\)$/);
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
    await openSplitChaptersFromRibbon(page);
    const rules = id(page, 'btn-edit-open-rules');
    await expect(rules).toHaveAttribute('aria-expanded', 'false');
    await rules.click();
    await pickRule(page, 'regex');
    const pattern = id(page, 'split-rule-pattern');
    await pattern.fill('Chapter (');
    await pattern.press('Enter');
    const reason = 'This pattern is not a valid regular expression (unclosed group).';
    await expect(pattern).toHaveAccessibleDescription(reason);
    await rules.click();
    await expect(id(page, 'split-scan-error')).toHaveText(reason);
    await expect(id(page, 'split-scan-error')).toBeInViewport({ ratio: 1 });
    await expectCleanAudit(page, 'phone-folded-pattern');
    await id(page, 'proofing-preview').click();
    await expect(page.getByText(reason, { exact: true }).filter({ visible: true })).toBeInViewport({ ratio: 1 });
    await expectCleanAudit(page, 'phone-pattern-preview');
  });

  test('the block menu offers a title, untitled text or a rename on the opening line', async ({ page }) => {
    await openStudio(page, { width: 1920, height: 1080 });
    await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
    const node = await loneChapterId(page);
    await treeRows(page).first().click();
    await id(page, 'view-mode-edit').click();
    await expect(id(page, 'text-edit-view')).toBeVisible();
    const blockWith = async (text: string) => {
      const card = page.locator(`[data-testid^="block-card-${node}-"]`).filter({ hasText: text }).first();
      return Number((await card.getAttribute('data-testid'))!.split('-').pop());
    };
    const chapter2 = await blockWith('Chapter 2');
    const favorite = await blockWith('favorite');

    // The opening block renames its chapter in place.
    await id(page, `block-card-${node}-0`).hover();
    await id(page, `block-actions-${node}-0`).click();
    await id(page, `split-chapter-title-${node}-0`).click();
    await expect(treeRows(page)).toHaveCount(1);
    await expect(treeRows(page).first()).toContainText('Chapter 1');
    await id(page, 'btn-undo').click();
    await expect(treeRows(page).first()).toContainText(LONE_TITLE);

    // A paragraph asks how it opens the chapter: as its title... The menu hangs below the block,
    // and the pointer leaves the block to reach it.
    await dismissVisibleNotices(page);
    await id(page, `block-card-${node}-${chapter2}`).hover();
    await id(page, `block-actions-${node}-${chapter2}`).click();
    await expect(id(page, `split-chapter-title-${node}-${chapter2}`)).toBeVisible();
    await expect(id(page, `split-chapter-untitled-${node}-${chapter2}`)).toBeVisible();
    await expectCleanAudit(page, 'spot-split-menu');
    await id(page, `split-chapter-title-${node}-${chapter2}`).click();
    await expect(treeRows(page)).toHaveCount(2);
    await expect(treeRows(page).nth(1)).toContainText('Chapter 2');
    await id(page, 'btn-undo').click();
    await expect(treeRows(page)).toHaveCount(1);

    // ...or as the first text of an untitled chapter, which the tree numbers.
    await id(page, 'view-mode-edit').click();
    await id(page, `block-card-${node}-${favorite}`).hover();
    await id(page, `block-actions-${node}-${favorite}`).click();
    await id(page, `split-chapter-untitled-${node}-${favorite}`).click();
    await expect(treeRows(page)).toHaveCount(2);
    await expect(treeRows(page).nth(1)).toContainText('Chapter 2');
    await expect(treeRows(page).nth(1)).not.toContainText('favorite');
    await expect(page.locator('[data-testid^="block-prose-"][data-testid$="-0"]')).toContainText(
      'Chapter 4 was his favorite',
    );
    await id(page, 'btn-undo').click();
    await expect(treeRows(page)).toHaveCount(1);

  });

  test('on a phone the dialog expands rules, previews a break and splits, and the split survives a reload', async ({
    page,
  }, testInfo) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openStudio(page, { width: 390, height: 844 });
    await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
    await openTab(page, 'manuscript');
    await id(page, 'ribbon-split-chapters').click();
    const sheet = id(page, 'split-chapters-panel');
    await expect(sheet).toBeVisible();
    await expect(candidates(page)).toHaveCount(3);
    await expectCleanAudit(page, 'phone-list');

    await id(page, 'btn-edit-open-rules').click();
    await expect(id(page, 'split-rules-pane')).toBeVisible();
    await pickRule(page, 'numeral');
    await expectCleanAudit(page, 'phone-rules');
    await pickRule(page, 'chapter_label');
    await id(page, 'btn-edit-open-rules').click();
    await expect(id(page, 'split-rules-pane')).toHaveCount(0);
    await expect(candidates(page)).toHaveCount(3);

    await candidates(page).nth(1).locator('button').last().click();
    await expect(id(page, 'proof-position')).toHaveText('2 / 3');
    await expect(id(page, 'proofing-paper')).toBeVisible();
    await expectCleanAudit(page, 'phone-preview');
    await id(page, 'proof-skip').click();
    await expect(id(page, 'btn-split-chapters-apply')).toHaveText('Split into 2 chapters');
    await id(page, 'proof-skip').click();
    await id(page, 'proofing-hits').click();
    await expect(id(page, 'btn-split-chapters-apply')).toHaveText('Split into 3 chapters');

    await settleEdit(page, LONE_TITLE, async () => {
      await id(page, 'btn-split-chapters-apply').click();
      await expect(candidates(page)).toHaveCount(0);
    });
    await expect(sheet).toBeHidden();
    await expectBackLayerReleased(page);
    // The import notice sits over the foot of the paper, where the next chapter's seam now opens.
    await dismissVisibleNotices(page);
    await expect(id(page, 'seam-open-next')).toBeVisible();
    await expectCleanAudit(page, 'phone-after-split');
    await id(page, 'toggle-left-pane').click();
    await expect(treeRows(page)).toHaveCount(3);

    await page.reload();
    if (testInfo.project.name === 'local-native') {
      await id(page, 'btn-restore-draft').click();
    } else {
      await page.locator('[data-testid^="welcome-shelf-open-"]').filter({ hasText: LONE_TITLE }).click();
    }
    await expect(id(page, 'project-title')).toHaveText(LONE_TITLE);
    await id(page, 'toggle-left-pane').click();
    await expect(treeRows(page)).toHaveCount(3);
  });

  for (const viewport of [
    { width: 1024, height: 768 },
    { width: 1366, height: 768 },
    { width: 1920, height: 1080 },
  ]) {
    test(`at ${viewport.width}x${viewport.height} spot splitting is reachable without covering prose`, async ({ page }) => {
      await openStudio(page, viewport);
      await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
      const node = await loneChapterId(page);
      await treeRows(page).first().click();
      await id(page, 'view-mode-edit').click();
      await dismissVisibleNotices(page);
      const longBlock = page.locator(`[data-testid^="block-card-${node}-"]`).filter({ hasText: PROSE }).first();
      await longBlock.hover();
      const tools = longBlock.locator('[data-testid^="block-actions-"]');
      await expect(tools).toBeVisible();
      expect(await longBlock.evaluate((block) => {
        const rail = block.querySelector('[data-testid^="block-actions-"]')!.parentElement!;
        const prose = block.querySelector('[data-block-prose]')!.getBoundingClientRect();
        return { buttons: rail.querySelectorAll('button').length, direction: getComputedStyle(rail).flexDirection,
          overlaps: rail.getBoundingClientRect().left < prose.right };
      })).toEqual({ buttons: 2, direction: 'row', overlaps: false });
      await tools.click();
      await expectCleanAudit(page, 'spot-split-menu');
      await page.locator('[data-testid^="split-chapter-untitled-"]').click();
      await expect(treeRows(page)).toHaveCount(2);
      await dismissVisibleNotices(page);
      await expectCleanAudit(page, 'spot-split-result');
    });
  }

  for (const viewport of [
    { width: 1366, height: 768 },
    { width: 1024, height: 768 },
  ]) {
    test(`the review lays out cleanly at ${viewport.width}x${viewport.height} in Light and Dark`, async ({ page }) => {
      await openStudio(page, viewport);
      await importEpubFromWelcome(page, 'lone.epub', LONE_EPUB, LONE_TITLE);
      await openSplitChaptersFromRibbon(page);
      await expect(candidates(page)).toHaveCount(3);
      await expect(id(page, 'btn-split-chapters-apply')).toHaveText('Split into 3 chapters');
      for (const theme of ['light', 'dark'] as const) {
        await page.evaluate((t) => {
          document.documentElement.dataset.theme = t;
        }, theme);
        await expectCleanAudit(page, `${theme}-${viewport.width}`);
      }
      const rules = id(page, 'btn-edit-open-rules');
      await rules.click();
      for (const kind of ['starts_with', 'regex']) {
        await pickRule(page, kind);
        if (kind === 'regex') await expect(id(page, 'split-rule-kind')).toContainText('Regular expression');
        await expect(id(page, 'split-max-chars')).toBeInViewport({ ratio: 1 });
        await expect(id(page, 'split-include-headings')).toBeInViewport({ ratio: 1 });
        const layout = await id(page, 'proofing-settings').evaluate((scroll) => {
          const settings = scroll.parentElement!;
          return {
            overflow: scroll.scrollHeight - scroll.clientHeight,
            results: settings.parentElement!.clientHeight - settings.clientHeight,
          };
        });
        expect(layout.overflow).toBe(0);
        expect(layout.results).toBeGreaterThanOrEqual(220);
        await expectCleanAudit(page, `${kind}-${viewport.width}`);
      }
    });
  }
});
