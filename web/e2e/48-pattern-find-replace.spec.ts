import { dismissVisibleNotices, openStudio, openTab, settleAnimations } from './helpers';
import { expect, type Locator, type Page, test } from './test';

const DESKTOP = { width: 1366, height: 768 };
const PHONE = { width: 390, height: 844 };
const MANUSCRIPT = `# Folding

Fold pages 12-14 first, then "keep the *paste* warm" and fold 3-9 for chapter (one).

# Sewing

Sew 41-43 twice.
`;
const RANGE = String.raw`(\d+)-(\d+)`;
/** Local Native answers a bad pattern with HTTP 400, which Chrome logs. */
const BAD_PATTERN = /status of 400 \(Bad Request\) \(\S+\/api\/replace-text\)$/;

async function openBook(page: Page, viewport = DESKTOP, manuscript = MANUSCRIPT) {
  await openStudio(page, viewport);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'bindery.md', mimeType: 'text/markdown', buffer: Buffer.from(manuscript),
  });
  await expect(page.getByTestId('project-title')).toHaveText('bindery');
  await dismissVisibleNotices(page);
  await openTab(page, 'manuscript');
}

/** Ticks Regular expression in Ribbon Find and closes its options again. */
async function searchByPattern(page: Page) {
  const options = page.getByTestId('ribbon-find-options');
  await options.click();
  await page.getByRole('checkbox', { name: 'Regular expression' }).click();
  await page.keyboard.press('Escape');
  await expect(options).toBeFocused();
}

/** Nothing cut, covered or too faint, in the theme the test runs in. */
async function expectCleanAudit(page: Page) {
  await settleAnimations(page);
  expect(await page.evaluate(() => window.__quireAgent.auditLayout())).toMatchObject({
    clippedControls: [], horizontalOverflows: [], overlappingControls: [], occludedControls: [],
    offCentreControls: [], contrastIssues: [], runtimeErrors: [],
  });
}

/** What a reader sees of each mark: its lines, the letters cut or covered, and the sides with an edge. */
const readMarks = (marks: Locator) => marks.evaluateAll((els) => els.map((el) => {
  const text = el.firstChild as Text;
  const letter = document.createRange();
  const hidden = [...text.data].filter((char, i) => {
    letter.setStart(text, i);
    letter.setEnd(text, i + 1);
    const { x, y, width, height } = letter.getBoundingClientRect();
    return char.trim() && !el.contains(document.elementFromPoint(x + width / 2, y + height / 2));
  });
  // Each shadow of the ring lists its offsets, its blur and its spread.
  const ring = getComputedStyle(el).boxShadow.match(/-?[\d.]+px/g)!.map(parseFloat);
  const edge = (side: 1 | -1) => ring.some((x, i) => i % 4 === 0 && ring[i + 3]! + side * x > 0);
  return { lines: el.getClientRects().length, hidden: hidden.join(''), left: edge(-1), right: edge(1) };
}));

