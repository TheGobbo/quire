import { dismissVisibleNotices, openTab, settleAnimations } from './helpers';
import { expect, type Page } from './test';

export const viewports = [
  { width: 1366, height: 768 }, { width: 1024, height: 768 }, { width: 390, height: 844 },
];

export async function setProofingPreferences(page: Page, theme: string, locale: string) {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.addInitScript(({ theme, locale }) => {
    localStorage.setItem('quire.theme', theme);
    localStorage.setItem('quire.locale', locale);
  }, { theme, locale });
}

export async function openImportedManuscript(page: Page, title: string) {
  await expect(page.getByTestId('project-title')).toHaveText(title);
  // The title appears before import finishes. A late success notice can cover the phone preview.
  await expect(page.getByTestId('toast-ok').filter({ hasText: title })).toBeVisible();
  await dismissVisibleNotices(page);
  await openTab(page, 'manuscript');
}

export async function inspect(page: Page, name: string) {
  await settleAnimations(page);
  await page.evaluate(() => document.fonts.ready);
  const directory = process.env.QUIRE_WORDS_SHOTS;
  if (directory) await page.screenshot({ path: `${directory}/${name}.png` });
  const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
  expect(audit.belowFoldControls.filter((control) => !control.containerScrollable), name).toEqual([]);
  expect(audit, name).toMatchObject({
    clippedControls: [], horizontalOverflows: [], overlappingControls: [], occludedControls: [],
    offCentreControls: [], contrastIssues: [], disabledParityIssues: [], overlayOverlaps: [], runtimeErrors: [],
  });
}
