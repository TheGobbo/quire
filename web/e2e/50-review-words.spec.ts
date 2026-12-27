import { readFileSync } from 'node:fs';
import { buildSamplePdf, buildZip } from './fixtures';
import {
  chooseExport, dismissVisibleNotices, expectBackLayerReleased, importPdfFromWelcome,
  openStudio, openTab, readDownloadBuffer,
} from './helpers';
import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { inspect, setProofingPreferences, viewports } from './proofing';
import { expect, type Page, test } from './test';

const manuscript = '# Proofs\n\nThe etext has l0ve and a para- graph. A wrod and a Quireling.\n\nThe wrod is here. More l0ve in the e\u00adtext.';
const aff = Buffer.from('SET UTF-8\nTRY abcdefghijklmnopqrstuvwxyz\n');
const dic = Buffer.from('11\nproofs\nthe\nhas\nand\na\nword\nis\nhere\nparagraph\nlove\ntext\n');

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

async function openWords(page: Page, viewport = viewports[0], source = manuscript) {
  const requests = await catalog(page);
  await openStudio(page, viewport);
  await page.getByTestId('input-import-file').setInputFiles({
    name: 'review.md', mimeType: 'text/markdown', buffer: Buffer.from(source),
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

for (const { code: locale } of SUPPORTED_LOCALES) {
  for (const theme of ['light', 'dark']) {
    test(`word and dictionary controls remain reachable in ${theme} (${locale})`, async ({ page }, testInfo) => {
      await setProofingPreferences(page, theme, locale);
      const requests = await openWords(page, viewports[0], manuscript + '\n\n~~~\nl0ve\n~~~');
      const scope = JSON.parse(readFileSync(`src/i18n/locales/${locale}.json`, 'utf8'))['edit.scopeManuscript'];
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
        const correction = 'Donaudampfschifffahrtsgesellschaft';
        await id('word-custom-replace').fill(correction);
        await id('word-replace-menu').click();
        await id('word-replace-all').click();
        const confirm = id('word-replace-confirm');
        await expect(confirm.getByText(scope)).toBeVisible();
        await expect(confirm.locator('bdi')).toHaveText(['l0ve', correction]);
        // A long replacement can move below the original, but must not break a short word.
        expect(await confirm.locator('bdi').first().evaluate((word) =>
          word.clientHeight <= Math.ceil(parseFloat(getComputedStyle(word).lineHeight)))).toBe(true);
        await expect(id('word-review-in-find')).toBeVisible();
        await expect(id('word-confirm-all')).toBeEnabled();
        await inspect(page, 'confirm-' + suffix);
        await page.keyboard.press('Escape');
        await expect(confirm).toBeHidden();
        await expect(id('word-custom-replace')).toHaveValue(correction);
        await hits();
        await id('word-group-broken_hyphen').click();
        await expect(current).toHaveText('para- graph');
        await expect(id('proof-position')).toHaveCount(0);
        await expect(id('word-replace-menu')).toHaveCount(0);
        await expect(id('word-custom-replace')).toHaveValue('');
        await expect(id('word-replace-one')).toBeDisabled();
        await expect(id('text-result-view')).toHaveCount(0);
        await id('word-custom-replace').click();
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
        await expect(current).toHaveText('etext');
        await expect(id('word-replace-one')).toBeDisabled();
        await expect(id('word-replace-menu')).toHaveCount(0);
        await id('proof-next').click();
        await expect(current).toHaveText('e\u00adtext');
        await expect(id('word-replace-one')).toHaveCount(0);
        await expect(id('word-open-find-replace')).toBeEnabled();
        await expect(id('proof-open-text')).toBeEnabled();
        await inspect(page, 'inspect-' + suffix);
        await hits();
        const rules = id('btn-edit-open-rules');
        await expect(rules).toHaveAttribute('aria-expanded', 'false');
        await expect(id('word-filter')).toHaveCount(0);
        await inspect(page, 'hits-' + suffix);
        await rules.click();
        await expect(id('word-language')).toHaveCount(0);
        await inspect(page, 'rules-' + suffix);
        await page.keyboard.press('Escape');
        await expect(rules).toHaveAttribute('aria-expanded', 'false');
        await expect(rules).toBeFocused();
        await rules.click();
        await id('word-dictionary').click();
        await expect(rules).toHaveAttribute('aria-expanded', 'false');
        await expect(id('word-language')).toBeVisible();
        await expect(id('word-download')).toBeVisible();
        await inspect(page, 'dictionary-' + suffix);
        await rules.click();
        await expect(id('word-dictionary')).toHaveAttribute('aria-expanded', 'false');
        await id('word-dictionary').click();
        await id('word-language').click();
        await expect(id('select-book-language')).toBeInViewport();
        await page.keyboard.press('Escape');
        await expect(id('word-group-source_marker')).toHaveAttribute('aria-current', 'true');
        await id('word-dictionary').click();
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
  await id('word-dictionary').click();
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
  await id('word-toggle-filter').click();
  await expect(id('word-filter')).toBeFocused();
  await id('word-filter').press('Control+f');
  await expect(id('input-find-text')).toBeFocused();
  await id('proofing-tool-words').click();
  await id('word-dictionary').click();
  await id('word-language').click();
  await expect(id('select-book-language')).toBeInViewport();
  await expect(id('review-words-dialog')).toBeHidden();
  await page.keyboard.press('Escape');
  await expect(id('review-words-dialog')).toBeVisible();
  await expect(id('word-group-mixed_digit')).toBeVisible();
});

test('Escape dismisses a suggestion before Rules and leaves typed corrections uncommitted', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  await id('word-toggle-filter').click();
  await id('word-filter').fill('l0ve');
  await expect(id('word-group-broken_hyphen')).toHaveCount(0);
  await id('word-filter').press('Escape');
  await expect(id('word-toggle-filter')).toBeFocused();
  await expect(id('word-filter')).toHaveCount(0);
  await id('word-group-broken_hyphen').click();
  await id('btn-edit-open-rules').click();
  const field = id('word-custom-replace');
  await field.fill('passage');
  await page.getByRole('button', { name: 'Show suggestions' }).click();
  await expect(id('word-suggestion')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(id('word-suggestion')).toBeHidden();
  await expect(field).toHaveValue('passage');
  await expect(id('btn-edit-open-rules')).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Escape');
  await expect(id('btn-edit-open-rules')).toBeFocused();
  await expect(id('word-group-broken_hyphen')).toBeVisible();
  await expect(field).toHaveValue('passage');
});

test('cancelling a bulk change on another occurrence page preserves the draft and cursor', async ({ page }) => {
  await catalog(page);
  await openStudio(page);
  const id = (name: string) => page.getByTestId(name);
  await id('input-import-file').setInputFiles({
    name: 'repeated.md', mimeType: 'text/markdown',
    buffer: Buffer.from('# Proofs\n\n' + Array(185).fill('l0ve').join(' ')),
  });
  await expect(id('project-title')).toHaveText('repeated');
  await openTab(page, 'manuscript');
  await id('ribbon-review-words').click();
  await id('proof-prev').click();
  await expect(id('proof-position')).toHaveText('185 / 185');
  await id('word-custom-replace').fill('love');
  await id('word-replace-menu').click();
  await id('word-replace-all').click();
  await expect(id('word-confirm-all')).toHaveText('Apply 185 changes');
  await id('word-cancel-all').click();
  await expect(id('proof-position')).toHaveText('185 / 185');
  await expect(id('word-custom-replace')).toHaveValue('love');
  await id('text-result-view').getByText('Now').click();
  await expect(id('proofing-paper').locator('mark[aria-current=true]')).toHaveText('l0ve');
});

test('a broken hyphen previews and applies in Review Words, with one undoable change', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  const row = id('word-group-broken_hyphen');
  await expect(row).toContainText('→ paragraph');
  await row.click();
  const current = id('proofing-paper').locator('mark[aria-current=true]');
  await expect(current).toHaveText('para- graph');
  const field = id('word-custom-replace');
  await expect(field).toHaveValue('');
  await expect(id('word-replace-one')).toBeDisabled();
  await expect(id('word-suggestion')).toHaveCount(0);
  await field.press('ArrowDown');
  await expect(id('word-suggestion')).toBeVisible();
  await field.press('Enter');
  await expect(field).toHaveValue('paragraph');
  await expect(row).toBeVisible();
  await expect(current).toHaveText('paragraph');
  await id('text-result-view').getByText('Now').click();
  await expect(current).toHaveText('para- graph');
  await expect(id('proof-skip')).toHaveCount(0);
  await id('text-result-view').getByText('After').click();
  await expect(current).toHaveText('paragraph');
  await id('word-replace-one').click();
  await expect(row).toBeHidden();
  await expect(id('word-selected')).toBeVisible();
  await expect(id('review-words-dialog')).toBeVisible();
  await expect(id('proofing-paper')).toContainText('a paragraph.');
  await page.keyboard.press('Control+z');
  await expect(row).toBeVisible();
  await page.keyboard.press('Control+y');
  await expect(id('proofing-paper')).toContainText('a paragraph.');
  await id('btn-edit-review-close').click();
  await expect(id('block-card-1-0')).toContainText('a paragraph.');
});

test('Undo and Redo follow the last hide before touching the book history', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  await id('word-group-broken_hyphen').click();
  await id('word-allow').click();
  await expect(id('accepted-words')).toHaveText('Allowed (1)');
  await id('word-group-mixed_digit').click();
  await id('proof-next').click();
  await id('word-hide').click();
  await expect(id('word-group-mixed_digit')).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await expect(id('proof-position')).toHaveText('2 / 2');
  await expect(id('accepted-words')).toHaveText('Allowed (1)');
  await page.keyboard.press('Control+y');
  await expect(id('word-group-mixed_digit')).toHaveCount(0);
  await page.keyboard.press('Control+z');
  await expect(id('word-group-mixed_digit')).toBeVisible();
  await page.keyboard.press('Control+z');
  await expect(id('accepted-words')).toHaveText('Allowed (0)');
  await expect(id('word-group-broken_hyphen')).toBeVisible();
});

test('a session hide survives unguarded dismissal and can be reversed', async ({ page }) => {
  await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  const row = id('word-group-mixed_digit');
  await row.click();
  await id('word-hide').click();
  await expect(row).toHaveCount(0);
  await id('toast-action-neutral').click();
  await expect(row).toHaveAttribute('aria-current', 'true');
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

test('Review Words replaces only the reviewed hits when the editor sees more matches', async ({ page }) => {
  await catalog(page);
  await openStudio(page, viewports[0]);
  const id = (name: string) => page.getByTestId(name);
  const source = 'pgdp-based pgdp pgdp’s PGDP.';
  await id('input-import-file').setInputFiles({
    name: 'scope.md', mimeType: 'text/markdown', buffer: Buffer.from('# Proofs\n\n' + source + '\n\nOther l0ve.'),
  });
  await expect(id('project-title')).toHaveText('scope');
  await dismissVisibleNotices(page);
  await openTab(page, 'manuscript');
  await id('ribbon-review-words').click();
  const group = id('word-group-source_marker');
  await group.click();
  const paper = id('proofing-paper');
  const current = paper.locator('mark[aria-current=true]');
  await expect(paper.locator('mark')).toHaveText(['pgdp', 'PGDP']);
  await paper.locator('mark').last().click();
  await expect(id('proof-position')).toHaveText('2 / 2');
  await expect(current).toHaveText('PGDP');
  await id('word-custom-replace').fill('proof');
  await expect(current).toHaveText('proof');
  await id('word-replace-one').click();
  await expect(paper).toContainText('pgdp-based pgdp pgdp’s proof.');
  await page.keyboard.press('Control+z');
  await expect(paper).toContainText(source);
  await group.click();
  await id('word-custom-replace').fill('proof');
  await id('word-replace-menu').click();
  await id('word-replace-all').click();
  await expect(id('word-confirm-all')).toHaveText('Apply 2 changes');
  await expect(id('word-replace-confirm')).toContainText('2 more matches outside this review');
  await id('word-review-in-find').click();
  await expect(id('input-find-text')).toHaveValue('pgdp');
  await expect(id('input-replace-text')).toHaveValue('proof');
  await expect(id('btn-replace-apply')).toBeEnabled();
  await expect(id('btn-replace-apply')).toHaveText('Apply 2 changes');
  await expect(id('edit-skipped-badge')).toHaveText('2 skipped');
  for (const ordinal of [0, 1, 2, 3]) {
    await expect(id('edit-occ-check-1-0-' + ordinal)).toBeChecked({ checked: ordinal % 2 === 1 });
  }
  await id('btn-back-to-review-words').click();
  await expect(id('word-custom-replace')).toHaveValue('proof');
  await expect(id('dialog-dirty-guard')).toHaveCount(0);
  await id('word-replace-menu').click();
  await id('word-replace-all').click();
  await id('word-confirm-all').click();
  await expect(group).toBeHidden();
  await expect(paper).toContainText('pgdp-based proof pgdp’s proof.');
  await page.keyboard.press('Control+z');
  await expect(group).toBeVisible();
  await expect(paper).toContainText(source);
});

test('unsafe matches keep Find and Text available and recover the same filtered occurrence on reopen', async ({ page }) => {
  const requests = await openWords(page);
  const id = (name: string) => page.getByTestId(name);
  await id('word-toggle-filter').click();
  await id('word-filter').fill('etext');
  await id('word-group-source_marker').click();
  await expect(id('word-selected')).toHaveText('etext');
  const mark = id('proofing-paper').locator('mark[aria-current=true]');
  await expect(mark).toHaveText('etext');
  await expect(id('word-replace-one')).toBeDisabled();
  await expect(id('word-replace-menu')).toHaveCount(0);
  await id('proof-next').press('ArrowRight');
  await expect(id('proof-position')).toHaveText('2 / 2');
  await expect(mark).toHaveText('e\u00adtext');
  await expect(id('review-words-dialog').locator('mark')).toHaveCount(1);
  await expect(id('word-replace-one')).toHaveCount(0);
  await expect(id('word-open-find-replace')).toBeEnabled();
  await id('word-custom-replace').fill('text');
  await id('word-open-find-replace').click();
  await expect(id('input-find-text')).toHaveValue('e\u00adtext');
  await expect(id('input-replace-text')).toHaveValue('text');
  await id('btn-edit-open-rules').click();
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
    await id('word-dictionary').click();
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
      await id('word-dictionary-proof').getByRole('button').click();
      await expect(id('word-dictionary-proof')).toContainText('Selected');
      await id('word-dictionary').click();
    };
    await chooseDictionary();
    const unknown = (word: string) => id('word-group-unknown_word').filter({ has: page.locator('strong', { hasText: word }) });
    const spelling = unknown('Quireling');
    await spelling.click();
    await expect(id('word-selected')).toHaveText('Quireling');
    await id('word-allow').click();
    await expect(id('accepted-words')).toHaveText('Allowed (1)');
    await expect(spelling).toBeHidden();
    await page.keyboard.press('Control+z');
    await expect(spelling).toBeVisible();
    await page.keyboard.press('Control+y');
    await expect(id('accepted-words')).toHaveText('Allowed (1)');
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
    await expect(id('word-allowed-list').getByRole('listitem')).toHaveCount(1);
    await page.getByRole('button', { name: 'Restore “Quireling”', exact: true }).click();
    await expect(spelling).toBeVisible();
    const typo = unknown('wrod');
    await typo.click();
    await expect(id('word-selected')).toHaveText('wrod');
    await expect(id('word-open-find-replace')).toHaveCount(0);
    await id('word-custom-replace').click();
    await expect(id('word-suggestion').filter({ hasText: /^word$/ })).toBeVisible();
    await id('word-suggestion').filter({ hasText: /^word$/ }).click();
    await expect(id('word-custom-replace')).toHaveValue('word');
    await id('word-replace-menu').click();
    await expect(id('word-replace-all')).toHaveText('Replace all (2)');
    await id('word-replace-all').click();
    await expect(id('word-replace-confirm')).toContainText('Replace “wrod” with “word”?');
    await expect(id('word-replace-confirm')).toContainText('Manuscript');
    await expect(id('word-confirm-all')).toHaveText('Apply 2 changes');
    await page.keyboard.press('Escape');
    await expect(typo).toBeVisible();
    await expect(id('word-custom-replace')).toHaveValue('word');
    await id('word-replace-menu').click();
    await id('word-replace-all').click();
    await id('word-confirm-all').click();
    await expect(id('proofing-paper')).toContainText('The word is here');
    await expect(id('btn-edit-review-close')).toBeEnabled();
    await expect(typo).toBeHidden();
    await page.keyboard.press('Control+z');
    await expect(typo).toBeVisible();
    await page.keyboard.press('Control+y');
    await expect(id('proofing-paper')).toContainText('The word is here');
    await expect(typo).toBeHidden();
    await expect(id('word-selected')).toBeVisible();
    await id('btn-edit-review-close').click();
    await expect(id('block-card-1-0')).toContainText('A word and a Quireling');
    await expect(id('block-card-1-1')).toContainText('The word is here');
    await id('ribbon-review-words').click();
    await id('word-dictionary').click();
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
