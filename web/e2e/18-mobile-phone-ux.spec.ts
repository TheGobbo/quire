import { expect, type Page, test } from './test';
import { openStudio } from './helpers';

interface AuditReport {
  clippedControls: Array<{ testId: string | null; reason: string; text: string }>;
  horizontalOverflows: Array<{ testId: string | null; scrollWidth: number; clientWidth: number }>;
  overlayOverlaps: Array<{ overlay: string | null; target: string; targetTestId: string | null }>;
  occludedControls: Array<{ testId: string | null; coveredBy: string | null }>;
  runtimeErrors: string[];
}

async function auditLayout(page: Page): Promise<AuditReport> {
  return page.evaluate(() => {
    const bridge = (window as unknown as { __quireAgent: { auditLayout: () => AuditReport } })
      .__quireAgent;
    return bridge.auditLayout();
  });
}

/** Tutorial book open, tour closed, Impose & Sewing Options open on its default tab. */
async function openImposeOptions(page: Page, viewport: { width: number; height: number }) {
  await openStudio(page, viewport);
  await page.getByTestId('welcome-tutorial-book').click();
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
  await page.getByTestId('tour-exit').click();
  await expect(page.getByTestId('tour-bar')).toHaveCount(0);
  await page.getByTestId('ribbon-tab-impose').click();
  await page.getByTestId('ribbon-impose-options').click();
  await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
  return page.getByTestId('impose-options-preview');
}

async function swipeTouch(page: Page, selector: string, dx: number, dy = 0): Promise<void> {
  const box = await page.locator(selector).boundingBox();
  if (!box) throw new Error(`Missing swipe target: ${selector}`);
  const startX = Math.round(box.x + box.width * 0.6);
  const startY = Math.round(box.y + box.height * 0.5);
  await page.evaluate(
    ({ sel, x0, y0, deltaX, deltaY }) => {
      const el = document.querySelector(sel);
      if (!el) throw new Error(`Element not found: ${sel}`);
      el.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 1,
          pointerType: 'touch',
          clientX: x0,
          clientY: y0,
        }),
      );
      el.dispatchEvent(
        new PointerEvent('pointermove', {
          bubbles: true,
          pointerId: 1,
          pointerType: 'touch',
          clientX: x0 + deltaX / 2,
          clientY: y0 + deltaY / 2,
        }),
      );
      el.dispatchEvent(
        new PointerEvent('pointerup', {
          bubbles: true,
          pointerId: 1,
          pointerType: 'touch',
          clientX: x0 + deltaX,
          clientY: y0 + deltaY,
        }),
      );
    },
    { sel: selector, x0: startX, y0: startY, deltaX: dx, deltaY: dy },
  );
}

