import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, type Page } from '@playwright/test';
import { test } from '../e2e/test';
import { enginePeakMib } from './engine-memory';
import { ensureLargeBook } from './large-book.mjs';

/**
 * Times what a reader of a 3,000-chapter book waits for in the Studio, on both runtimes.
 *
 * Every wait runs inside the page: it starts at the click and ends on the first frame where the
 * new pages are decoded and painted, so Playwright's own round trips do not count. Each launch
 * writes `target/bench/studio-<runtime>-<launch>.json`, and `scripts/bench.mjs` keeps the fastest
 * launch of every metric.
 */

const OUT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../target/bench');
const BOOK_TITLE = 'The Salt Road Ledger';
/** Pages per book of the split, as in `crates/quire-cli/benches/hot_paths.rs`. */
const SPLIT_TARGET_PAGES = 800;
/** What that target suggests for this book; Suggest must wait for it before it is pressed. */
const SPLIT_BOOKS = 19;
/** Past the autosave delay that starts when an edit has settled, so the engine is writing the archive. */
const AUTOSAVE_STARTED_MS = 1600;

type Stage = 'svg-preview-stage' | 'spread-stage' | 'imposed-sheet-stage';

declare global {
  interface Window {
    __bench: {
      shown: (stage: Stage) => string | null;
      untilNew: (stage: Stage, before: string | null, startedAt: number) => Promise<number>;
      changeAt: number;
    };
  }
}

