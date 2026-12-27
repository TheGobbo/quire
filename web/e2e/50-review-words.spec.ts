import { readFileSync } from 'node:fs';
import { buildSamplePdf, buildZip } from './fixtures';
import {
  chooseExport, dismissVisibleNotices, expectBackLayerReleased, importPdfFromWelcome,
  openStudio, openTab, readDownloadBuffer, settleAnimations,
} from './helpers';
import { expect, type Page, test } from './test';

const manuscript = '# Proofs\n\nThe etext has l0ve and a para- graph. A wrod and a Quireling.\n\nThe wrod is here. More l0ve in the e\u00adtext.';
const aff = Buffer.from('SET UTF-8\nTRY abcdefghijklmnopqrstuvwxyz\n');
const dic = Buffer.from('11\nproofs\nthe\nhas\nand\na\nword\nis\nhere\nparagraph\nlove\ntext\n');
const viewports = [
  { width: 1366, height: 768 }, { width: 1024, height: 768 }, { width: 390, height: 844 },
];

/** Exercise the public pack bytes with no dependency on the currently deployed site. */
async function catalog(page: Page) {
  const requests: string[] = [];
  await page.route('**/dictionaries/**', async (route) => {
    const { pathname } = new URL(route.request().url());
    requests.push(pathname);
    if (!/^\/dictionaries\/(manifest\.json|packs\/en-US\.zip)$/.test(pathname)) return route.abort();
    await route.fulfill({
      headers: { 'Access-Control-Allow-Origin': '*' },
      body: readFileSync('public' + pathname),
      contentType: pathname.endsWith('.json') ? 'application/json' : 'application/zip',
    });
  });
  return requests;
}

async function openWords(page: Page, viewport = viewports[0]) {
  const requests = await catalog(page);
  await openStudio(page, viewport);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'review.md', mimeType: 'text/markdown', buffer: Buffer.from(manuscript),
  });
  await expect(page.getByTestId('project-title')).toHaveText('review');
  await dismissVisibleNotices(page);
  await openTab(page, 'manuscript');
  expect(requests).toEqual([]);
  await page.getByTestId('ribbon-review-words').click();
  await expect(page.getByTestId('word-group-mixed_digit')).toContainText('l0ve');
  await expect(page.getByTestId('word-group-source_marker')).toContainText('etext');
  await expect(page.getByTestId('word-group-broken_hyphen')).toContainText('para- graph');
  await expect(page.getByTestId('word-group-unknown_word')).toHaveCount(0);
  await expect.poll(() => requests).toEqual(['/dictionaries/manifest.json']);
  return requests;
}

async function inspect(page: Page, name: string) {
  await settleAnimations(page);
  await page.evaluate(() => document.fonts.ready);
  const directory = process.env.QUIRE_WORDS_SHOTS;
  if (directory) await page.screenshot({ path: `${directory}/${name}.png` });
  const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
  expect(audit.belowFoldControls.filter((control) => !control.containerScrollable), name).toEqual([]);
  expect(audit, name).toMatchObject({
    clippedControls: [], horizontalOverflows: [], overlappingControls: [], occludedControls: [],
    offCentreControls: [], contrastIssues: [], disabledParityIssues: [], overlayOverlaps: [], runtimeErrors: [],
  });
}