test.describe('Find and Replace by pattern', () => {
  test('Ribbon Find marks a pattern live, and Proofing previews and applies its groups', async ({ page }) => {
    await openBook(page);
    const id = (name: string) => page.getByTestId(name);
    const marks = id('text-edit-view').locator('mark');

    // The same characters are plain text until the option says otherwise.
    await id('ribbon-find').fill(RANGE);
    await expect(id('ribbon-find-count')).toHaveText('0 of 0');
    await expect(id('ribbon-find-options')).toHaveText('Aa.*');
    await expect(id('ribbon-find-options')).not.toHaveAttribute('data-active');
    await searchByPattern(page);
    await expect(id('ribbon-find-options')).toHaveAttribute('data-active');
    await expect(id('ribbon-find-count')).toHaveText('1 of 3');
    await expect(marks).toHaveText(['12-14', '3-9']);
    await expect(id('tree-match-badge-1')).toHaveText('2');
    await expect(id('tree-match-badge-2')).toHaveText('1');
    for (const position of ['2 of 3', '3 of 3']) {
      await id('ribbon-find').press('Enter');
      await expect(id('ribbon-find-count')).toHaveText(position);
    }
    await expect(marks).toHaveText(['41-43']);

    // Proofing opens on the same search and shows what each group puts back.
    await id('ribbon-find-replace').click();
    await expect(id('input-find-text')).toHaveValue(RANGE);
    await id('btn-edit-open-rules').click();
    await expect(id('find-regex')).toBeChecked();
    await id('btn-edit-open-rules').click();
    await expect(id('find-pattern-note')).toHaveText('$1 puts back the first group, and $$ writes a dollar sign.');
    await id('input-replace-text').fill('$2 to $1 ($$)');
    const paper = id('proofing-paper');
    await expect(paper.locator('mark')).toHaveText(['41-43']);
    await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
    await expect(paper.locator('mark')).toHaveText(['43 to 41 ($)']);
    await id('proof-next').click();
    await expect(paper.locator('mark')).toHaveText(['14 to 12 ($)', '9 to 3 ($)']);
    await expectCleanAudit(page);

    // A skipped match keeps its text; Undo takes the rest back in one step.
    await id('edit-occ-check-1-0-1').click();
    await expect(paper.locator('mark')).toHaveText(['14 to 12 ($)', '3-9']);
    await id('btn-replace-apply').click();
    await expect(id('btn-undo')).toBeEnabled();
    await id('btn-edit-review-close').click();
    await id('tree-node-1').click();
    const block = id('block-card-1-0');
    await expect(block).toContainText('Fold pages 14 to 12 ($) first');
    await expect(block).toContainText('fold 3-9');
    await id('btn-undo').click();
    await expect(block).toContainText('Fold pages 12-14 first');
  });

  test('a pattern across formatting changes only what it replaces', async ({ page }) => {
    await openBook(page);
    const id = (name: string) => page.getByTestId(name);
    await id('ribbon-find').fill('"([^"]+)"');
    await searchByPattern(page);
    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('“$1”');
    await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
    const marks = id('proofing-paper').locator('mark');
    await expect(marks).toHaveText(['“keep the ', 'paste', ' warm”']);
    await expect(id('proofing-paper').locator('em mark')).toHaveText('paste');
    await id('btn-replace-apply').click();
    await expect(id('find-replace-dialog')).toBeHidden();
    const block = id('block-card-1-0');
    await expect(block).toContainText('“keep the paste warm”');
    await expect(block.locator('em')).toHaveText('paste');
  });

  test('a pattern over a line break ends the line where the space comes back, and joins the lines elsewhere', async ({ page }) => {
    await openBook(page, DESKTOP, '# Verse\n\nRoses are red,\\\nviolets are blue.\n');
    const id = (name: string) => page.getByTestId(name);
    const paper = id('proofing-paper');
    await id('ribbon-find').fill(String.raw`red,\s(\w+)`);
    await searchByPattern(page);
    await expect(id('text-edit-view').locator('mark')).toHaveText(['red,', '↵', 'violets']);
    await id('ribbon-find-replace').click();
    await expect(paper.locator('mark')).toHaveText(['red,', '↵', 'violets']);
    await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
    await id('input-replace-text').fill('$1');
    await expect(paper.locator('mark')).toHaveText(['violets']);
    await expect(paper).toContainText('Roses are violets are blue.');
    await expect(paper.locator('br')).toHaveCount(0);
    await id('input-replace-text').fill('white, $1');
    await expect(paper.locator('mark')).toHaveText(['white,', '↵', 'violets']);
    await expect(paper.locator('br')).toHaveCount(1);
    await expectCleanAudit(page);
    await id('btn-replace-apply').click();
    await expect(id('find-replace-dialog')).toBeHidden();
    const block = id('block-card-1-0');
    await expect(block).toContainText('Roses are white,↵violets are blue.');
    await expect(block.locator('br')).toHaveCount(1);
  });

  test('groups that change places keep their readings and italics, and a pattern that changes nothing keeps Redo', async ({ page }) => {
    const kana = '<ruby>生<rt>せい</rt></ruby> <ruby>生<rt>なま</rt></ruby>';
    await openBook(page, DESKTOP, `# Kana\n\n${kana}\n\nWarm *warm* glue.\n`);
    const id = (name: string) => page.getByTestId(name);
    const paper = id('proofing-paper');
    await id('ribbon-find').fill(String.raw`(\w+) (\w+)`);
    await searchByPattern(page);
    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('$2 $1');
    await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
    await expect(paper.locator('rt')).toHaveText(['なま', 'せい']);
    await expect(paper.locator('em')).toHaveText('warm');
    await expect(paper).toContainText('warm Warm glue.');
    await expectCleanAudit(page);
    await id('btn-replace-apply').click();
    await expect(id('find-replace-dialog')).toBeHidden();
    const readings = id('block-card-1-0').locator('rt');
    await expect(readings).toHaveText(['なま', 'せい']);
    await expect(id('block-card-1-1')).toContainText('warm Warm glue.');
    await expect(id('block-card-1-1').locator('em')).toHaveText('warm');
    await id('btn-undo').click();
    await expect(readings).toHaveText(['せい', 'なま']);

    // The search still finds both. Neither is a change, so there is nothing to apply or to undo.
    await expect(id('ribbon-find-count')).toHaveText('1 of 2');
    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('$1 $2');
    await expect(id('find-replace-dialog')).toContainText('No matching changes.');
    await expect(id('btn-replace-apply')).toBeDisabled();
    await id('btn-edit-review-close').click();
    await id('btn-redo').click();
    await expect(readings).toHaveText(['なま', 'せい']);
  });

  test('unticking a change in code lists what the others do without it, and Apply writes what After shows', async ({ page }) => {
    await openBook(page, DESKTOP, '# Tabs\n\n```\na b       c d\n```\n');
    const id = (name: string) => page.getByTestId(name);
    const paper = id('proofing-paper');
    const rows = page.locator('[data-testid^="edit-occ-check-1-0-"]');
    await id('ribbon-find').fill(String.raw`(\w) +`);
    await searchByPattern(page);
    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('$1\t');
    await id('text-result-view').getByRole('radio', { name: 'After', exact: true }).click();
    // The tab after b fills the seven spaces that are there, so it is no change.
    await expect(paper).toContainText(/a {7}b {7}c {7}d/);
    await expect(rows).toHaveCount(2);

    // With the first space left alone, b stands further left and its tab is shorter.
    await id('edit-occ-check-1-0-0').click();
    await expect(rows).toHaveCount(3);
    await expect(id('edit-occ-check-1-0-1')).toBeChecked();
    await expect(id('btn-replace-apply')).toHaveText('Apply 2 changes');
    await expect(paper).toContainText(/a b {5}c {7}d/);
    await id('btn-replace-apply').click();
    await expect(id('btn-undo')).toBeEnabled();
    await id('btn-edit-review-close').click();
    await expect(id('block-card-1-0')).toContainText(/a b {5}c {7}d/);
  });

  test('there is nothing to apply while the ticked changes undo each other, until the one left out is ticked again', async ({ page }) => {
    await openBook(page, DESKTOP, '# Glue\n\nZaaa\n');
    const id = (name: string) => page.getByTestId(name);
    const rows = page.locator('[data-testid^="edit-occ-check-1-0-"]');
    await id('ribbon-find').fill('a(a)?|Z');
    await searchByPattern(page);
    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('$1$1$1');
    await expect(rows).toHaveCount(3);

    // Of the other two, one puts in the letter that the next takes out.
    await rows.first().click();
    await expect(rows).toHaveCount(1);
    await expect(rows).not.toBeChecked();
    await expect(id('btn-replace-apply')).toBeDisabled();

    await rows.click();
    await expect(rows).toHaveCount(3);
    await expect(id('btn-replace-apply')).toHaveText('Apply 3 changes');
    await id('btn-replace-apply').click();
    await expect(id('block-card-1-0')).toHaveText('aaa');
  });

  test('the current mark leaves the letters that touch it in view, and unticking it moves no text', async ({ page }) => {
    await openBook(page, DESKTOP, '# Glue\n\nThe colour of paste.\n');
    const id = (name: string) => page.getByTestId(name);
    const inWord = [{ lines: 1, hidden: '', left: false, right: true }];
    await id('ribbon-find').fill('our');
    await expect(id('ribbon-find-count')).toHaveText('1 of 1');
    expect(await readMarks(id('text-edit-view').locator('mark'))).toEqual(inWord);

    await id('ribbon-find-replace').click();
    await id('input-replace-text').fill('or');
    const mark = id('proofing-paper').locator('mark');
    for (const view of ['After', 'Now']) {
      await id('text-result-view').getByRole('radio', { name: view, exact: true }).click();
      await expect(mark).toHaveText(view === 'Now' ? 'our' : 'or');
      expect(await readMarks(mark)).toEqual(inWord);
    }
    const place = () => mark.evaluate((el) => {
      const text = document.createRange();
      text.selectNodeContents(el);
      return JSON.stringify(text.getBoundingClientRect());
    });
    const ticked = await place();
    await id('edit-occ-check-1-0-0').click();
    await expect(mark).toHaveCSS('border-top-style', 'dashed');
    expect(await place()).toBe(ticked);
    expect(await readMarks(mark)).toEqual(inWord);
  });

  // The build must follow the direction of the book, whatever the language of the interface.
  for (const [dir, front, passage] of [
    ['ltr', '', `She read it twice: "Bring the *warm glue, the bone folder and the long needle that hangs behind the door of
the press room*, then sit by the window and wait until the light has gone from the yard and the last cart has left
for the mill" and folded the letter.`],
    ['rtl', '---\nlang: he\n---\n', `היא קראה פעמיים: "הביאי את *הדבק החם, את עצם הקיפול ואת המחט הארוכה התלויה מאחורי הדלת של
חדר הדפוס*, ואז שבי ליד החלון וחכי עד שהאור ייעלם מן החצר והעגלה האחרונה תצא אל הטחנה" וקיפלה את המכתב.`],
  ] as const) {
    test(`a change over several lines and runs is one whole mark in ${dir} text`, async ({ page }) => {
      await openBook(page, DESKTOP, `${front}# A\n\n${passage}\n`);
      const id = (name: string) => page.getByTestId(name);
      await id('ribbon-find').fill('"([^"]+)"');
      await searchByPattern(page);
      await expect(id('ribbon-find-count')).toHaveText('1 of 1');
      const expectWhole = async (marks: Locator) => {
        await expect(marks).toHaveCount(3);
        const drawn = await readMarks(marks);
        expect(Math.max(...drawn.map((m) => m.lines))).toBeGreaterThan(1);
        expect(drawn.map((m) => m.hidden)).toEqual(['', '', '']);
        const [first, last] = dir === 'ltr' ? ['left', 'right'] as const : ['right', 'left'] as const;
        expect(drawn.map((m) => m[first])).toEqual([true, false, false]);
        expect(drawn.map((m) => m[last])).toEqual([false, false, true]);
      };
      await expectWhole(id('text-edit-view').locator('mark'));
      await id('ribbon-find-replace').click();
      await id('input-replace-text').fill('“$1”');
      const marks = id('proofing-paper').locator('mark');
      for (const view of ['Now', 'After']) {
        await id('text-result-view').getByRole('radio', { name: view, exact: true }).click();
        await expect(marks.first()).toHaveText(view === 'Now' ? /^"/ : /^“/);
        await expectWhole(marks);
      }
    });
  }

  for (const theme of ['light', 'dark']) {
    test(`an unfinished pattern is explained in place, with no notice and nothing moved, in ${theme}`, async ({ page, runtimeErrors }) => {
      runtimeErrors.allow(BAD_PATTERN);
      await page.addInitScript((value) => localStorage.setItem('quire.theme', value), theme);
      await openBook(page);
      const id = (name: string) => page.getByTestId(name);
      const reason = 'This pattern is not a valid regular expression (unclosed group).';
      const notices = page.locator('[data-testid="toast-stack"] > [data-q-persistent-overlay]');
      await searchByPattern(page);
      const find = id('ribbon-find');
      const label = id('ribbon-find-count');
      await find.fill('chapter');
      await expect(label).toHaveText('1 of 1');
      const resting = await id('ribbon-panel-manuscript').boundingBox();

      await find.pressSequentially(' (');
      await expect(label).toHaveText('Pattern error');
      await expect(find).toHaveAttribute('aria-invalid', 'true');
      await expect(find).toHaveAccessibleDescription(reason);
      await expect(id('text-edit-view').locator('mark')).toHaveCount(0);
      await expect(page.locator('[data-testid^="tree-match-badge-"]')).toHaveCount(0);
      expect(await id('ribbon-panel-manuscript').boundingBox()).toEqual(resting);
      await label.hover();
      await expect(page.getByRole('tooltip')).toHaveText(reason);
      await expectCleanAudit(page);
      await find.pressSequentially(String.raw`\w+)`);
      await expect(label).toHaveText('0 of 0');
      await find.fill(String.raw`chapter \(\w+\)`);
      await expect(label).toHaveText('1 of 1');

      await id('ribbon-find-replace').click();
      const note = id('find-pattern-note');
      const field = id('input-find-text');
      await expect(id('proofing-paper').locator('mark[aria-current=true]')).toHaveCount(1);
      await expect(id('proof-position')).toHaveCount(0);
      await id('btn-edit-open-rules').click();
      await expect(note).toContainText('$1');
      const option = await id('find-regex').boundingBox();
      await field.fill('chapter (');
      await expect(note).toHaveText(reason);
      await expect(field).toHaveAccessibleDescription(reason);
      expect(await id('find-regex').boundingBox()).toEqual(option);
      await expect(id('btn-replace-apply')).toBeDisabled();
      const dialog = id('find-replace-dialog');
      await expect(dialog.getByText('Pattern error', { exact: true })).toHaveCount(2);
      await expect(dialog).not.toContainText('No matching changes.');
      await expectCleanAudit(page);
      await id('btn-edit-open-rules').click();
      await expect(note).toHaveText(reason);
      await expect(note).toBeInViewport({ ratio: 1 });
      await expect(id('find-regex')).toHaveCount(0);
      await expect(notices).toHaveCount(0);
    });
  }

  test('the phone sheet keeps the whole find form in view', async ({ page, runtimeErrors }) => {
    runtimeErrors.allow(BAD_PATTERN);
    await openBook(page, PHONE);
    const id = (name: string) => page.getByTestId(name);
    await id('ribbon-find-replace').click();
    await id('input-find-text').fill(RANGE);
    await id('btn-edit-open-rules').click();
    await id('find-regex').click();
    await id('input-replace-text').fill('$1/$2');
    await expect(id('edit-totals')).toContainText('3 changes');
    for (const name of ['input-find-text', 'input-replace-text', 'find-pattern-note', 'find-case-sensitive', 'find-regex']) {
      await expect(id(name), name).toBeInViewport({ ratio: 1 });
    }
    await expectCleanAudit(page);
    await id('input-find-text').fill('(');
    await expect(id('find-pattern-note')).toHaveAttribute('data-fault');
    await id('proofing-preview').click();
    const reason = 'This pattern is not a valid regular expression (unclosed group).';
    await expect(page.getByText(reason, { exact: true }).filter({ visible: true })).toBeInViewport({ ratio: 1 });
    await expect(id('find-replace-dialog')).not.toContainText('No matching changes.');
  });
});