async function installProbe(page: Page) {
  await page.addInitScript(() => {
    /** What `stage` shows, or null while any of its pages is still on its way. */
    const shown = (stage: Stage) => {
      const root = document.querySelector(`[data-testid="${stage}"]`);
      if (!root || root.querySelector('[aria-busy="true"]') || root.getAttribute('aria-busy') === 'true') return null;
      const pages = [...root.querySelectorAll('[data-canvas-page]')];
      const parts = pages.map((slot) => {
        const image = slot.querySelector('img');
        if (image) return image.complete && image.naturalWidth > 0 ? image.src : null;
        const canvas = slot.querySelector('canvas');
        return canvas && canvas.width > 0 ? `page ${slot.getAttribute('data-canvas-page')}` : null;
      });
      return parts.length > 0 && parts.every((part) => part !== null) ? parts.join(' ') : null;
    };
    const untilNew = (stage: Stage, before: string | null, startedAt: number) =>
      new Promise<number>((resolve) => {
        const look = () => {
          const now = shown(stage);
          if (now !== null && now !== before) resolve(performance.now() - startedAt);
          else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      });
    window.__bench = { shown, untilNew, changeAt: 0 };
    document.addEventListener('change', () => (window.__bench.changeAt = performance.now()), true);
  });
}

/** Clicks `selector` in the page and resolves with the wait until `stage` shows something new. */
function clickToPaint(page: Page, selector: string, stage: Stage): Promise<number> {
  return page.evaluate(
    ([target, shownOn]) => {
      const element = document.querySelector<HTMLElement>(target);
      if (!element) throw new Error(`nothing to click at ${target}`);
      const before = window.__bench.shown(shownOn);
      const startedAt = performance.now();
      element.click();
      return window.__bench.untilNew(shownOn, before, startedAt);
    },
    [selector, stage] as const,
  );
}

const byTestId = (id: string) => `[data-testid="${id}"]`;
const chapterRow = (position: number) =>
  `${byTestId('book-tree-1')} [role="treeitem"][aria-posinset="${position}"]`;

/** Replaces the first paragraph in the Text view and resolves once the engine has stored it. */
async function editFirstParagraph(page: Page, text: string) {
  await page.getByTestId('view-mode-edit').click();
  await page.locator('[data-testid^="block-prose-"]').first().click();
  const editor = page.locator('[data-testid^="block-editor-"]').first();
  await editor.fill(text);
  return page.evaluate(() => {
    const save = document.querySelector<HTMLElement>('[data-testid^="save-block-"]');
    if (!save) throw new Error('the paragraph editor has no save button');
    const startedAt = performance.now();
    save.click();
    return new Promise<number>((resolve) => {
      const look = () => {
        if (document.querySelector('[data-testid^="block-editor-"]')) requestAnimationFrame(look);
        else resolve(performance.now() - startedAt);
      };
      requestAnimationFrame(look);
    });
  });
}

const round = (ms: number) => Math.round(ms * 10) / 10;

test('a 3,000-chapter book in the Studio', async ({ page, browser, nativeWorkerUrl }, testInfo) => {
  const results: Record<string, { min_ms: number; median_ms: number; samples: number }> = {};
  const record = (name: string, ...samples: number[]) => {
    const sorted = samples.toSorted((a, b) => a - b);
    results[name] = {
      min_ms: round(sorted[0]),
      median_ms: round(sorted[Math.floor(sorted.length / 2)]),
      samples: sorted.length,
    };
    console.log(`  ${testInfo.project.name.padEnd(13)}${name.padEnd(26)}${results[name].min_ms} / ${results[name].median_ms} ms`);
  };
  const studio = page.locator('[data-quire-studio]');
  await installProbe(page);

  // Cold boot: an empty cache, until the engine answers and a book can be dropped in.
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  record('boot', await page.evaluate(() => performance.now()));

  await page.getByTestId('input-import-file').setInputFiles(ensureLargeBook());
  record(
    'import_to_first_spread',
    await page.evaluate(() => window.__bench.untilNew('svg-preview-stage', null, window.__bench.changeAt)),
  );
  await expect(page.getByTestId('project-title')).toHaveText(BOOK_TITLE);
  await expect(studio).toHaveAttribute('data-quire-busy', '');

  await page.getByTestId('ribbon-tab-structure').click();
  await page.getByTestId('ribbon-split-books').click();
  const dialog = page.getByTestId('split-books-dialog');
  await expect(dialog.locator('[data-testid^="split-here-"]').first()).toBeVisible();
  const target = page.getByTestId('split-target-pages');
  await target.fill(String(SPLIT_TARGET_PAGES));
  await target.blur();
  await expect(target).toHaveValue(String(SPLIT_TARGET_PAGES));
  await expect(dialog.getByTestId('split-suggestion-summary').first()).toContainText(`${SPLIT_BOOKS} books`);
  await page.getByTestId('split-suggest').click();
  await expect(page.getByTestId('confirm-split-books')).toBeEnabled();
  record(
    'split_into_books',
    await page.evaluate(() => {
      const confirm = document.querySelector<HTMLElement>('[data-testid="confirm-split-books"]');
      if (!confirm) throw new Error('no split to confirm');
      const startedAt = performance.now();
      confirm.click();
      return new Promise<number>((resolve) => {
        const look = () => {
          if (document.querySelector('[data-testid="book-tree-1"] [role="treeitem"]')) resolve(performance.now() - startedAt);
          else requestAnimationFrame(look);
        };
        requestAnimationFrame(look);
      });
    }),
  );
  await expect(dialog).toBeHidden();
  await expect(studio).toHaveAttribute('data-quire-busy', '');
  await page.getByTestId('view-mode-spread').click();

  const switches: number[] = [];
  for (const position of [3, 9, 5, 11, 4, 10, 6, 12]) {
    switches.push(await clickToPaint(page, chapterRow(position), 'svg-preview-stage'));
    await expect(studio).toHaveAttribute('data-quire-busy', '');
  }
  record('chapter_switch', ...switches);

  const turns: number[] = [];
  await clickToPaint(page, chapterRow(3), 'svg-preview-stage');
  for (let i = 0; i < 10; i += 1) {
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    turns.push(await clickToPaint(page, byTestId('btn-next-spread'), 'svg-preview-stage'));
  }
  record('preview_read_on', ...turns);

  const edits: number[] = [];
  const refreshes: number[] = [];
  const afterAutosave: number[] = [];
  for (let i = 0; i < 4; i += 1) {
    await clickToPaint(page, chapterRow(5 + (i % 2)), 'svg-preview-stage');
    await expect(studio).toHaveAttribute('data-quire-busy', '');
    const before = await page.evaluate(() => window.__bench.shown('svg-preview-stage'));
    const saved = await editFirstParagraph(page, `The binder read this line again, pass ${i}, and kept it.`);
    edits.push(saved);
    refreshes.push(
      saved +
        (await page.evaluate(
          ([selector, old]) => {
            const startedAt = performance.now();
            document.querySelector<HTMLElement>(selector)?.click();
            return window.__bench.untilNew('svg-preview-stage', old, startedAt);
          },
          [byTestId('view-mode-spread'), before] as const,
        )),
    );
    // Move on to another chapter once the write has begun.
    await page.evaluate((wait) => new Promise((resolve) => setTimeout(resolve, wait)), AUTOSAVE_STARTED_MS);
    afterAutosave.push(await clickToPaint(page, chapterRow(9 + (i % 2)), 'svg-preview-stage'));
    await expect(studio).toHaveAttribute('data-quire-busy', '');
  }
  record('paragraph_edit', ...edits);
  record('edit_to_preview', ...refreshes);
  record('switch_during_autosave', ...afterAutosave);

  await page.getByTestId('ribbon-tab-typeset').click();
  record('compile_to_spread', await clickToPaint(page, byTestId('ribbon-compile-book'), 'spread-stage'));
  await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready');

  const pages: number[] = [];
  for (let i = 0; i < 16; i += 1) {
    pages.push(await clickToPaint(page, byTestId('btn-next-spread'), 'spread-stage'));
  }
  record('compiled_page_turn', ...pages);

  await page.getByTestId('ribbon-tab-impose').click();
  record('impose_to_sheet', await clickToPaint(page, byTestId('ribbon-impose-view'), 'imposed-sheet-stage'));
  const sheets: number[] = [];
  for (let i = 0; i < 8; i += 1) {
    sheets.push(await clickToPaint(page, byTestId('btn-next-sheet'), 'imposed-sheet-stage'));
  }
  record('sheet_turn', ...sheets);

  const work = {
    pages: Number(await studio.getAttribute('data-quire-pages')),
    sheets: Number(await studio.getAttribute('data-quire-sheets')),
  };
  mkdirSync(OUT_DIR, { recursive: true });
  writeFileSync(
    path.join(OUT_DIR, `studio-${testInfo.project.name}-${testInfo.repeatEachIndex}.json`),
    `${JSON.stringify({ peak_rss_mib: await enginePeakMib(browser, nativeWorkerUrl), work, timings: results }, null, 2)}\n`,
  );
});