for (const locale of ['en', 'de', 'fr']) {
  for (const theme of ['light', 'dark']) {
    test(`word and dictionary controls remain reachable in ${theme} (${locale})`, async ({ page }, testInfo) => {
      await page.emulateMedia({ reducedMotion: 'reduce' });
      await page.addInitScript(({ theme, locale }) => {
        localStorage.setItem('quire.theme', theme);
        localStorage.setItem('quire.locale', locale);
      }, { theme, locale });
      const requests = await openWords(page);
      await expect(page.getByTestId('toast-ok')).toHaveCount(0);
      const id = (name: string) => page.getByTestId(name);
      for (const viewport of viewports) {
        const suffix = `${testInfo.project.name}-${theme}-${viewport.width}` + (locale === 'en' ? '' : '-' + locale);
        await page.setViewportSize(viewport);
        const phone = viewport.width === 390;
        const hits = async () => { if (phone) await id('proofing-hits').click(); };
        const current = id('proofing-paper').locator('mark[aria-current=true]');
        await id('word-group-mixed_digit').click();
        await expect(current).toHaveText('l0ve');
        await id('word-custom-replace').fill('love');
        await expect(current).toHaveText('love');
        await id('proof-next').click();
        await expect(id('proof-position')).toHaveText('2 / 2');
        await page.mouse.move(0, 0);
        await inspect(page, 'replace-all-' + suffix);
        await hits();
        await id('word-group-broken_hyphen').click();
        await expect(current).toHaveText('para- graph');
        await id('word-suggestion').click();
        await expect(current).toHaveText('paragraph');
        await page.mouse.move(0, 0);
        await inspect(page, 'review-words-' + suffix);
        if (locale === 'en') {
          await id('word-replace-one').hover();
          await expect(page.getByRole('tooltip')).toHaveText('Replace only the highlighted occurrence.');
          await inspect(page, 'hover-' + suffix);
          await page.mouse.move(0, 0);
        }
        await hits();
        await id('word-group-source_marker').click();
        await expect(id('word-replace-one')).toBeDisabled();
        await expect(id('proof-open-text')).toBeEnabled();
        await inspect(page, 'inspect-' + suffix);
        await hits();
        const rules = id('btn-edit-open-rules');
        if (await rules.getAttribute('aria-expanded') === 'true') await rules.click();
        await inspect(page, 'hits-' + suffix);
        await rules.click();
        await expect(id('word-download')).toBeVisible();
        await inspect(page, 'rules-' + suffix);
        await id('word-manage').click();
        await expect(id('starter-dictionary-de-de')).toBeVisible();
        await inspect(page, 'dictionaries-' + suffix);
        await page.keyboard.press('Escape');
        await expect(id('word-group-mixed_digit')).toBeVisible();
      }
      expect(requests).toEqual(['/dictionaries/manifest.json']);
    });
  }
}

test('Print Check offers an optional review and the matching pack downloads only on request', async ({ page }) => {
  const requests = await openWords(page);
  const id = (key: string) => page.getByTestId(key);
  await id('btn-edit-review-close').click();
  await openTab(page, 'print');
  await id('ribbon-impose-download').click();
  await expect(id('preflight-download-anyway')).toBeEnabled({ timeout: 60000 });
  await id('preflight-review-words').click();
  await expect(id('export-preflight-dialog')).toBeHidden();
  await expect(id('word-download')).toContainText('English (US)');
  expect(requests).toEqual(['/dictionaries/manifest.json']);
  await id('word-download').click();
  await expect(id('word-dictionary')).toContainText('English (US)');
  await expect(id('word-group-unknown_word').filter({ hasText: 'Quireling' }).first()).toBeVisible();
  expect(requests).toEqual(['/dictionaries/manifest.json', '/dictionaries/packs/en-US.zip']);
  await id('word-manage').click();
  const entry = id('installed-dictionary-en-us');
  await expect(entry).toContainText('MIT / BSD');
  await entry.getByRole('button', { name: 'Remove' }).click();
  await expect(entry).toBeHidden();
});

test('the book language link reveals the language selector and Ctrl+F switches proofing passes', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  await id('word-filter').press('Control+f');
  await expect(id('input-find-text')).toBeFocused();
  await id('proofing-tool-words').click();
  await id('word-language').click();
  await expect(id('select-book-language')).toBeInViewport();
  await expect(id('review-words-dialog')).toBeHidden();
});

