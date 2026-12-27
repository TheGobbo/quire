import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Page } from '@playwright/test';
import { expect, test } from './test';
import { buildProofBookEpub } from './fixtures';
import { importEpubFromWelcome, openStudio, openTab } from './helpers';

const PROOF_BOOK_EPUB = buildProofBookEpub();
const EXPECTED = JSON.parse(
  readFileSync(
    resolve(dirname(fileURLToPath(import.meta.url)), 'fixtures/proof-book.expected.json'),
    'utf8',
  ),
) as {
  title: string;
  spine_files: number;
  smart_typography: { total_substitutions: number };
  replace_thread: {
    any_case: number;
    case_sensitive: number;
    with_titles_any_case: number;
    with_titles_case_sensitive: number;
  };
};

interface LayoutAudit {
  clippedControls: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  horizontalOverflows: unknown[];
  runtimeErrors: string[];
}

async function auditLayout(page: Page): Promise<LayoutAudit> {
  return page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => LayoutAudit } }).__quireAgent.auditLayout(),
  );
}

test.describe('Proof Book Studio Walk', () => {
  test('opens every chapter in Text view, edits Plain and Markup, and matches expected dry-run totals', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'proof-book.epub', PROOF_BOOK_EPUB, EXPECTED.title);

    // 1. Switch to Text view and visit every spine chapter with zero runtime errors.
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();

    const treeNodes = page.locator('[data-testid^="tree-node-"]');
    const nodeCount = await treeNodes.count();
    expect(nodeCount).toBe(EXPECTED.spine_files);

    for (let i = 0; i < nodeCount; i++) {
      await treeNodes.nth(i).click();
      await expect(page.getByTestId('text-edit-view')).toBeVisible();
    }

    // 2. Dry-run Smart Typography and Find & Replace totals match `proof-book.expected.json`
    //    before any manual edits alter counts.
    const totalOf = async (panel: ReturnType<typeof page.getByTestId>) =>
      Number(
        ((await panel.getByTestId('edit-totals').innerText()).match(/[\d,]+/)?.[0] ?? '0').replace(
          /,/g,
          '',
        ),
      );

    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-smart-typography').click();
    const smart = page.getByTestId('smart-typography-dialog');
    await expect(smart).toBeVisible();
    await expect
      .poll(() => totalOf(smart), { timeout: 30_000 })
      .toBe(EXPECTED.smart_typography.total_substitutions);
    await page.keyboard.press('Escape');
    await expect(smart).toBeHidden();

    await page.getByTestId('ribbon-find-replace').click();
    const find = page.getByTestId('find-replace-dialog');
    const rulesPane = page.getByTestId('edit-rules-pane');
    await expect(find).toBeVisible();
    await find.getByTestId('input-find-text').fill('thread');
    await find.getByTestId('btn-edit-open-rules').click();
    const totals = EXPECTED.replace_thread;
    const expectTotal = (count: number) => expect.poll(() => totalOf(find), { timeout: 30_000 }).toBe(count);
    await expectTotal(totals.with_titles_any_case);
    await rulesPane.getByTestId('find-case-sensitive').click();
    await expectTotal(totals.with_titles_case_sensitive);
    await rulesPane.getByTestId('find-include-titles').click();
    await expectTotal(totals.case_sensitive);
    await rulesPane.getByTestId('find-case-sensitive').click();
    await expectTotal(totals.any_case);
    await page.keyboard.press('Escape');
    await expect(rulesPane).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(find).toBeHidden();
    await expect(page.getByTestId('ribbon-find')).toHaveValue('thread');
    await page.getByTestId('ribbon-find').press('Escape');
    await expect(page.getByTestId('ribbon-find')).toHaveValue('');

    // 3. Edit one paragraph in Plain mode (`1. Plain Prose`) and one in Markup mode (`2. Every Inline`).
    await treeNodes.filter({ hasText: '1. Plain Prose' }).first().click();
    const oneWord = page.locator('[data-testid^="block-prose-"]').filter({ hasText: 'QP-012' }).first();
    await expect(oneWord).toBeVisible();
    await oneWord.click();
    const plainEditor = page.locator('[data-testid^="block-editor-"]').first();
    await expect(plainEditor).toBeVisible();
    await plainEditor.fill('QP-012 plain-edited');
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(oneWord).toContainText('QP-012 plain-edited');

    await treeNodes.filter({ hasText: '2. Every Inline' }).first().click();
    const markupToggle = page.getByTestId('btn-toggle-markup-mode');
    await markupToggle.click();
    await expect(markupToggle).toHaveAttribute('aria-pressed', 'true');
    const emBlock = page.locator('[data-testid^="block-prose-"]').filter({ hasText: 'QP-031' }).first();
    await expect(emBlock).toBeVisible();
    await emBlock.click();
    const markupEditor = page.locator('[data-testid^="block-editor-"]').first();
    await expect(markupEditor).toBeVisible();
    await expect(markupEditor).toHaveValue(/<i>thinly<\/i>/);
    await markupEditor.fill('QP-031 Paste is applied <i>very thinly</i>, from the centre outward.');
    await page.locator('[data-testid^="save-block-"]').first().click();
    await expect(emBlock.locator('em')).toHaveText('very thinly');
  });

  test.describe('German 1024x768 layout audit on CJK chapter', () => {
    test.use({ locale: 'de' });

    test('renders 8. 日本語と中文 cleanly at 1024x768 in German', async ({ page }) => {
      await openStudio(page, { width: 1024, height: 768 });
      await importEpubFromWelcome(page, 'proof-book.epub', PROOF_BOOK_EPUB, EXPECTED.title);

      await page.getByTestId('view-mode-edit').click();
      await expect(page.getByTestId('text-edit-view')).toBeVisible();
      await page.locator('[data-testid^="tree-node-"]').filter({ hasText: '8. 日本語と中文' }).first().click();
      await expect(page.getByTestId('text-edit-view')).toContainText('QP-191');
      await expect(page.getByTestId('text-edit-view').locator('ruby rt').first()).toHaveText('せいほん');

      const audit = await auditLayout(page);
      expect(audit.clippedControls).toEqual([]);
      expect(audit.occludedControls).toEqual([]);
      expect(audit.horizontalOverflows).toEqual([]);
      expect(audit.contrastIssues).toEqual([]);
      expect(audit.runtimeErrors).toEqual([]);
    });
  });
});
