import { expect, test } from './test';
import { buildSampleEpub } from './fixtures';
import { importEpubFromWelcome, openStudio } from './helpers';

test.use({ hasTouch: true });

test('Manage and the landing shelf share a reversible order across visits, keyboard and touch', async ({ page }, testInfo) => {
  await openStudio(page);
  const covers = page.locator('[data-testid^="welcome-shelf-open-"]');
  const entries = page.locator('[data-testid^="bookshelf-entry-"]');
  const close = page.getByTestId('bookshelf-dialog').getByRole('button', { name: 'Close', exact: true });
  // Alphabetical order differs from the order of edits.
  const titles = ['First book', 'Second book'];
  for (const [i, title] of titles.entries()) {
    await importEpubFromWelcome(page, title + '.epub', buildSampleEpub({ title, chapters: 2, paragraphsPerChapter: 3 }), title);
    await page.getByTestId('ribbon-tab-file').click();
    await page.getByTestId('ribbon-open-bookshelf').click();
    await page.getByTestId('bookshelf-save-btn').click();
    await expect(entries).toHaveCount(i + 1);
    await close.click();
    await page.getByTestId('ribbon-close-book').click();
    await expect(covers).toHaveCount(i + 1);
  }

  // Native saves have one-second precision. Two saves within a second use the project ID as a tie-breaker.
  const recent = await covers.allTextContents();
  if (testInfo.project.name === 'browser-wasm') expect(recent).toEqual([...titles].reverse());
  const manual = [...recent].reverse();
  await page.getByTestId('welcome-shelf-manage').click();
  await expect(entries).toContainText(recent);
  await expect(page.getByTestId('shelf-order-recent')).toHaveAttribute('aria-checked', 'true');
  await page.getByTestId('shelf-order-custom').click();
  await page.getByTestId('shelf-move-up-1').press('Enter');
  await expect(entries).toContainText(manual);
  await expect(page.getByTestId('shelf-move-up-0')).toBeFocused();
  await expect(page.getByTestId('shelf-move-up-0')).toBeDisabled();
  await close.click();
  await expect(covers).toHaveText(manual);
  await page.reload();
  await expect(covers).toHaveText(manual);

  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByTestId('welcome-shelf-manage').tap();
  await expect(page.getByTestId('shelf-order-custom')).toHaveAttribute('aria-checked', 'true');
  await page.getByTestId('shelf-order-recent').tap();
  await expect(entries).toContainText(recent);
  await expect(page.getByTestId('shelf-move-up-0')).toHaveCount(0);
  await page.getByTestId('shelf-order-custom').tap();
  await expect(entries).toContainText(manual);
  await page.getByTestId('shelf-move-down-0').tap();
  await expect(entries).toContainText(recent);
});
