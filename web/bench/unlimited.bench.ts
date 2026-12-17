import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect } from '@playwright/test';
import { waitForDraftSaved } from '../e2e/helpers';
import { test } from '../e2e/test';
import { enginePeakMib } from './engine-memory';
import { ensureLargeBook } from './large-book.mjs';

/**
 * Typesets all 3,000 chapters as one volume with the page limit lifted, which is what a reader
 * gets from Settings, Unlimited. Local Native has the machine's memory and has to finish. Browser
 * WASM has 4 GiB at most: running out is expected, and then the book must come back from the
 * shelf with nothing lost. `make bench ARGS="--unlimited"` runs it.
 */

const OUT_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../target/bench');
const BOOK_TITLE = 'The Salt Road Ledger';
const MINUTES = 60_000;

test('3,000 chapters as one volume', async ({ page, browser, nativeWorkerUrl, runtimeErrors }, testInfo) => {
  runtimeErrors.allow(/out of memory/i);
  await page.addInitScript(() => localStorage.setItem('quire.maxCompilePagesOverride', '0'));
  const studio = page.locator('[data-quire-studio]');
  await page.goto('/studio');
  await page.getByTestId('input-import-file').setInputFiles(ensureLargeBook());
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
  await expect(studio).toHaveAttribute('data-quire-busy', '');
  const inBrowser = testInfo.project.name === 'browser-wasm';
  if (inBrowser) await waitForDraftSaved(page, BOOK_TITLE);

  await page.getByTestId('ribbon-tab-typeset').click();
  const startedAt = Date.now();
  await page.getByTestId('ribbon-compile-book').click();
  const outOfMemory = page.getByTestId('welcome-oom-note');
  const ready = page.locator('[data-quire-compile-state="ready"]');
  await expect(outOfMemory.or(ready)).toBeVisible({ timeout: 25 * MINUTES });
  const ranOut = await outOfMemory.isVisible();
  const result = {
    outcome: ranOut ? 'out_of_memory' : 'compiled',
    ms: Date.now() - startedAt,
    pages: ranOut ? null : Number(await studio.getAttribute('data-quire-pages')),
    peak_rss_mib: await enginePeakMib(browser, nativeWorkerUrl),
  };
  console.log(`  ${testInfo.project.name} ${JSON.stringify(result)}`);
  mkdirSync(OUT_DIR, { recursive: true });
  writeFileSync(
    path.join(OUT_DIR, `unlimited-${testInfo.project.name}.json`),
    `${JSON.stringify(result, null, 2)}\n`,
  );

  if (!inBrowser) {
    expect(ranOut).toBe(false);
    return;
  }
  if (!ranOut) return;
  await page.getByTestId('btn-restore-draft').click();
  await expect(page.getByTestId('project-title')).toHaveText(BOOK_TITLE);
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
});
