import { SUPPORTED_LOCALES } from '../src/i18n/registry';
import { dismissVisibleNotices, openStudio, openTab } from './helpers';
import { inspect, setProofingPreferences, viewports } from './proofing';
import { expect, test } from './test';

const manuscript = '# The railway\n\nI waited... by the bridge. "Mind the gap," she said.\n\nChapter Two\n\nThe train arrived... at the station.';

for (const { code: locale } of SUPPORTED_LOCALES) {
  for (const theme of ['light', 'dark']) {
    test(`proofing keeps scope, inline rules and results reachable in ${theme} (${locale})`, async ({ page }, testInfo) => {
      await setProofingPreferences(page, theme, locale);
      await openStudio(page, viewports[0]);
      const id = (name: string) => page.getByTestId(name);
      await id('input-import-file').setInputFiles({
        name: 'railway.md', mimeType: 'text/markdown', buffer: Buffer.from(manuscript),
      });
      await expect(id('project-title')).toHaveText('railway');
      await dismissVisibleNotices(page);
      await openTab(page, 'manuscript');
      await id('ribbon-find-replace').click();
      await id('input-find-text').fill('the');
      await id('input-replace-text').fill('one');
      const rules = id('btn-edit-open-rules');

      for (const viewport of viewports) {
        await page.setViewportSize(viewport);
        const phone = viewport.width === 390;
        for (const tool of ['find', 'smart', 'chapters']) {
          if (tool !== 'find' || viewport !== viewports[0]) {
            if (phone) await id('proofing-tool').click();
            await id('proofing-tool-' + tool).click();
          }
          const suffix = [tool, testInfo.project.name, locale, theme, viewport.width].join('-');
          await expect(rules).toHaveAttribute('aria-expanded', 'false');
          await expect(id(tool === 'chapters' ? 'split-review-tree' : 'edit-review-tree')).toBeInViewport();
          if (tool === 'find') {
            await expect(id('input-find-text')).toHaveValue('the');
            await expect(id('input-replace-text')).toHaveValue('one');
          } else if (tool === 'smart') {
            await expect(id('diff-card-1-0')).toContainText('waited');
            await expect(id('diff-card-1-2')).toContainText('arrived');
          } else {
            await expect(id('split-review-tree').getByRole('treeitem')).toHaveCount(1);
          }
          await inspect(page, suffix);
          await rules.click();
          await expect(id('edit-scope')).toBeInViewport({ ratio: 1 });
          const sample = tool === 'find' ? 'find-regex' : tool === 'smart' ? 'smart-rule-ellipsis' : 'split-rule-kind';
          await expect(id(sample)).toBeInViewport();
          await inspect(page, 'rules-' + suffix);
          await page.keyboard.press('Escape');
          await expect(rules).toBeFocused();
          await expect(rules).toHaveAttribute('aria-expanded', 'false');
          if (phone) await id('proofing-preview').click();
          await expect(id('proof-open-text')).toBeInViewport();
          if (tool === 'chapters') {
            await expect(id('proof-position')).toHaveCount(0);
            await expect(id('text-result-view')).toHaveCount(0);
          } else {
            await id('proof-next').click();
            await expect(id('proof-position')).toHaveText(/^2 \/ /);
            await id('text-result-view').getByRole('radio').last().click();
            await expect(id('proofing-paper').locator('mark[aria-current=true]').first()).toBeInViewport();
          }
          await page.mouse.move(0, 0);
          await inspect(page, 'preview-' + suffix);
          if (phone) await id('proofing-hits').click();
        }
      }
    });
  }
}
