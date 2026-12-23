import { dismissVisibleNotices, openStudio, openTab } from './helpers';
import { whilePending } from './pendingOperation';
import { expect, type Page, test } from './test';

// A settled locator misses the opening page if it only survived one frame.
// Record each toolbar as it mounts or changes the pages it describes.
async function watchPages(page: Page) {
  const log = await page.evaluateHandle(() => {
    const seen = new Set<string>();
    const selector = '[data-quire-spread-left-page], [data-quire-sheet-index]';
    const record = (el: Element) => {
      const kind = el.getAttribute('data-testid');
      const pages = ['spread-left-page', 'spread-right-page', 'sheet-index']
        .map((key) => el.getAttribute('data-quire-' + key)).filter(Boolean);
      seen.add([kind, ...pages].join(' '));
    };
    const observer = new MutationObserver((changes) => {
      for (const change of changes) {
        if (change.type === 'attributes') record(change.target as Element);
        for (const node of change.addedNodes) {
          if (!(node instanceof Element)) continue;
          if (node.matches(selector)) record(node);
          node.querySelectorAll(selector).forEach(record);
        }
      }
    });
    observer.observe(document.body, {
      childList: true, subtree: true,
      attributeFilter: ['data-quire-spread-left-page', 'data-quire-spread-right-page', 'data-quire-sheet-index'],
    });
    return () => {
      const pages = [...seen];
      seen.clear();
      return pages;
    };
  });
  return () => log.evaluate((take) => take());
}

async function auditCanvas(page: Page) {
  await dismissVisibleNotices(page);
  await expect.poll(() => page.evaluate(() =>
    Object.entries(window.__quireAgent.auditLayout()).filter(([, items]) => Array.isArray(items) && items.length),
  )).toEqual([]);
}

for (const [theme, memory] of [['light', 'balanced'], ['dark', 'low_memory']] as const) {
  test(`only the destination appears when switching chapters and views in ${theme} (${memory})`, async ({ page }) => {
    await page.addInitScript(([theme, memory]) => {
      localStorage.setItem('quire.theme', theme);
      localStorage.setItem('quire.memoryProfile', memory);
    }, [theme, memory]);
    await openStudio(page, { width: 1366, height: 768 });
    const id = (name: string) => page.getByTestId(name);
    const book = Array.from({ length: 8 }, (_, index) => {
      const paragraphs = Array.from({ length: index === 1 ? 60 : 2 }, (_, n) =>
        'Paragraph ' + n + '. ' + 'The bookbinder carefully trimmed the folded pages. '.repeat(16),
      );
      return ['# Chapter ' + (index + 1), ...paragraphs].join('\n\n');
    }).join('\n\n');
    await id('input-import-file').setInputFiles({
      name: 'sections.md', mimeType: 'text/markdown', buffer: Buffer.from(book),
    });
    await expect(id('preview-svg-page-1')).toBeVisible();
    const take = await watchPages(page);
    await openTab(page, 'manuscript');
    await id('tree-node-2').click();
    await expect(id('block-prose-2-59')).toBeAttached();
    await id('text-edit-scroll').evaluate((el) => new Promise<void>((resolve) => {
      el.addEventListener('scroll', () => requestAnimationFrame(() => requestAnimationFrame(() => resolve())), { once: true });
      el.scrollTop = el.scrollHeight;
    }));
    await openTab(page, 'design');
    await expect(id('pill-preview-prev-window')).toBeVisible();
    const preview = await take();
    expect(preview).toHaveLength(1);
    expect(preview[0]).toMatch(/^preview-toolbar \d+/);
    expect(Number(preview[0].split(' ')[1])).toBeGreaterThan(6);
    await auditCanvas(page);
    await openTab(page, 'print');
    await expect(id('imposed-empty-stage')).toBeVisible();
    await openTab(page, 'design');
    await expect(id('pill-preview-prev-window')).toBeVisible();
    expect(await take()).toEqual(preview);

    // Compiling from Print leaves the first reading PDF to be fetched on demand.
    await openTab(page, 'manuscript');
    await id('tree-node-6').click();
    await expect(id('block-prose-6-0')).toBeVisible();
    await openTab(page, 'print');
    await id('ribbon-impose-view').click();
    await expect(id('imposed-sheet-stage')).toBeVisible({ timeout: 45_000 });
    const sheets = await take();
    expect(sheets).toHaveLength(1);
    expect(sheets[0]).toMatch(/^imposed-toolbar \d+$/);
    await auditCanvas(page);

    const checkSpread = async (node: number) => {
      const row = id('tree-node-' + node);
      await expect(row).toHaveAttribute('aria-selected', 'true');
      const target = Number(/p\.\s*(\d+)/.exec(await row.textContent() ?? '')?.[1]);
      expect(target).toBeGreaterThan(1);
      await expect(id('spread-page-' + target).locator('canvas')).toBeVisible();
      await expect(id('pdf-paint-pending')).toHaveCount(0);
      const seen = await take();
      expect(seen).toHaveLength(1);
      expect(seen[0].split(' ')[0]).toBe('spread-toolbar');
      expect(seen[0].split(' ').slice(1).map(Number)).toContain(target);
      await auditCanvas(page);
    };
    await openTab(page, 'design');
    await checkSpread(6);
    await openTab(page, 'print');
    await expect(id('imposed-sheet-stage')).toBeVisible();
    expect(await take()).toEqual(sheets);
    await openTab(page, 'design');
    await checkSpread(6);
    await id('tree-node-4').click();
    await checkSpread(4);
    await openTab(page, 'manuscript');
    await id('tree-node-7').click();
    await expect(id('block-prose-7-0')).toBeVisible();
    await openTab(page, 'design');
    await checkSpread(7);

    // Retiring the PDF leaves the selected chapter waiting for its first preview.
    await whilePending(page, 'preview', async () => {
      await id('input-font-size').fill('12.5');
      await id('input-font-size').press('Enter');
    }, async () => {
      await expect(page.getByRole('status', { name: 'Loading…' })).toBeVisible();
      expect(await take()).toEqual([]);
      await auditCanvas(page);
    });
    await expect(id('preview-svg-page-1')).toBeVisible();
    await auditCanvas(page);
  });
}
