import { buildSampleEpub } from './fixtures';
import { dismissVisibleNotices, importEpubFromWelcome, openStudio } from './helpers';
import { expect, test } from './test';

test.describe('Cross-engine Studio smoke', () => {
  test('boots cleanly with zero console errors, imports an EPUB, compiles, renders spread and sheets, and passes auditLayout', async ({
    page,
  }, testInfo) => {
    // Verify the landing shell on web projects (Local Native serves Studio directly at `/`).
    if (testInfo.project.name !== 'local-native') {
      await page.setViewportSize({ width: 1366, height: 860 });
      await page.goto('/');
      await expect(page).toHaveTitle(/Quire/i);
      await expect(page.getByTestId('landing-open-studio')).toBeVisible();
    }

    await openStudio(page, { width: 1366, height: 860 });

    const sample = buildSampleEpub({
      title: 'Cross-Engine Codex',
      chapters: 3,
      paragraphsPerChapter: 6,
    });
    await importEpubFromWelcome(page, 'cross-engine.epub', sample, 'Cross-Engine Codex');
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 40_000 });

    // Full compile settles to ready with real page counts.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
    expect(compiled.pages).toBeGreaterThan(0);

    // Imposed Sheets view renders cleanly across all browser engines.
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });
    const sheetsTelemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    expect(sheetsTelemetry.sheets).toBeGreaterThan(0);

    // Compiled Spread view returns cleanly and passes the layout, contrast, and occlusion audit.
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('spread-toolbar')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('spread-page-1')).toBeVisible({ timeout: 30_000 });
    await dismissVisibleNotices(page);
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.horizontalOverflows).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);
    expect(audit.overlappingControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.runtimeErrors).toEqual([]);
  });
});