test('a broken hyphen previews and applies in Review Words, with one undoable change', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  const row = id('word-group-broken_hyphen');
  await expect(row).toContainText('→ paragraph');
  await row.click();
  const current = id('proofing-paper').locator('mark[aria-current=true]');
  await expect(current).toHaveText('para- graph');
  await expect(id('word-custom-replace')).toHaveValue('paragraph');
  await expect(id('proof-skip')).toHaveCount(0);
  await id('text-result-view').getByText('After').click();
  await expect(current).toHaveText('paragraph');
  await id('word-replace-one').click();
  await expect(row).toBeHidden();
  await expect(id('word-selected')).toBeVisible();
  await expect(id('review-words-dialog')).toBeVisible();
  await expect(id('proofing-paper')).toContainText('a paragraph.');
  await id('accepted-words').press('Control+z');
  await expect(row).toBeVisible();
  await id('accepted-words').press('Control+y');
  await expect(id('proofing-paper')).toContainText('a paragraph.');
  await id('btn-edit-review-close').click();
  await expect(id('block-card-1-0')).toContainText('a paragraph.');
});

test('a session hide survives unguarded dismissal and can be reversed', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  const row = id('word-group-mixed_digit');
  await row.click();
  await id('word-hide').click();
  await expect(row).toHaveCount(0);
  await page.keyboard.press('Escape');
  await expect(id('review-words-dialog')).toBeHidden();
  await expect(id('dialog-dirty-guard')).toHaveCount(0);
  await id('ribbon-review-words').click();
  await expect(id('word-show-hidden')).toHaveText('Show hidden (1)');
  await id('word-show-hidden').click();
  await expect(row).toBeVisible();
});

test('unsafe matches keep Find and Text available and recover the same filtered occurrence on reopen', async ({ page }) => {
  const requests = await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  await id('word-filter').fill('etext');
  await id('word-group-source_marker').click();
  await expect(id('word-selected')).toHaveText('etext');
  await expect(id('review-words-dialog')).toContainText('Check each occurrence');
  await expect(id('review-words-dialog').locator('mark')).toHaveText('etext');
  await expect(id('word-replace-one')).toBeDisabled();
  await expect(id('word-replace-all')).toHaveCount(0);
  await id('word-custom-replace').fill('text');
  await id('proof-next').press('ArrowRight');
  await expect(id('proof-position')).toHaveText('2 / 2');
  await id('word-open-find-replace').click();
  await expect(id('input-find-text')).toHaveValue('etext');
  await expect(id('input-replace-text')).toHaveValue('text');
  await expect(id('find-whole-word')).toHaveAttribute('aria-pressed', 'false');
  await id('btn-back-to-review-words').click();
  await expect(id('word-filter')).toHaveValue('etext');
  await expect(id('proof-position')).toHaveText('2 / 2');
  await id('proof-open-text').click();
  await expect(id('review-words-dialog')).toBeHidden();
  await expect(id('block-card-1-1')).toBeInViewport();
  await id('ribbon-review-words').click();
  await expect(id('proof-position')).toHaveText('2 / 2', { timeout: 3000 });
  await expect(id('word-filter')).toHaveValue('etext');
  await expect(id('word-group-source_marker')).toHaveAttribute('aria-current', 'true');
  expect(requests).toEqual(['/dictionaries/manifest.json']);
});

