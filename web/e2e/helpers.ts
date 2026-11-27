import { readFileSync } from 'node:fs';
import { type Download, expect, type Page } from '@playwright/test';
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
