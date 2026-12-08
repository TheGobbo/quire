import { readFileSync } from 'node:fs';
import { type Download, expect, type Locator, type Page } from '@playwright/test';
import { extractZipEntries } from './fixtures';

export async function openStudio(
  page: Page,
  viewport: { width: number; height: number } = { width: 1280, height: 800 },
) {
  await page.setViewportSize(viewport);
  await page.goto('/studio');
  await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
  return page.locator('[data-quire-studio]');
}

export async function importEpubFromWelcome(
  page: Page,
  name: string,
  buffer: Buffer,
  expectedTitle?: string,
) {
  await page.getByTestId('input-import-epub').setInputFiles({
    name,
    mimeType: 'application/epub+zip',
    buffer,
  });
  if (expectedTitle) {
    await expect(page.getByTestId('project-title')).toHaveText(expectedTitle, { timeout: 30_000 });
  }
}

export async function importPdfFromWelcome(
  page: Page,
  name: string,
  buffer: Buffer,
  expectedTitle?: string,
) {
  await page.getByTestId('input-import-pdf').setInputFiles({
    name,
    mimeType: 'application/pdf',
    buffer,
  });
  if (expectedTitle) {
    await expect(page.getByTestId('project-title')).toHaveText(expectedTitle, { timeout: 30_000 });
  }
}

/**
 * Asserts the outer Studio shell has zero scroll drift and that the Top Bar stays pinned
 * at y = 0 while the Status Bar stays pinned flush with the bottom of the viewport.
 */
export async function expectShellPinned(page: Page) {
  const metrics = await page.evaluate(() => {
    const shell = document.querySelector('[data-quire-studio]') as HTMLElement | null;
    const topBar = document.querySelector('[data-testid="top-bar"]')?.getBoundingClientRect();
    const statusBar = document.querySelector('[data-testid="status-bar"]')?.getBoundingClientRect();
    return {
      docScrollTop: document.documentElement.scrollTop,
      bodyScrollTop: document.body.scrollTop,
      shellScrollTop: shell?.scrollTop ?? -1,
      topBarY: topBar?.y ?? -1,
      statusBottom: statusBar?.bottom ?? -1,
      innerHeight: window.innerHeight,
    };
  });
  expect(metrics.docScrollTop).toBe(0);
  expect(metrics.bodyScrollTop).toBe(0);
  expect(metrics.shellScrollTop).toBe(0);
  expect(metrics.topBarY).toBeGreaterThanOrEqual(0);
  expect(metrics.topBarY).toBeLessThanOrEqual(1);
  expect(Math.abs(metrics.statusBottom - metrics.innerHeight)).toBeLessThanOrEqual(2);
}

export async function readDownloadBuffer(download: Download): Promise<Buffer> {
  const filePath = await download.path();
  expect(filePath).toBeTruthy();
  return readFileSync(filePath!);
}

export function expectValidPdfBuffer(buf: Buffer, minBytes = 200) {
  expect(buf.subarray(0, 5).toString('ascii')).toBe('%PDF-');
  expect(buf.length).toBeGreaterThan(minBytes);
}

export function expectValidSignaturesZip(buf: Buffer, expectedCount: number) {
  const entries = extractZipEntries(buf);
  expect(entries).toHaveLength(expectedCount);
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i];
    expect(entry.name).toMatch(/\.pdf$/i);
    expectValidPdfBuffer(entry.data, 200);
  }
  return entries;
}

/** Waits until `locator` has stopped moving: two polls in a row read the same box. */
export async function expectStill(locator: Locator) {
  let lastBox = '';
  await expect
    .poll(async () => {
      const box = JSON.stringify(await locator.boundingBox());
      const still = box === lastBox;
      lastBox = box;
      return still;
    })
    .toBe(true);
}

/** All draft metadata snapshots kept in IndexedDB (both runtimes keep them in the browser). */
async function readDraftMetas(page: Page): Promise<Array<{ title: string; savedAtUnix: number }>> {
  return page.evaluate(async () => {
    const DB_NAME = 'quire-browser-drafts';
    // Opening a database that does not exist yet would create it at version 1 and block the
    // app's own upgrade, so look before opening.
    const known = await indexedDB.databases();
    if (!known.some((db) => db.name === DB_NAME)) return [];
    return new Promise<Array<{ title: string; savedAtUnix: number }>>((resolve) => {
      const open = indexedDB.open(DB_NAME);
      open.onerror = () => resolve([]);
      open.onsuccess = () => {
        const db = open.result;
        const done = (metas: Array<{ title: string; savedAtUnix: number }>) => {
          db.close();
          resolve(metas);
        };
        if (!db.objectStoreNames.contains('draft_meta')) return done([]);
        const getAll = db.transaction('draft_meta', 'readonly').objectStore('draft_meta').getAll();
        getAll.onerror = () => done([]);
        getAll.onsuccess = () => {
          const rows = Array.isArray(getAll.result)
            ? (getAll.result as Array<{ title?: unknown; savedAtUnix?: unknown }>)
            : [];
          done(
            rows
              .filter(
                (r): r is { title: string; savedAtUnix: number } =>
                  typeof r?.title === 'string' && typeof r?.savedAtUnix === 'number',
              )
              .map((r) => ({ title: r.title, savedAtUnix: r.savedAtUnix })),
          );
        };
      };
    });
  });
}

/**
 * Waits until the debounced draft snapshot of the book titled `title` is stored, so a reload
 * that follows finds a draft to recover. `sinceUnix` rejects a snapshot older than that second.
 */
export async function waitForDraftSaved(page: Page, title: string, sinceUnix = 0) {
  await expect
    .poll(
      async () => {
        const metas = await readDraftMetas(page);
        return metas.some((meta) => meta.title === title && meta.savedAtUnix >= sinceUnix);
      },
      { timeout: 30_000 },
    )
    .toBe(true);
}

/**
 * Runs `edit`, then waits for the draft snapshot that the edit schedules. The store writes it
 * about 1.4 s after the engine confirms the edit, behind any work the edit queued, so the
 * caller can then assert that the edit started nothing else (no compile, no impose).
 */
export async function settleEdit(page: Page, title: string, edit: () => Promise<void>) {
  const startedUnix = await page.evaluate(() => Math.floor(Date.now() / 1000));
  await edit();
  // The snapshot lands more than one second after the edit, so an older one never matches.
  await waitForDraftSaved(page, title, startedUnix + 1);
}