test('a custom dictionary survives reload, accepted words travel with the book, and a suggestion fixes every hit',
  async ({ page }) => {
    await openWords(page);
    const id = (name: string) => page.getByTestId(name);
    await id('word-manage').click();
    await id('dictionary-files').setInputFiles([
      { name: 'proof.aff', mimeType: 'text/plain', buffer: aff },
      { name: 'proof.dic', mimeType: 'text/plain', buffer: dic },
    ]);
    const installed = id('installed-dictionary-proof');
    await expect(installed).toBeVisible();
    await id('dictionary-files').setInputFiles({
      name: 'collection.oxt', mimeType: 'application/zip', buffer: buildZip(['fr', 'es'].flatMap((stem) => [
        { name: stem + '.aff', data: aff }, { name: stem + '.dic', data: dic },
      ])),
    });
    await expect(id('dictionary-variant')).toBeVisible();
    await id('dictionary-variant').click();
    await page.getByRole('option', { name: 'fr' }).click();
    await page.getByRole('button', { name: 'Install variant' }).click();
    for (const tag of ['fr', 'es']) {
      const entry = id('installed-dictionary-' + tag);
      await entry.getByRole('button', { name: 'Remove' }).click();
      await expect(entry).toBeHidden();
    }
    await page.keyboard.press('Escape');
    await expect(id('review-words-dialog')).toBeVisible();
    const chooseDictionary = async () => {
      await id('word-dictionary').click();
      await page.getByRole('option', { name: 'proof', exact: true }).click();
    };
    await chooseDictionary();
    const unknown = (word: string) => id('word-group-unknown_word').filter({ has: page.locator('strong', { hasText: word }) });
    const spelling = unknown('Quireling');
    await spelling.click();
    await expect(id('word-selected')).toHaveText('Quireling');
    await id('word-allow').click();
    await expect(id('accepted-words')).toHaveText('Allowed in book (1)');
    await expect(spelling).toBeHidden();
    await id('accepted-words').press('Control+z');
    await expect(spelling).toBeVisible();
    await id('accepted-words').press('Control+y');
    await expect(id('accepted-words')).toHaveText('Allowed in book (1)');
    await id('btn-edit-review-close').click();
    const download = page.waitForEvent('download');
    await (await chooseExport(page, 'quire')).click();
    const buffer = await readDownloadBuffer(await download);
    await expectBackLayerReleased(page);
    await page.reload();
    await id('welcome-dropzone').waitFor();
    await id('input-import-file').setInputFiles({ name: 'review.quire', mimeType: 'application/zip', buffer });
    await expect(id('project-title')).toHaveText('review');
    await dismissVisibleNotices(page);
    await openTab(page, 'manuscript');
    await id('ribbon-review-words').click();
    await chooseDictionary();
    await expect(unknown('wrod')).toBeVisible();
    await expect(spelling).toBeHidden();
    await id('accepted-words').click();
    await page.getByRole('button', { name: 'Restore', exact: true }).click();
    await expect(spelling).toBeVisible();
    const typo = unknown('wrod');
    await typo.click();
    await expect(id('word-selected')).toHaveText('wrod');
    await id('word-suggestion').filter({ hasText: 'word' }).click();
    await expect(id('word-custom-replace')).toHaveValue('word');
    await expect(id('word-replace-all')).toHaveText('Replace all (2)');
    await id('word-open-find-replace').click();
    await expect(id('input-find-text')).toHaveValue('wrod');
    await expect(id('input-replace-text')).toHaveValue('word');
    await expect(id('find-whole-word')).toHaveAttribute('aria-pressed', 'true');
    await id('btn-back-to-review-words').click();
    await expect(id('word-selected')).toHaveText('wrod');
    await expect(id('word-custom-replace')).toHaveValue('word');
    await id('word-replace-all').click();
    await expect(typo).toBeHidden();
    await expect(id('word-selected')).toBeVisible();
    await id('btn-edit-review-close').click();
    await expect(id('block-card-1-0')).toContainText('A word and a Quireling');
    await expect(id('block-card-1-1')).toContainText('The word is here');
    await id('ribbon-review-words').click();
    await id('word-manage').click();
    await installed.getByRole('button', { name: 'Remove' }).click();
    await expect(installed).toBeHidden();
  });

test('pre-typeset PDFs offer dictionaries but no text proofing', async ({ page }) => {
  await catalog(page);
  await openStudio(page);
  await importPdfFromWelcome(page, 'proof.pdf', buildSamplePdf({ title: 'PDF proof' }), 'PDF proof');
  await expect(page.getByTestId('ribbon-review-words')).toHaveCount(0);
  await page.keyboard.press('Control+k');
  await page.getByTestId('command-palette-input').fill('Review Words');
  await expect(page.getByTestId('palette-item-review-words')).toHaveCount(0);
  await page.getByTestId('command-palette-input').fill('Dictionaries');
  await page.getByTestId('palette-item-dictionaries').click();
  await expect(page.getByTestId('starter-dictionary-en-us')).toBeVisible();
});