test.describe('Mobile & phone UX invariants', () => {
  test('390x844 phone completes guided tour with top banner, single-page swipe, overlay drawer, and zero occlusions', async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await openStudio(page, { width: 390, height: 844 });

    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    // Always-banner on mobile, compact height with inline close X on Row 1 (H1, L1, L4).
    const tourBar = page.getByTestId('tour-bar');
    await expect(tourBar).toHaveAttribute('data-placement', 'banner');
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '1');
    const barBox = (await tourBar.boundingBox())!;
    expect(barBox.height).toBeLessThanOrEqual(110);
    const titleBox = (await page.getByTestId('tour-title').boundingBox())!;
    const exitBox = (await page.getByTestId('tour-exit').boundingBox())!;
    expect(Math.abs(titleBox.y - exitBox.y)).toBeLessThan(16);

    // Single-page Spread default on narrow phone stage (M3) + readable full page width.
    const book = page.getByTestId('spread-book');
    await expect(book).toHaveAttribute('data-layout-mode', 'single');
    const page1Box = (await page.getByTestId('preview-svg-page-1').boundingBox())!;
    expect(page1Box.width).toBeGreaterThanOrEqual(300);

    // Swipe left turns to page 2 and advances Step 1 (M3, M9).
    await swipeTouch(page, '[data-testid="svg-preview-stage"]', -100, 4);
    await expect(page.getByTestId('preview-svg-page-2')).toBeVisible();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '2', { timeout: 10_000 });

    // Step 2: Text view usable width (M1) + Smart Typography Apply reachable under banner (H1).
    await page.getByTestId('view-mode-edit').click();
    const firstBlock = page.locator('[data-testid^="block-card-"]').first();
    await expect(firstBlock).toBeVisible();
    const textarea = firstBlock.locator('textarea');
    const taBox = (await textarea.boundingBox())!;
    expect(taBox.width).toBeGreaterThanOrEqual(280);

    const oldText = await textarea.inputValue();
    await textarea.fill(oldText.replace(/\s*REMOVE ME\s*/g, ' ').trim());
    await firstBlock.locator('[data-testid^="save-block-"]').click();
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();

    const step2Audit = await auditLayout(page);
    expect(step2Audit.overlayOverlaps).toEqual([]);
    const applyBtn = page.getByTestId('btn-smart-apply');
    const applyBox = (await applyBtn.boundingBox())!;
    const bar2Box = (await tourBar.boundingBox())!;
    expect(applyBox.y).toBeGreaterThanOrEqual(bar2Box.y + bar2Box.height - 1);
    expect(applyBox.y + applyBox.height).toBeLessThanOrEqual(844);
    await applyBtn.click();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '3', { timeout: 10_000 });

    // Step 3: closed sidebar rings toggle-left-pane (H3), opens overlay drawer keeping canvas wide (M2).
    await page.getByTestId('ribbon-tab-structure').click();
    await expect(page.getByTestId('tour-beacon')).toBeVisible();
    await expect
      .poll(async () => {
        const toggleBox = await page.getByTestId('toggle-left-pane').boundingBox();
        const beaconBox = await page.getByTestId('tour-beacon').boundingBox();
        if (!toggleBox || !beaconBox) return 999;
        return Math.abs(beaconBox.x - toggleBox.x);
      })
      .toBeLessThan(12);

    await page.getByTestId('toggle-left-pane').click();
    await expect(page.getByTestId('left-pane-drawer')).toBeVisible();
    const canvasBox = (await page.getByTestId('canvas-area').boundingBox())!;
    expect(canvasBox.width).toBeGreaterThanOrEqual(370);

    // Selecting Chapter VII (draft) auto-closes the drawer (M2).
    await page.locator('[role="treeitem"]', { hasText: '(draft)' }).click();
    await expect(page.getByTestId('left-pane-drawer')).toHaveCount(0);
    await page.getByTestId('ribbon-rename-node').click();
    const renameInput = page.getByTestId('rename-node-title');
    await renameInput.fill((await renameInput.inputValue()).replace(/\s*\(draft\)/i, '').trim());
    await page.getByTestId('confirm-rename-node').click();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '4', { timeout: 10_000 });

    // Step 4: Book Options auto-scrolled into view (H3), zero horizontal overflow (M6), pinned preview strip (M11).
    await page.getByTestId('ribbon-tab-typeset').click();
    const moreBtn = page.getByTestId('btn-more-typeset-options');
    await expect(moreBtn).toBeInViewport();
    await moreBtn.click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    const previewPane = page.getByTestId('book-options-preview');
    await expect(previewPane).toBeVisible();
    const prevBox = (await previewPane.boundingBox())!;
    expect(prevBox.height).toBeLessThanOrEqual(240);

    const optAudit = await auditLayout(page);
    expect(optAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    expect(optAudit.overlayOverlaps).toEqual([]);

    // Collapse & expand preview strip (M11).
    const togglePreview = page.getByTestId('btn-toggle-options-preview');
    await togglePreview.click();
    await expect(previewPane).toHaveAttribute('data-collapsed', 'true');
    await togglePreview.click();
    await expect(previewPane).not.toHaveAttribute('data-collapsed', 'true');

    await page.keyboard.press('Escape');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '5', { timeout: 30_000 });

    // Step 5: Illustrations
    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '6', { timeout: 10_000 });

    // Step 6: Impose track unpins Print Output (H2), Signatures Map has zero row overlap (M8).
    await page.getByTestId('ribbon-tab-impose').click();
    const trackWidth = await page
      .locator('[data-testid="ribbon-panel-impose"] [data-q-slot="ribbon-track"]')
      .evaluate((el) => el.clientWidth);
    expect(trackWidth).toBeGreaterThanOrEqual(280);

    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });

    // High 1 & Medium 2: Sheets swipe works at 390x844 (fit zoom never overflows stage) and pill items never collide.
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');
    const pillGeom = await page.evaluate(() => {
      const toolbar = document.querySelector('[data-testid="imposed-toolbar"]');
      const ind = toolbar?.querySelector('[class*="pageIndicator"]')?.getBoundingClientRect();
      const next = toolbar?.querySelector('[data-testid="btn-next-sheet"]')?.getBoundingClientRect();
      const sw = toolbar?.querySelector('[data-testid="sheet-side-switch"]')?.getBoundingClientRect();
      return { indRight: ind?.right ?? 0, nextLeft: next?.left ?? 0, swWidth: sw?.width ?? 0 };
    });
    expect(pillGeom.indRight).toBeLessThanOrEqual(pillGeom.nextLeft + 1);
    expect(pillGeom.swWidth).toBeGreaterThanOrEqual(72);
    await swipeTouch(page, '[data-testid="imposed-sheet-stage"]', -120, 2);
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');

    const imposeOptBtn = page.getByTestId('ribbon-impose-options');
    await expect(imposeOptBtn).toBeInViewport();
    await imposeOptBtn.click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
    await page.keyboard.press('Escape');

    await page.getByTestId('ribbon-signatures-map').click();
    await expect(page.getByTestId('signatures-dialog')).toBeVisible();
    const sigOverlap = await page.evaluate(() => {
      const row = document.querySelector('[data-testid="sig-dialog-row-1"]');
      const main = row?.querySelector('[class*="sigDialogRowMain"]')?.getBoundingClientRect();
      const acts = row?.querySelector('[class*="sigDialogRowActions"]')?.getBoundingClientRect();
      if (!main || !acts) return true;
      return !(
        main.right <= acts.left + 1 ||
        acts.right <= main.left + 1 ||
        main.bottom <= acts.top + 1 ||
        acts.bottom <= main.top + 1
      );
    });
    expect(sigOverlap).toBe(false);
    await page.keyboard.press('Escape');
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '7', { timeout: 10_000 });

    // Step 8 stays compact (full-width body row) and Craft Inspector tab list shows scroll-end fade.
    await page.getByTestId('tour-next').click();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '8');
    expect((await tourBar.boundingBox())!.height).toBeLessThanOrEqual(136);
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(
      page.locator('[data-testid="craft-inspector"] [data-q-slot="tabs-list"]'),
    ).toHaveAttribute('data-scroll-end', '');
    await page.getByTestId('craft-inspector-close').click();

    // Verify StatusBar warning pill stays single-line (M4).
    const warnPill = page.getByTestId('status-warnings');
    if (await warnPill.isVisible()) {
      const wBox = (await warnPill.boundingBox())!;
      expect(wBox.height).toBeLessThanOrEqual(28);
    }

    // Finish tour cleanly and verify --q-tour-dock-top clears.
    await page.getByTestId('tour-exit').click();
    await expect(tourBar).toHaveCount(0);
    const dockTop = await page.evaluate(() =>
      document.documentElement.style.getPropertyValue('--q-tour-dock-top'),
    );
    expect(dockTop).toBe('');
  });

  test('360x740 German fits all five ribbon tabs, Settings wraps cleanly, 1p/2p toggle & Sheets swipe work, and long-press opens tooltip without click', async ({
    page,
  }) => {
    await page.addInitScript(() => {
      localStorage.setItem('quire.locale', 'de');
    });
    await openStudio(page, { width: 360, height: 740 });
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await page.getByTestId('tour-exit').click();

    // Compact 2-row phone header (3 rows total open / 2 collapsed): Search & Settings on Row 1,
    // icon-only inactive tabs + active tab text label paired with Text/Spread/Sheets on Row 2.
    const topBarBox = (await page.getByTestId('top-bar').boundingBox())!;
    expect(topBarBox.height).toBeLessThanOrEqual(82);
    const tabsBox = (await page
      .locator('[data-testid="top-bar"] [data-q-slot="tabs-list"]')
      .boundingBox())!;
    const viewSwitchBox = (await page.getByTestId('canvas-view-switch').boundingBox())!;
    expect(Math.abs(tabsBox.y - viewSwitchBox.y)).toBeLessThan(12);
    const settingsBtnBox = (await page.getByTestId('btn-settings').boundingBox())!;
    const redoBtnBox = (await page.getByTestId('btn-redo').boundingBox())!;
    expect(Math.abs(settingsBtnBox.y - redoBtnBox.y)).toBeLessThan(12);
    expect(settingsBtnBox.x + settingsBtnBox.width).toBeLessThanOrEqual(360.5);

    // Every German tab (including longest "Ausschießen") fits with active label + 4 icons at 360px (M5).
    for (const tabId of ['file', 'structure', 'edit', 'typeset', 'impose'] as const) {
      await page.getByTestId(`ribbon-tab-${tabId}`).click();
      const tabState = await page.evaluate((activeId) => {
        const list = document.querySelector('[data-testid="top-bar"] [data-q-slot="tabs-list"]')!;
        const active = document.querySelector(`[data-testid="ribbon-tab-${activeId}"]`)!;
        const activeLabel = active.querySelector('[data-q-slot="tabs-tab-label"]')!;
        const activeIcon = active.querySelector('[data-q-slot="tabs-tab-icon"]')!;
        const other = document.querySelector(
          `[data-testid="ribbon-tab-${activeId === 'file' ? 'impose' : 'file'}"]`,
        )!;
        const otherLabel = other.querySelector('[data-q-slot="tabs-tab-label"]')!;
        const otherIcon = other.querySelector('[data-q-slot="tabs-tab-icon"]')!;
        return {
          overflow: list.scrollWidth - list.clientWidth,
          activeLabelDisplay: getComputedStyle(activeLabel).display,
          activeIconDisplay: getComputedStyle(activeIcon).display,
          otherLabelDisplay: getComputedStyle(otherLabel).display,
          otherIconDisplay: getComputedStyle(otherIcon).display,
        };
      }, tabId);
      expect(tabState.overflow).toBeLessThanOrEqual(2);
      expect(tabState.activeLabelDisplay).not.toBe('none');
      expect(tabState.activeIconDisplay).toBe('none');
      expect(tabState.otherLabelDisplay).toBe('none');
      expect(tabState.otherIconDisplay).not.toBe('none');
    }
    await page.getByTestId('ribbon-tab-typeset').click();

    // Settings dialog action rows stay inside dialog bounds (M7).
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    const settingsAudit = await auditLayout(page);
    expect(settingsAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    await page.keyboard.press('Escape');

    // Toggle 1p <-> 2p spread layout (M3) is immediately visible in the pill without scrolling (Low 3).
    const book = page.getByTestId('spread-book');
    await expect(book).toHaveAttribute('data-layout-mode', 'single');
    const toggleBtn = page.getByTestId('toggle-spread-layout');
    await expect(toggleBtn).toBeInViewport();
    await toggleBtn.click();
    await expect(book).toHaveAttribute('data-layout-mode', 'spread');
    await toggleBtn.click();
    await expect(book).toHaveAttribute('data-layout-mode', 'single');

    // Long-press touch tooltip on an icon-only button shows tooltip without triggering click (M14).
    await expect(page.getByTestId('btn-zoom-in')).toBeVisible();
    const zoomBefore = await page.getByTestId('zoom-readout').textContent();
    await page.evaluate(() => {
      const btn = document.querySelector('[data-testid="btn-zoom-in"]')!;
      const r = btn.getBoundingClientRect();
      btn.dispatchEvent(
        new PointerEvent('pointerdown', {
          bubbles: true,
          pointerId: 7,
          pointerType: 'touch',
          clientX: r.left + r.width / 2,
          clientY: r.top + r.height / 2,
        }),
      );
    });
    await expect(page.getByTestId('hover-tooltip')).toBeVisible({ timeout: 2_000 });
    await page.evaluate(() => {
      const btn = document.querySelector('[data-testid="btn-zoom-in"]')!;
      const r = btn.getBoundingClientRect();
      btn.dispatchEvent(
        new PointerEvent('pointerup', {
          bubbles: true,
          pointerId: 7,
          pointerType: 'touch',
          clientX: r.left + r.width / 2,
          clientY: r.top + r.height / 2,
        }),
      );
      btn.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
    });
    expect(await page.getByTestId('zoom-readout').textContent()).toBe(zoomBefore);

    // Sheets swipe turns from Front to Back (M3 sibling).
    await page.getByTestId('ribbon-tab-impose').click();
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');
    await swipeTouch(page, '[data-testid="imposed-sheet-stage"]', -100, 2);
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');
  });

  test('844x390 landscape keeps Smart Typography, Find & Replace, Craft Inspector, and tour banner above StatusBar', async ({
    page,
  }) => {
    await openStudio(page, { width: 844, height: 390 });
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    // Single-row landscape tour banner (L1, H4) and toast clears CanvasPill (M6).
    const tourBar = page.getByTestId('tour-bar');
    await expect(tourBar).toHaveAttribute('data-placement', 'banner');
    expect((await tourBar.boundingBox())!.height).toBeLessThanOrEqual(56);
    const toast = page.getByTestId('toast-ok');
    if (await toast.isVisible()) {
      const tBox = (await toast.boundingBox())!;
      const pBox = (await page.getByTestId('preview-toolbar').boundingBox())!;
      expect(tBox.y + tBox.height).toBeLessThanOrEqual(pBox.y + 1);
    }

    // Escape closes a docked tool panel without exiting the active tour (Low 2).
    await page.getByTestId('tour-next').click();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '2');
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    // Toggling the docked left pane while scrolled in Text view during Step 2 preserves scroll without looping.
    await page.getByTestId('text-edit-view').evaluate((el) => {
      el.scrollTop = 180;
    });
    const scrollBeforeToggle = await page.getByTestId('text-edit-view').evaluate((el) => el.scrollTop);
    await page.getByTestId('toggle-left-pane').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await page.getByTestId('toggle-left-pane').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await expect(tourBar).toHaveAttribute('data-quire-tour-step', '2');
    const scrollAfterToggle = await page.getByTestId('text-edit-view').evaluate((el) => el.scrollTop);
    expect(Math.abs(scrollAfterToggle - scrollBeforeToggle)).toBeLessThanOrEqual(4);

    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('smart-typography-dialog')).toHaveCount(0);
    await expect(tourBar).toBeVisible();
    await page.getByTestId('tour-exit').click();

    // Smart Typography docks side-by-side and stays above status-bar (H4).
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    const smartBox = (await page.getByTestId('smart-typography-dialog').boundingBox())!;
    const statusBox = (await page.getByTestId('status-bar').boundingBox())!;
    expect(smartBox.width).toBeLessThanOrEqual(430);
    expect(smartBox.y + smartBox.height).toBeLessThanOrEqual(statusBox.y + 1);
    expect(statusBox.y + statusBox.height).toBeLessThanOrEqual(391);
    await page.keyboard.press('Escape');

    // Sibling: Find & Replace also docks side-by-side above status-bar (H4).
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('find-replace-dialog')).toBeVisible();
    const findBox = (await page.getByTestId('find-replace-dialog').boundingBox())!;
    expect(findBox.width).toBeLessThanOrEqual(430);
    expect(findBox.y + findBox.height).toBeLessThanOrEqual(statusBox.y + 1);
    await page.keyboard.press('Escape');

    // Craft Inspector clamps cleanly above status-bar (H4).
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    const inspBox = (await page.getByTestId('craft-inspector').boundingBox())!;
    const statusBox2 = (await page.getByTestId('status-bar').boundingBox())!;
    expect(inspBox.y + inspBox.height).toBeLessThanOrEqual(statusBox2.y + 1);
    expect(statusBox2.y + statusBox2.height).toBeLessThanOrEqual(391);
    await page.getByTestId('craft-inspector-close').click();

    // Book Options preview strip starts collapsed in landscape (M11).
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('book-options-preview')).toHaveAttribute('data-collapsed', 'true');
    await page.keyboard.press('Escape');

    // Desktop 760x700 with docked LeftPane stays in 2-up spread mode and keeps text-only ribbon tabs.
    await page.setViewportSize({ width: 760, height: 700 });
    await page.getByTestId('view-mode-spread').click();
    await expect(page.getByTestId('spread-book')).toHaveAttribute('data-layout-mode', 'spread');
    await expect(page.getByTestId('btn-theme-toggle')).toBeVisible();
    const desktopTabIconDisplay = await page
      .locator('[data-testid="ribbon-tab-file"] [data-q-slot="tabs-tab-icon"]')
      .evaluate((el) => getComputedStyle(el).display);
    expect(desktopTabIconDisplay).toBe('none');
  });

  test('coarse touch context enforces 16px input font floor, larger touch targets, clean 360px header/palette, and touch tour copy', async ({
    browser,
    baseURL,
  }) => {
    const context = await browser.newContext({
      baseURL,
      viewport: { width: 360, height: 740 },
      hasTouch: true,
      isMobile: true,
    });
    const page = await context.newPage();
    try {
      await openStudio(page, { width: 360, height: 740 });
      await page.getByTestId('welcome-tutorial-book').click();
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

      // L2: coarse-pointer tour copy mentions tapping / swiping instead of clicking / arrow keys,
      // and Step 8 banner stays compact on coarse pointers too (N2).
      await expect(page.getByTestId('tour-body')).toContainText(/swipe/i);
      for (let i = 0; i < 7; i++) {
        await page.getByTestId('tour-next').click();
      }
      await expect(page.getByTestId('tour-bar')).toHaveAttribute('data-quire-tour-step', '8');
      expect((await page.getByTestId('tour-bar').boundingBox())!.height).toBeLessThanOrEqual(136);
      await page.getByTestId('tour-exit').click();

      // M4: Row 1 controls (Undo, Redo, Search, Settings, and Native Quit) stay inside 360px on coarse pointers.
      const row1Right = await page.evaluate(() => {
        const ids = ['btn-redo', 'btn-command-palette', 'btn-settings', 'btn-quit-native'];
        let maxRight = 0;
        for (const id of ids) {
          const el = document.querySelector(`[data-testid="${id}"]`);
          if (!el) continue;
          const r = el.getBoundingClientRect();
          if (r.width > 0) maxRight = Math.max(maxRight, r.right);
        }
        return maxRight;
      });
      expect(row1Right).toBeLessThanOrEqual(360.5);
      expect((await page.getByTestId('top-bar').boundingBox())!.height).toBeLessThanOrEqual(92);

      // M12: touch target heights scale up on coarse pointers.
      const nextBtnBox = (await page.getByTestId('btn-next-spread').boundingBox())!;
      expect(nextBtnBox.height).toBeGreaterThanOrEqual(36);

      // M13 & M3: command palette enforces >= 16px font floor and zero overlapping rows on coarse.
      await page.getByTestId('btn-command-palette').click();
      await expect(page.getByTestId('command-palette-input')).toBeVisible();
      const inputFontPx = await page
        .getByTestId('command-palette-input')
        .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));
      expect(inputFontPx).toBeGreaterThanOrEqual(16);
      const paletteOverlaps = await page.evaluate(() => {
        const items = Array.from(document.querySelectorAll('[data-testid^="palette-item-"]')).slice(
          0,
          6,
        );
        let overlaps = 0;
        for (let i = 0; i < items.length - 1; i++) {
          const a = items[i]!.getBoundingClientRect();
          const b = items[i + 1]!.getBoundingClientRect();
          if (a.bottom > b.top + 1) overlaps++;
        }
        return overlaps;
      });
      expect(paletteOverlaps).toBe(0);
      await page.keyboard.press('Escape');
    } finally {
      await page.close({ runBeforeUnload: true }).catch(() => undefined);
      await context.close();
    }
  });

  test('390x844 Impose & Sewing Options keeps a short pinned strip with one control row', async ({ page }) => {
    const pane = await openImposeOptions(page, { width: 390, height: 844 });
    expect((await pane.boundingBox())!.height, 'strip height').toBeLessThanOrEqual(240);

    // Tabs and tools sit on one line: no child of the row starts below another one's bottom.
    const row = await pane.evaluate((el) =>
      [...el.firstElementChild!.children].map((c) => {
        const r = c.getBoundingClientRect();
        return { top: r.top, bottom: r.bottom };
      }),
    );
    expect(row.length).toBeGreaterThan(1);
    expect(
      Math.max(...row.map((r) => r.top)),
      'row children share one line',
    ).toBeLessThan(Math.min(...row.map((r) => r.bottom)));

    // The strip stays pinned while the form scrolls under it.
    const top = (await pane.boundingBox())!.y;
    await page.getByTestId('select-mark-tone').scrollIntoViewIfNeeded();
    await expect(page.getByTestId('select-mark-tone')).toBeInViewport();
    expect((await pane.boundingBox())!.y, 'strip top while the form scrolls').toBe(top);

    // Collapse hides the figure and keeps the row.
    const stage = pane.locator('[data-tab]');
    await expect(stage).toBeVisible();
    await page.getByTestId('btn-toggle-options-preview').click();
    await expect(pane).toHaveAttribute('data-collapsed', 'true');
    await expect(stage).toBeHidden();
    await expect(page.getByTestId('impose-preview-mode')).toBeVisible();
    await expect(page.getByTestId('toggle-print-guides-dialog')).toBeDisabled();
  });

  test('coarse touch Impose & Sewing Options: preview tools, tabs and orientation options are 36px targets', async ({
    browser,
    baseURL,
  }) => {
    const viewport = { width: 390, height: 844 };
    const context = await browser.newContext({ baseURL, viewport, hasTouch: true, isMobile: true });
    const page = await context.newPage();
    try {
      await openImposeOptions(page, viewport);
      await expect(page.getByTestId('impose-preview-side')).toBeVisible();
      const ids = [
        'toggle-print-guides-dialog',
        'btn-rotate-preview',
        'impose-preview-side',
        'impose-preview-folding',
        'impose-preview-sheet',
        'impose-preview-duplex',
        'impose-preview-creep-tab',
        'sheet-orientation-portrait-dialog',
        'sheet-orientation-landscape-dialog',
      ];
      for (const id of ids) {
        const box = (await page.getByTestId(id).boundingBox())!;
        expect(box.width, `${id}: width`).toBeGreaterThanOrEqual(36);
        expect(box.height, `${id}: height`).toBeGreaterThanOrEqual(36);
      }
    } finally {
      await page.close({ runBeforeUnload: true }).catch(() => undefined);
      await context.close();
    }
  });

  test('390x844 Impose & Sewing Options keeps labels="fit" preview tabs single-line in German', async ({
    page,
  }) => {
    await page.addInitScript(() => {
      window.localStorage.setItem('quire.locale', 'de');
    });
    await openImposeOptions(page, { width: 390, height: 844 });
    await expect(page.locator('html')).toHaveAttribute('lang', 'de');

    for (const tabId of [
      'impose-preview-folding',
      'impose-preview-sheet',
      'impose-preview-duplex',
      'impose-preview-creep-tab',
    ]) {
      await page.getByTestId(tabId).click();
      const tabBox = (await page.getByTestId(tabId).boundingBox())!;
      // Single-line item height stays compact; wrapping to two lines balloons above 40px.
      expect(tabBox.height, `${tabId} stays single-line in de`).toBeLessThanOrEqual(34);
    }
    const audit = await auditLayout(page);
    expect(audit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
  });

  test('390x844 Settings toast stays clear of footer buttons and body controls', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    // Loading the tutorial book queues an import toast; opening Settings and triggering Copy Report
    // raises a second toast so the phone modal toast cap and footer-lane placement are both exercised.
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await page.getByTestId('tour-exit').click();
    await expect(page.getByTestId('tour-bar')).toHaveCount(0);

    await page.getByTestId('btn-settings').click();
    const settingsDialog = page.getByTestId('settings-dialog');
    await expect(settingsDialog).toBeVisible();
    await page.getByTestId('settings-copy-report').click();

    const visibleToasts = page.locator('[data-testid="toast-stack"] > [data-q-persistent-overlay]:visible');
    await expect(visibleToasts).toHaveCount(1);

    const audit = await auditLayout(page);
    expect(audit.overlayOverlaps).toEqual([]);
    expect(audit.occludedControls).toEqual([]);

    // Dismissing the visible toast keeps Settings open.
    await visibleToasts.getByRole('button', { name: 'Dismiss notification' }).click();
    await expect(settingsDialog).toBeVisible();
  });
});
