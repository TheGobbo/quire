import { readFileSync } from 'node:fs';
import { buildSamplePdf, buildZip } from './fixtures';
import {
  chooseExport, dismissVisibleNotices, expectBackLayerReleased, importPdfFromWelcome,
  openStudio, openTab, readDownloadBuffer, settleAnimations,
} from './helpers';
import { expect, type Page, test } from './test';

const manuscript = '# Proofs\n\nThe etext has l0ve and a para- graph. A wrod and a Quireling.\n\nThe wrod is here.';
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
  expect(await page.evaluate(() => window.__quireAgent.auditLayout()), name).toMatchObject({
    clippedControls: [], horizontalOverflows: [], overlappingControls: [], occludedControls: [],
    offCentreControls: [], contrastIssues: [], runtimeErrors: [],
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
        await expect(id('word-download')).toBeVisible();
        await inspect(page, 'review-words-' + suffix);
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

test('non-replaceable groups show occurrences and jump to their manuscript block', async ({ page }) => {
  await openWords(page);
  const row = page.getByTestId('word-group-broken_hyphen');
  await expect(row.getByText('Fix in Find & Replace')).toHaveCount(0);
  await row.getByTestId('word-suggestion').click();
  await expect(row).toContainText('Check each occurrence');
  await row.getByRole('button', { name: 'Jump to text' }).click();
  await expect(page.getByTestId('review-words-dialog')).toBeHidden();
  await expect(page.getByTestId('block-card-1-0')).toContainText('para- graph');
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
    await spelling.getByText('Accept in book').click();
    await expect(id('accepted-words')).toHaveText('Accepted in this book (1)');
    await expect(spelling).toBeHidden();
    await id('accepted-words').press('Control+z');
    await expect(spelling).toBeVisible();
    await id('accepted-words').press('Control+y');
    await expect(id('accepted-words')).toHaveText('Accepted in this book (1)');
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
    await typo.getByText('Show occurrences').click();
    await expect(typo.getByText('Jump to text')).toHaveCount(2);
    await typo.getByRole('button', { name: 'word', exact: true }).click();
    await expect(id('input-find-text')).toHaveValue('wrod');
    await expect(id('input-replace-text')).toHaveValue('word');
    await id('btn-replace-apply').click();
    await expect(id('find-replace-dialog')).toBeHidden();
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
