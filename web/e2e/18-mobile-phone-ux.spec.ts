import { expect, type Locator, type Page, test } from './test';
import { buildSampleEpub, buildSamplePdf } from './fixtures';
import {
  applyPreviewedEndings,
  chooseSectionAction,
  inspectOtherChapter,
  closeTutorialGuide,
  dismissVisibleNotices,
  exerciseWidows,
  showSignaturesView,
  turnOnWidowGuard,
  expectBackLayerReleased,
  expectOverrideInReach,
  expectRingOn,
  expectTutorialStepDone,
  importEpubFromWelcome,
  importPdfFromWelcome,
  openOptionsSection,
  openStudio,
  ribbonControl,
  rowNodeId,
  startTutorialFromWelcome,
  TUTORIAL_GUIDE_SURFACES,
  TUTORIAL_STEP_COUNT,
  openTab,
  settleAnimations,
} from './helpers';

test('Inspector text navigation follows the chosen finding until an edit invalidates the layout', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 390, height: 844 });
  const paragraphs = Array.from({ length: 120 }, (_, i) =>
    'Here is a paragraph. ' + 'The binders arranged sheets carefully before pressing the books. '.repeat(1 + i * 5 % 7)
    + 'This is the last sentence of this book.',
  );
  await id('input-import-file').setInputFiles({
    name: 'repeated.md', mimeType: 'text/markdown',
    buffer: Buffer.from(['# Narrative', ...paragraphs].join('\n\n')),
  });
  await id('preview-svg-page-1').waitFor();
  await id('ribbon-tab-design').click();
  await id('switch-widow-control').click();
  await id('ribbon-compile-book').click();
  await expect(id('spread-toolbar')).toBeVisible();
  await id('status-inspector-toggle').click();
  const actions = page.locator('[data-testid^="widow-edit-"]');
  await expect(actions.nth(1)).toBeVisible();
  const total = await actions.count();
  await actions.last().click();
  await id('phone-return-back').click();
  await expect(actions.last()).toBeFocused();
  await actions.last().click();
  await expect(id('phone-return-pos')).toHaveText(`${total} of ${total}`);
  await id('phone-return-next').click();
  await expect(id('phone-return-pos')).toHaveText(`1 of ${total}`);
  await id('block-prose-1-0').click();
  await id('delete-block-1-0').click();
  await expect(id('block-prose-1-0')).toHaveText(paragraphs[1]!);
  await expect(id('phone-return-next')).toHaveCount(0);
  await id('phone-return-back').click();
  await expect(id('inspector-compile-btn')).toBeVisible();
});

test('Inspector returns to the last visited page or text action beyond the first list page', async ({ page }) => {
  const id = (name: string) => page.getByTestId(name);
  await openStudio(page, { width: 390, height: 844 });
  await id('input-import-file').setInputFiles({
    name: 'short-ends.epub', mimeType: 'application/epub+zip',
    buffer: buildSampleEpub({ chapters: 58, paragraphsPerChapter: 8 }),
  });
  await id('preview-svg-page-1').waitFor();
  await id('ribbon-tab-design').click();
  await id('ribbon-compile-book').click();
  await expect(id('spread-toolbar')).toBeVisible();
  await id('status-inspector-toggle').click();
  await id('inspector-trailing-show-more').click();
  for (const action of ['edit', 'page']) {
    const rows = page.locator(`[data-testid^="trailing-${action}-"]`);
    const total = await rows.count();
    expect(total).toBeGreaterThan(50);
    await rows.first().click();
    await id('phone-return-prev').click();
    await expect(id('phone-return-pos')).toHaveText(`${total} of ${total}`);
    await id('phone-return-back').click();
    const target = rows.nth(total - 1);
    await expect(target).toBeFocused();
    await expect(target).toBeInViewport({ ratio: 1 });
    await target.click({ trial: true });
  }
});

/**
 * The Status Bar keeps the compile state whole on every bar. The short endings and widows readout,
 * its one finding outside the warnings count, comes next and may lose only its end. Every other
 * readout gives way before either, and a phone bottom sheet makes the whole bar inert.
 */
for (const locale of ['en', 'de'] as const) {
  test(`${locale}: the compile state stays whole, then the findings, while other readouts give way first`, async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.addInitScript((code) => localStorage.setItem('quire.locale', code), locale);
    await openStudio(page, { width: 1366, height: 768 });
    await id('input-import-file').setInputFiles({
      name: 'short-ends.epub', mimeType: 'application/epub+zip',
      buffer: buildSampleEpub({ chapters: 58, paragraphsPerChapter: 8 }),
    });
    await id('preview-svg-page-1').waitFor();
    await id('ribbon-tab-design').click();
    // Isolated lines only show with the widow guard off.
    if ((await id('switch-widow-control').getAttribute('aria-checked')) === 'true') {
      await id('switch-widow-control').click();
    }
    await id('ribbon-compile-book').click();
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 60_000 });
    await expect(studio).toHaveAttribute('data-quire-widows', /^[1-9]\d*$/, { timeout: 60_000 });
    await expect(id('status-short-ends')).toBeVisible();
    await expect(id('status-widows')).toBeVisible();
    const bar = id('status-bar');
    for (const [width, height] of [[1366, 768], [1024, 768], [844, 390], [390, 844], [320, 844]] as const) {
      const where = `${locale} ${width}x${height}`;
      await page.setViewportSize({ width, height });
      // The portrait phone bar makes each link a full-height target.
      const linkHeight = width <= 640 ? 36 : 26;
      await expect.poll(() => bar.evaluate((el, minHeight) => {
        // Whole: inside every clipping box around it, clear of a fade that marks a cut.
        const whole = (node: Element) => {
          const box = node.getBoundingClientRect();
          if (box.width === 0) return false;
          for (let a = node.parentElement; a && a !== el.parentElement; a = a.parentElement) {
            const style = getComputedStyle(a);
            const clip = a.getBoundingClientRect();
            const fade = style.maskImage !== 'none' ? 24 : 0;
            if ((style.overflowX !== 'visible' || fade) && (box.left < clip.left - 0.5
              || box.right > clip.right - fade + 0.5 || box.top < clip.top - 0.5
              || box.bottom > clip.bottom + 0.5)) return false;
          }
          return true;
        };
        const telemetry = el.querySelector('[data-testid="status-telemetry"]')!;
        const badge = telemetry.querySelector('[data-testid="status-compile-badge"]')!;
        const findings = el.querySelector('[data-seg="layout"]')!;
        const links = [...findings.querySelectorAll('button')];
        const findingsCut = findings.scrollWidth > findings.clientWidth + 0.5;
        // Readouts after the badge that still show any part of themselves.
        const readoutsShown = [...telemetry.querySelectorAll('[data-seg]')]
          .filter((seg) => seg.getClientRects().length && seg.getBoundingClientRect().width > 0)
          .some((seg) => {
            const box = seg.getBoundingClientRect();
            for (let a = seg.parentElement; a && a !== telemetry.parentElement; a = a.parentElement) {
              const clip = a.getBoundingClientRect();
              if (getComputedStyle(a).overflowX !== 'visible' && (box.left >= clip.right - 0.5 || box.top >= clip.bottom - 0.5)) return false;
            }
            return true;
          });
        return {
          badge: whole(badge) && badge.scrollWidth <= badge.clientWidth + 0.5,
          // The first finding always starts on the bar. Its end goes only once no readout is left.
          findings: links.length === 2
            && links[0]!.getBoundingClientRect().left < findings.getBoundingClientRect().right - 1,
          order: !findingsCut || !readoutsShown,
          wide: findingsCut ? 'cut' : 'whole',
          links: links.every((b) => b.getBoundingClientRect().height >= minHeight),
        };
      }, linkHeight), where).toMatchObject({
        badge: true, findings: true, order: true, links: true, ...(width >= 1024 ? { wide: 'whole' } : {}),
      });
      // A finding cut at the bar's end is covered by its own box; nothing else may cover a control.
      const findings = page.locator('[data-seg="layout"]');
      const cut = await findings.evaluate((el) => el.scrollWidth > el.clientWidth + 0.5);
      const audit = await auditLayout(page);
      const inBar = (testId: string | null) => Boolean(testId?.startsWith('status-'));
      expect([
        ...audit.horizontalOverflows.filter((o) => inBar(o.testId)),
        ...audit.occludedControls.filter((o) => inBar(o.testId) && !(cut && o.testId === 'status-widows')),
      ], where).toEqual([]);
    }
    // A phone bottom sheet covers the bar, so nothing on it takes focus or a tap.
    await page.setViewportSize({ width: 390, height: 844 });
    await id('ribbon-tab-design').click();
    await expect(page.locator('#phone-ribbon-sheet')).toBeVisible();
    expect(await bar.evaluate((el) => [...el.children].every((child) => child.closest('[inert]')))).toBe(true);
  });
}

interface AuditReport {
  offCentreControls: Array<{ testId: string | null; dx: number; dy: number }>;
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

/**
 * Shown notices cover no control and no watched preview. Read once the stack is placed (two
 * frames), not polled, so a notice that covers something until it expires still fails.
 */
async function expectNoticesCoverNothing(page: Page, where: string): Promise<void> {
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
  const audit = await auditLayout(page);
  expect([...audit.occludedControls, ...audit.overlayOverlaps], where).toEqual([]);
}

// A notice can outlast the whole highlight. Check immediately, before it could expire.
async function expectSpacingChangesClear(page: Page) {
  expect(await page.locator('[data-testid="toast-ok"]:visible').count()).toBe(0);
  const changes = page.locator('[data-tutorial-change]');
  await expect(changes).toHaveCount(2);
  for (const row of await changes.all()) {
    await expect(row).toBeInViewport({ ratio: 1 });
    await expectReachableField(page, (await row.getAttribute('data-testid'))!);
  }
}

/** The phone strip must spell out the setting value even while its dialog is open. */
async function expectStripInstruction(page: Page, value: string) {
  const strip = page.getByTestId('tutorial-strip');
  await expect(strip).toContainText(value);
  const clipped = await strip.evaluate((el) =>
    [...el.querySelectorAll('span:not(.q-sr-only)')]
      .filter((s) => s.clientWidth && (s.scrollWidth > s.clientWidth + 1 || s.scrollHeight > s.clientHeight + 1))
      .map((s) => s.textContent),
  );
  expect(clipped).toEqual([]);
}

/** A drawn ring can still be underneath an opaque scroll cue or an earlier success message. */
async function expectGuidedField(page: Page, id: string) {
  await expectRingOn(page, id);
  await expectReachableField(page, id);
}

async function expectReachableField(page: Page, id: string) {
  const field = page.getByTestId(id);
  const clear = await field.evaluate((el) => {
    const r = el.getBoundingClientRect();
    const panel = el.closest('[data-q-slot="sheet-toolbar"], [data-q-slot="dialog"]');
    const cue = panel?.querySelector('[data-testid="dialog-scroll-cue"]');
    return (!cue || r.bottom <= cue.getBoundingClientRect().top) &&
      [r.top + 2, r.bottom - 2].every((y) => el.contains(document.elementFromPoint(r.left + r.width / 2, y)));
  });
  expect(clear, `${id} visible and tappable through its full height`).toBe(true);
}

/** Tutorial book open, tutorial closed, Impose & Sewing Options open on its default tab. */
async function openImposeOptions(page: Page, viewport: { width: number; height: number }) {
  await openStudio(page, viewport);
  await startTutorialFromWelcome(page);
  await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
  await closeTutorialGuide(page);
  await openTab(page, 'print');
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
  test('390x844 phone runs the tutorial in its bottom dock with single-page swipe, overlay drawer, phone sheets, and zero occlusions', async ({
    page,
  }) => {
    test.setTimeout(150_000);
    await openStudio(page, { width: 390, height: 844 });

    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    const studio = page.locator('[data-quire-studio]');
    const step = (n: number) => expect(studio).toHaveAttribute('data-quire-tutorial-step', String(n));
    const rows = () =>
      page
        .locator('[data-testid="tutorial-dock"] [data-testid="tutorial-pips"] [data-state]')
        .evaluateAll((els) => els.map((el) => el.getAttribute('data-state')));

    // The guide is a full-width bottom dock resting on the status bar, its close on the header row.
    const dock = page.getByTestId('tutorial-dock');
    const strip = page.getByTestId('tutorial-strip');
    await expect(dock).toBeVisible();
    await step(1);
    const dockBox = (await dock.boundingBox())!;
    const statusBox = (await page.getByTestId('status-bar').boundingBox())!;
    expect(dockBox.width).toBeGreaterThanOrEqual(389);
    expect(Math.abs(dockBox.y + dockBox.height - statusBox.y)).toBeLessThanOrEqual(1);
    const stepButtonBox = (await page.getByTestId('tutorial-step-button').boundingBox())!;
    const closeBox = (await page.getByTestId('tutorial-close').boundingBox())!;
    expect(Math.abs(stepButtonBox.y - closeBox.y)).toBeLessThan(16);
    // The guide confirms that the sample opened without a notice covering the page.
    await expect(page.getByTestId('toast-ok')).toHaveCount(0);
    await expectNoticesCoverNothing(page, 'step 1 phone dock');

    // Single-page Spread default on the narrow phone stage. Folded to its strip, the guide leaves
    // the page its readable full width.
    const book = page.getByTestId('spread-book');
    await expect(book).toHaveAttribute('data-layout-mode', 'single');
    await page.getByTestId('tutorial-expand').click();
    await expect(strip).toBeVisible();
    await expect(dock).toHaveCount(0);
    await expect
      .poll(async () => (await page.getByTestId('preview-svg-page-1').boundingBox())!.width)
      .toBeGreaterThanOrEqual(300);
    await page.getByTestId('tutorial-expand').click();
    await expect(dock).toBeVisible();

    // Swipe left turns to page 2.
    await swipeTouch(page, '[data-testid="svg-preview-stage"]', -100, 4);
    await expect(page.getByTestId('preview-svg-page-2')).toBeVisible();
    await expectTutorialStepDone(page, 1);

    // edit: the phone key bar takes the dock's slot, keeping the ring on Apply.
    await step(2);
    await expectRingOn(page, 'view-mode-edit');
    await page.getByTestId('view-mode-edit').click();
    const firstBlock = page.locator('[data-testid^="block-card-"]').first();
    await expect(firstBlock).toBeVisible();
    const textarea = firstBlock.locator('textarea');
    const taBox = (await textarea.boundingBox())!;
    expect(taBox.width).toBeGreaterThanOrEqual(280);

    await expect(textarea).toBeFocused();
    const original = await textarea.inputValue();
    const selection = await textarea.evaluate((el: HTMLTextAreaElement) =>
      el.value.slice(el.selectionStart, el.selectionEnd));
    expect(selection).toBe('PIZZA ');
    await page.keyboard.press('Backspace');
    await expect(textarea).toHaveValue(original.replace('PIZZA ', ''));
    // On portrait phones, Apply/Discard live in the portaled 36px phone key bar.
    await expect(page.getByTestId('phone-key-bar')).toBeVisible();
    const applyBlock = page.getByTestId('phone-key-bar').locator('[data-testid^="save-block-"]');
    await expect(applyBlock).toHaveAccessibleName(/^Apply block /);
    await expectRingOn(page, (await applyBlock.getAttribute('data-testid'))!);
    await expect(page.locator(TUTORIAL_GUIDE_SURFACES)).toHaveCount(1);
    await applyBlock.click();
    await expect(dock).toBeVisible();
    await expect.poll(rows).toEqual(['done']);
    await expectTutorialStepDone(page, 2);

    // quotes, Smart Typography: a phone ribbon command rings its tab until the tab's sheet shows it; the
    // full-screen review sheet keeps the strip at its foot and Apply above the strip.
    await expectRingOn(page, 'ribbon-tab-manuscript');
    await openTab(page, 'manuscript');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await expectRingOn(page, 'ribbon-smart-typography');
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    await expect(strip).toBeVisible();

    // The sheet ends above the strip once the strip publishes its height.
    await expect.poll(async () => (await auditLayout(page)).overlayOverlaps).toEqual([]);
    const applyBtn = page.getByTestId('btn-smart-apply');
    await expectRingOn(page, 'btn-smart-apply');
    const applyBox = (await applyBtn.boundingBox())!;
    const stripBox = (await strip.boundingBox())!;
    expect(stripBox.y + stripBox.height).toBeGreaterThanOrEqual(843);
    expect(applyBox.y + applyBox.height).toBeLessThanOrEqual(stripBox.y + 1);
    await applyBtn.click();
    await expect(dock).toBeVisible();
    await expectRingOn(page, 'view-mode-spread');
    await page.getByTestId('view-mode-spread').click();
    await expectTutorialStepDone(page, 3);

    // The sidebar opens as an overlay drawer that keeps the canvas wide; picking a chapter closes
    // it, and the chapter's own Section Menu in the drawer renames it.
    const drawer = page.getByTestId('left-pane-drawer');
    await page.getByTestId('toggle-left-pane').click();
    await expect(drawer).toBeVisible();
    const canvasBox = (await page.getByTestId('canvas-area').boundingBox())!;
    expect(canvasBox.width).toBeGreaterThanOrEqual(370);
    const chapterRow = page.locator('[role="treeitem"]', { hasText: 'Chapter VII' });
    const chapterId = await rowNodeId(chapterRow);
    await chapterRow.click();
    await expect(drawer).toHaveCount(0);
    await page.getByTestId('toggle-left-pane').click();
    await expect(drawer).toBeVisible();
    await chooseSectionAction(page, chapterId, 'edit');
    const renameInput = page.getByTestId('rename-node-title');
    await expect(renameInput).toHaveValue('Chapter VII');
    await renameInput.fill('Chapter VII. The Garden of Death');
    await page.getByTestId('confirm-rename-node').click();
    await expect(renameInput).toHaveCount(0);
    await expect(drawer.locator('[role="treeitem"]', { hasText: 'The Garden of Death' })).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(drawer).toHaveCount(0);

    // typeset: Design tab sheet, then Book Options as a full sheet with its preview pinned short.
    await step(4);
    await expectRingOn(page, 'ribbon-tab-design');
    await openTab(page, 'design');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    const moreBtn = page.getByTestId('btn-more-typeset-options');
    await expect(moreBtn).toBeInViewport();
    await expectGuidedField(page, 'btn-more-typeset-options');
    await moreBtn.click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await expect(strip).toBeVisible();
    const previewPane = page.getByTestId('book-options-preview');
    await expect(previewPane).toBeVisible();
    const prevBox = (await previewPane.boundingBox())!;
    expect(prevBox.height).toBeLessThanOrEqual(240);

    const optAudit = await auditLayout(page);
    expect(optAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    expect(optAudit.overlayOverlaps).toEqual([]);

    // Collapse & expand preview strip.
    const togglePreview = page.getByTestId('btn-toggle-options-preview');
    await togglePreview.click();
    await expect(previewPane).toHaveAttribute('data-collapsed', 'true');
    await togglePreview.click();
    await expect(previewPane).not.toHaveAttribute('data-collapsed', 'true');

    await expectRingOn(page, 'options-section-heads');
    await page.getByTestId('options-section-heads').click();
    await expectStripInstruction(page, 'Bottom outer');
    await expectGuidedField(page, 'select-page-number-position');
    await page.getByTestId('select-page-number-position').click();
    await page.getByRole('option', { name: 'Bottom outer', exact: true }).click();
    await expectRingOn(page, 'book-options-close');
    await page.getByTestId('book-options-close').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toHaveCount(0);
    await expectRingOn(page, 'ribbon-tab-design');
    await openTab(page, 'design');
    await expectRingOn(page, 'ribbon-compile-book');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(dock).toBeVisible({ timeout: 30_000 });
    await expectTutorialStepDone(page, 4);

    // The Craft Inspector is a full sheet with the strip at its foot.
    await step(5);
    await exerciseWidows(page);
    await step(6);
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expect(strip).toBeVisible();
    await expect(page.getByTestId('inspector-tab-warnings')).toBeVisible();
    await expectRingOn(page, 'inspector-tab-trailing');
    await page.getByTestId('inspector-tab-trailing').click();
    // The short page's link opens it full screen; the sheet's back button returns to the list.
    const shortPage = page.locator('[data-testid^="trailing-page-"]').first();
    const shortPageId = (await shortPage.getAttribute('data-testid'))!;
    await expectRingOn(page, shortPageId);
    await shortPage.click();
    await expectRingOn(page, 'phone-return-back');
    await page.getByTestId('phone-return-back').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    await expectRingOn(page, 'inspector-nudge-preview');
    await page.getByTestId('inspector-nudge-preview').click();
    await applyPreviewedEndings(page);
    await expectSpacingChangesClear(page);
    await expectNoticesCoverNothing(page, 'step 6 inspector sheet');
    await inspectOtherChapter(page);
    await expectTutorialStepDone(page, 6);

    // Advancing closes the inspector sheet and brings the dock back.
    await step(7);
    await expect(page.getByTestId('craft-inspector')).toHaveCount(0);
    await expect(dock).toBeVisible();
    await expectRingOn(page, 'ribbon-tab-print');
    await openTab(page, 'print');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await expect(page.getByTestId('phone-ribbon-readout')).toBeVisible();
    const imposeOptBtn = page.getByTestId('ribbon-impose-options');
    await expect(imposeOptBtn).toBeInViewport();
    await expectGuidedField(page, 'ribbon-impose-options');
    await imposeOptBtn.click();
    await expect(page.getByTestId('impose-options-dialog')).toBeVisible();
    await expect(strip).toBeVisible();
    await expectStripInstruction(page, 'Signature centerfold');
    await expectGuidedField(page, 'select-sewing-mode');
    await page.getByTestId('select-sewing-mode').click();
    await page.getByRole('option', { name: 'Signature centerfold', exact: true }).click();
    await expectRingOn(page, 'impose-options-close');
    await page.getByTestId('impose-options-close').click();
    await expect(page.getByTestId('impose-options-dialog')).toHaveCount(0);
    await expectRingOn(page, 'ribbon-tab-print');
    await openTab(page, 'print');
    await expectRingOn(page, 'ribbon-impose-view');
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    const markedFace = page.getByTestId('imposed-side-8');
    await expect(markedFace.locator('canvas')).toBeVisible({ timeout: 30_000 });
    await expect(markedFace.getByTestId('sheet-fold-guides')).toHaveCount(0);
    await expectTutorialStepDone(page, 7);
    await expect(markedFace.getByTestId('sheet-fold-guides')).toBeVisible();

    // The export lesson starts on the back of the centre-fold sheet.
    await step(8);
    const sheetBar = page.getByTestId('imposed-toolbar');
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-index', '4', { timeout: 30_000 });
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-side', 'back');

    // Sheets swipe works at 390x844 (fit zoom never overflows the stage) and pill items never collide.
    const pillGeom = await page.evaluate(() => {
      const toolbar = document.querySelector('[data-testid="imposed-toolbar"]');
      const ind = toolbar?.querySelector('[class*="pageIndicator"]')?.getBoundingClientRect();
      const next = toolbar?.querySelector('[data-testid="btn-next-sheet"]')?.getBoundingClientRect();
      const sw = toolbar?.querySelector('[data-testid="sheet-side-switch"]')?.getBoundingClientRect();
      return {
        indRight: ind?.right ?? 0,
        nextLeft: next?.left ?? 0,
        nextRight: next?.right ?? 0,
        swLeft: sw?.left ?? 0,
        swWidth: sw?.width ?? 0,
        swHeight: sw?.height ?? 0,
      };
    });
    expect(pillGeom.indRight).toBeLessThanOrEqual(pillGeom.nextLeft + 1);
    expect(pillGeom.nextRight).toBeLessThanOrEqual(pillGeom.swLeft + 1);
    expect(pillGeom.swHeight).toBeGreaterThanOrEqual(26);
    expect(pillGeom.swWidth).toBeGreaterThanOrEqual(36);
    await swipeTouch(page, '[data-testid="imposed-sheet-stage"]', -120, 2);
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-index', '5');
    await expect(sheetBar).toHaveAttribute('data-quire-sheet-side', 'front');

    // Signatures Map rows keep title and actions apart.
    await openTab(page, 'print');
    await page.getByTestId('ribbon-signatures-map').click();
    await expect(page.getByTestId('signatures-dialog')).toBeVisible();
    await showSignaturesView(page, 'map');
    const sigOverlap = await page.evaluate(() => {
      const row = document.querySelector('[data-testid="sig-dialog-row-1"]');
      const main = row?.querySelector('[class*="rowMain"]')?.getBoundingClientRect();
      const acts = row?.querySelector('[class*="rowActions"]')?.getBoundingClientRect();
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
    await expect(page.getByTestId('signatures-dialog')).toHaveCount(0);

    // Verify StatusBar warning pill stays single-line.
    const warnPill = page.getByTestId('status-warnings');
    if (await warnPill.isVisible()) {
      const wBox = (await warnPill.boundingBox())!;
      expect(wBox.height).toBeLessThanOrEqual(28);
    }

    // export uses the magnifying glass to find Print Sheets PDF without a keyboard shortcut.
    await expectNoticesCoverNothing(page, 'step 8 sheets');
    await expectRingOn(page, 'btn-command-palette');
    await page.getByTestId('btn-command-palette').click();
    await expect(page.getByTestId('command-palette')).toBeVisible();
    await expectRingOn(page, 'command-palette-input');
    await expectStripInstruction(page, 'PDF');
    await page.getByTestId('command-palette-input').fill('PDF');
    await expectGuidedField(page, 'palette-item-download-sheets');
    await page.getByTestId('palette-item-download-sheets').click();
    await expect(page.getByTestId('command-palette')).toHaveCount(0);
    await expect(page.getByTestId('export-preflight-dialog')).toBeVisible();
    await expectRingOn(page, 'preflight-download-anyway');
    const download = page.waitForEvent('download');
    await page.getByTestId('preflight-download-anyway').click();
    await download;
    await expect(page.getByTestId('export-preflight-dialog')).toHaveCount(0);
    await expect(dock.getByTestId('tutorial-result')).toContainText('PDF');
    await expectNoticesCoverNothing(page, 'step 8 downloaded');
    await expect(page.getByTestId('tutorial-finish-burst')).toHaveCount(0);
    await expectTutorialStepDone(page, 8);
    await step(9);
    await expect(page.locator('[role="dialog"]:visible, [role="alertdialog"]:visible')).toHaveCount(0);
    await expect(dock.getByTestId('tutorial-finish-shelf')).toBeVisible();
    await expect(dock.getByTestId('tutorial-finish-explore')).toBeVisible();
    // The same exits remain reachable when a ribbon sheet folds the finish card into the strip.
    await openTab(page, 'print');
    await expect(strip.getByTestId('tutorial-finish-shelf')).toBeVisible();
    await expect(strip.getByTestId('tutorial-finish-explore')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeHidden();
    await expect(page.getByTestId('tutorial-finish')).toBeVisible();
    await expectNoticesCoverNothing(page, 'finish card');
    await page.setViewportSize({ width: 320, height: 568 });
    await expect(dock.getByTestId('tutorial-title')).toBeInViewport({ ratio: 1 });
    await expect(dock.getByTestId('tutorial-finish').locator('p')).toBeInViewport({ ratio: 1 });
    await expect(dock.getByTestId('tutorial-finish-shelf')).toBeInViewport({ ratio: 1 });

    // Closing the tutorial clears the space it reserved at the foot of sheets.
    await closeTutorialGuide(page);
    const dockBottom = await page.evaluate(() =>
      document.documentElement.style.getPropertyValue('--q-guide-dock-bottom'),
    );
    expect(dockBottom).toBe('');
  });

  test('palette jumps reveal ribbon controls in the phone sheet and dialog controls in their own dialog', async ({
    page,
  }) => {
    await openStudio(page, { width: 390, height: 844 });
    await startTutorialFromWelcome(page);
    await closeTutorialGuide(page);
    const sheet = page.getByTestId('phone-ribbon-sheet');
    for (const [query, target] of [
      ['font size', 'input-font-size'],
      ['line spacing', 'input-leading'],
      ['indent', 'input-indent'],
      ['justify', 'switch-justify'],
      ['hyphenate', 'switch-hyphenate'],
    ] as const) {
      await page.getByTestId('btn-command-palette').click();
      const search = page.getByTestId('command-palette-input');
      await search.fill(query);
      await search.press('Enter');
      const control = sheet.getByTestId(target);
      await expect(control).toBeInViewport();
      await expect(control).toBeFocused();
      await expect(page.getByTestId('spotlight-beacon')).toBeVisible();
      await expect(page.getByTestId('spotlight-beacon')).toHaveText('');
      await expect
        .poll(() =>
          control.evaluate((el) => {
            const cue = el.closest('[data-q-sheet]')?.querySelector('[data-testid="dialog-scroll-cue"]');
            return !cue || el.getBoundingClientRect().bottom <= cue.getBoundingClientRect().top;
          }),
        )
        .toBe(true);
      await page.keyboard.press('Escape');
      await expect(sheet).toBeHidden();
    }
    // A chapter command opens its dialog on the selected chapter directly, with no tab sheet.
    await page.getByTestId('btn-command-palette').click();
    await page.getByTestId('command-palette-input').fill('rename');
    await page.getByTestId('command-palette-input').press('Enter');
    const rename = page.getByTestId('rename-node-dialog');
    await expect(rename).toBeVisible();
    await expect(page.getByTestId('rename-node-title')).not.toHaveValue('');
    await expect(sheet).toBeHidden();
    await page.keyboard.press('Escape');
    await expect(rename).toBeHidden();
    // A setting shared with the ribbon opens in context, even when a synonym in another
    // command also matches (e.g. "folio" in Page numbers).
    const options = page.getByTestId('impose-options-dialog');
    for (const [query, target, view] of [
      ['trim marks', 'switch-trim-marks-dialog', 'sheet'],
      ['fold marks', 'switch-fold-marks-dialog', 'sheet'],
      ['collation marks', 'switch-collation-marks-dialog', 'sheet'],
      ['spine ticks', 'switch-spine-bounds', 'sheet'],
      ['mark tone', 'select-mark-tone', 'sheet'],
      ['line style', 'select-mark-line-style', 'sheet'],
      ['Back ΔX', 'input-offset-x', 'duplex'],
      ['back offset y', 'input-offset-y', 'duplex'],
      ['caliper', 'input-caliper', 'creep-tab'],
    ] as const) {
      await page.getByTestId('btn-command-palette').click();
      const search = page.getByTestId('command-palette-input');
      await expect(page.getByTestId('palette-item-source-rotation')).toHaveCount(0);
      await search.fill(query);
      await search.press('Enter');
      const control = options.getByTestId(target);
      await expect(control).toBeInViewport();
      await expect(control).toBeFocused();
      await expect(options.getByTestId(`impose-preview-${view}`)).toHaveAttribute('aria-checked', 'true');
      await expect(sheet).toBeHidden();
      const beacon = page.getByTestId('spotlight-beacon');
      await expect(beacon).toBeVisible();
      await expect(beacon).toHaveText('');
      await page.keyboard.press('Tab');
      await expect(beacon).toBeHidden();
      await page.keyboard.press('Escape');
      await expect(options).toBeHidden();
    }
    // The paper, fold and fit are Page & Paper's, with the page size and margins.
    for (const [query, target, view] of [
      ['folio', 'select-impose-format-dialog', 'sheet'],
      ['rotate', 'sheet-orientation-control-dialog', 'sheet'],
      ['sheet size', 'select-sheet-preset-dialog', 'sheet'],
      ['sheet margin', 'input-sheet-margin', 'sheet'],
      ['trim size', 'select-trim-preset-dialog', 'sheet'],
      ['page size', 'select-trim-preset-dialog', 'sheet'],
      ['inner margin', 'input-margin-inner-dialog', 'pages'],
      ['bottom margin', 'input-margin-bottom-dialog', 'pages'],
    ] as const) {
      await page.getByTestId('btn-command-palette').click();
      const search = page.getByTestId('command-palette-input');
      await search.fill(query);
      await search.press('Enter');
      const control = page.getByTestId(target);
      const focusTarget = query === 'rotate' ? control.getByRole('radio', { checked: true }) : control;
      await expect(focusTarget).toBeFocused();
      await expect(control).toBeInViewport();
      await expect(page.getByTestId(`page-paper-preview-${view}`)).toHaveAttribute('aria-checked', 'true');
      await expect(sheet).toBeHidden();
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
    }
    for (const [query, target, view] of [
      ['scene break', 'input-scene-break-glyph', 'body'],
      ['drop cap', 'select-drop-cap', 'chapter'],
    ] as const) {
      await page.getByTestId('btn-command-palette').click();
      const search = page.getByTestId('command-palette-input');
      await search.fill(query);
      await search.press('Enter');
      await expect(page.getByTestId(target)).toBeFocused();
      await expect(page.getByTestId(`book-preview-${view}`)).toHaveAttribute('aria-checked', 'true');
      await page.keyboard.press('Escape');
      await expect(page.getByTestId('typeset-craft-dialog')).toBeHidden();
    }
    await page.getByTestId('btn-command-palette').click();
    await page.getByTestId('palette-item-toc').click();
    await expect(page.getByTestId('switch-toc-enabled')).toBeInViewport();
    await expect(sheet).toBeHidden();
  });

  test('360x740 German fits all four ribbon tabs, Settings wraps cleanly, 1p/2p toggle & Sheets swipe work', async ({
    page,
  }) => {
    await page.addInitScript(() => {
      localStorage.setItem('quire.locale', 'de');
    });
    await openStudio(page, { width: 360, height: 740 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await closeTutorialGuide(page);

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

    // Every German tab (including the longest, "Gestaltung") fits with active label + 3 icons at 360px.
    for (const tabId of ['file', 'manuscript', 'design', 'print'] as const) {
      await page.getByTestId(`ribbon-tab-${tabId}`).click();
      const tabState = await page.evaluate((activeId) => {
        const list = document.querySelector('[data-testid="top-bar"] [data-q-slot="tabs-list"]')!;
        const active = document.querySelector(`[data-testid="ribbon-tab-${activeId}"]`)!;
        const activeLabel = active.querySelector('[data-q-slot="tabs-tab-label"]')!;
        const activeIcon = active.querySelector('[data-q-slot="tabs-tab-icon"]')!;
        const other = document.querySelector(
          `[data-testid="ribbon-tab-${activeId === 'file' ? 'print' : 'file'}"]`,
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
    await openTab(page, 'design');

    // Settings dialog action rows stay inside dialog bounds.
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
    const settingsAudit = await auditLayout(page);
    expect(settingsAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    await page.keyboard.press('Escape');

    // Toggle 1p <-> 2p spread layout lives inside the phone Pill More sheet (`btn-pill-more`).
    const book = page.getByTestId('spread-book');
    await expect(book).toHaveAttribute('data-layout-mode', 'single');
    await expect(page.getByTestId('btn-pill-more')).toBeInViewport();
    await page.getByTestId('btn-pill-more').click();
    await expect(page.getByTestId('pill-more-sheet')).toBeVisible();
    await page.getByTestId('toggle-spread-layout').click();
    await expect(book).toHaveAttribute('data-layout-mode', 'spread');
    await page.getByTestId('btn-pill-more').click();
    await page.getByTestId('toggle-spread-layout').click();
    await expect(book).toHaveAttribute('data-layout-mode', 'single');

    // Sheets swipe turns from Front to Back.
    await openTab(page, 'print');
    await page.getByTestId('ribbon-impose-view').click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'front');
    await swipeTouch(page, '[data-testid="imposed-sheet-stage"]', -100, 2);
    await expect(page.getByTestId('imposed-toolbar')).toHaveAttribute('data-quire-sheet-side', 'back');
  });

  test('844x390 landscape keeps Smart Typography, Find & Replace, Craft Inspector, and the tutorial guide above StatusBar', async ({
    page,
  }) => {
    await openStudio(page, { width: 844, height: 390 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    // The guide stands in its rail on the right edge, above the status bar.
    const studio = page.locator('[data-quire-studio]');
    const guide = page.getByTestId('tutorial-dock');
    await expect(guide).toBeVisible();
    const guideBox = (await guide.boundingBox())!;
    const landscapeStatus = (await page.getByTestId('status-bar').boundingBox())!;
    expect(guideBox.y + guideBox.height).toBeLessThanOrEqual(landscapeStatus.y + 1);
    expect(guideBox.x + guideBox.width).toBeLessThanOrEqual(845);
    await expect(page.getByTestId('toast-ok')).toHaveCount(0);

    // Escape closes a docked tool panel without ending the tutorial.
    await page.getByTestId('tutorial-next').click();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    // Toggling the docked left pane while scrolled in Text view during the edit step preserves scroll without looping.
    await page.getByTestId('text-edit-view').evaluate((el) => {
      el.scrollTop = 180;
    });
    const scrollBeforeToggle = await page.getByTestId('text-edit-view').evaluate((el) => el.scrollTop);
    await page.getByTestId('toggle-left-pane').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await page.getByTestId('toggle-left-pane').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    const scrollAfterToggle = await page.getByTestId('text-edit-view').evaluate((el) => el.scrollTop);
    expect(Math.abs(scrollAfterToggle - scrollBeforeToggle)).toBeLessThanOrEqual(4);

    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('smart-typography-dialog')).toHaveCount(0);
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '2');
    await expect(guide).toBeVisible();
    await closeTutorialGuide(page);

    // Smart Typography docks side-by-side and stays above status-bar.
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('smart-typography-dialog')).toBeVisible();
    const smartBox = (await page.getByTestId('smart-typography-dialog').boundingBox())!;
    const statusBox = (await page.getByTestId('status-bar').boundingBox())!;
    expect(smartBox.width).toBeLessThanOrEqual(430);
    expect(smartBox.y + smartBox.height).toBeLessThanOrEqual(statusBox.y + 1);
    expect(statusBox.y + statusBox.height).toBeLessThanOrEqual(391);
    await page.keyboard.press('Escape');

    // Sibling: Find & Replace opens Quick Find first, then Review docks side-by-side above status-bar.
    await page.getByTestId('ribbon-find-replace').click();
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.getByTestId('btn-quick-find-review').click();
    await expect(page.getByTestId('find-replace-dialog')).toBeVisible();
    const findBox = (await page.getByTestId('find-replace-dialog').boundingBox())!;
    expect(findBox.width).toBeLessThanOrEqual(430);
    expect(findBox.y + findBox.height).toBeLessThanOrEqual(statusBox.y + 1);
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('quick-find-bar')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('quick-find-bar')).toHaveCount(0);

    // Craft Inspector clamps cleanly above status-bar.
    await page.getByTestId('status-inspector-toggle').click();
    await expect(page.getByTestId('craft-inspector')).toBeVisible();
    const inspBox = (await page.getByTestId('craft-inspector').boundingBox())!;
    const statusBox2 = (await page.getByTestId('status-bar').boundingBox())!;
    expect(inspBox.y + inspBox.height).toBeLessThanOrEqual(statusBox2.y + 1);
    expect(statusBox2.y + statusBox2.height).toBeLessThanOrEqual(391);
    await page.getByTestId('craft-inspector-close').click();

    // Book Options preview strip starts collapsed in landscape, and expands to a bounded legible figure.
    await openTab(page, 'design');
    await page.getByTestId('btn-more-typeset-options').click();
    const landscapePreview = page.getByTestId('book-options-preview');
    await expect(landscapePreview).toHaveAttribute('data-collapsed', 'true');
    await page.getByTestId('btn-toggle-options-preview').click();
    await expect(landscapePreview).not.toHaveAttribute('data-collapsed', 'true');
    const landscapeStage = page.getByTestId('book-options-preview-stage');
    await expect(landscapeStage).toBeVisible();
    const stageBox = (await landscapeStage.boundingBox())!;
    expect(stageBox.height, 'landscape expanded preview stage height').toBeGreaterThanOrEqual(100);
    expect(stageBox.height, 'landscape expanded preview stage height').toBeLessThanOrEqual(180);
    const diagramBox = (await landscapeStage.getByRole('img').boundingBox())!;
    expect(diagramBox.height, 'landscape expanded diagram fits stage height').toBeLessThanOrEqual(
      stageBox.height + 2,
    );
    const landscapeRailBox = (await page
      .locator('[data-testid="typeset-craft-dialog"] [data-q-slot="options-section-rail"]')
      .boundingBox())!;
    expect(landscapeRailBox.height, 'landscape expanded section rail keeps full height').toBeGreaterThanOrEqual(
      28,
    );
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

  test.describe('Narrow touch screen', () => {
    test.use({ hasTouch: true, locale: 'pt-BR' });

    test('holding a tip blocks only that touch, even after the tip disappears', async ({ page }) => {
      await openStudio(page, { width: 1366, height: 768 });
      await startTutorialFromWelcome(page);
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
      await closeTutorialGuide(page);
      // Leave the mouse outside the resized viewport. Opening the tip can cause a
      // mouse crossing under the still pointer while the finger is down.
      await page.mouse.move(1000, 420);
      await page.setViewportSize({ width: 360, height: 740 });
      await page.clock.install();
      const cdp = await page.context().newCDPSession(page);
      const zoom = page.getByTestId('btn-zoom-in');
      const readout = page.getByTestId('zoom-readout');
      const tip = page.getByTestId('hover-tooltip');
      await expect(zoom).toBeInViewport();
      for (const afterDismissal of [false, true]) {
        const before = (await readout.innerText()).trim();
        const box = (await zoom.boundingBox())!;
        await cdp.send('Input.dispatchTouchEvent', {
          type: 'touchStart',
          touchPoints: [{ x: box.x + box.width / 2, y: box.y + box.height / 2 }],
        });
        await expect(tip).toBeVisible();
        await page.clock.runFor(64);
        await expect(tip).toBeVisible();
        if (afterDismissal) {
          await page.clock.fastForward(3_000);
          await expect(tip).toBeHidden();
        }
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
        await expect(readout).toHaveText(before);
        if (afterDismissal) await zoom.press('Enter');
        else await zoom.tap();
        await expect(readout).not.toHaveText(before);
      }
    });

    test('320px peek keeps both arrows and a long return label inside the phone bar', async ({ page }) => {
      await openStudio(page, { width: 320, height: 680 });
      await startTutorialFromWelcome(page);
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
      await page.getByTestId('tutorial-step-button').tap();
      await page.getByTestId('tutorial-step-list').getByRole('option').nth(4).tap();
      await exerciseWidows(page);
      await page.getByTestId('inspector-tab-trailing').tap();
      await page.locator('[data-testid^="trailing-page-"]').first().tap();
      await expectRingOn(page, 'phone-return-back');

      const bar = page.getByTestId('phone-return-bar');
      expect(await bar.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(1);
      expect((await auditLayout(page)).clippedControls.filter((c) => c.testId?.startsWith('phone-return-'))).toEqual([]);
      const position = page.getByTestId('phone-return-pos');
      const first = await position.innerText();
      await page.getByTestId('phone-return-next').tap();
      await expect(position).not.toHaveText(first);
      await page.getByTestId('phone-return-prev').tap();
      await expect(position).toHaveText(first);
      await page.getByTestId('phone-return-back').tap();
      await expect(page.getByTestId('craft-inspector')).toBeVisible();
    });
  });

  test('coarse touch context enforces 16px input font floor, larger touch targets, clean 360px header/palette, and touch tutorial copy', async ({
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
      await startTutorialFromWelcome(page);
      await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

      // A skipped download does not promise a PDF. Both exits stay reachable on touch.
      const studio = page.locator('[data-quire-studio]');
      for (let step = 2; step <= TUTORIAL_STEP_COUNT + 1; step++) {
        await page.getByTestId('tutorial-next').click();
        await expect(studio).toHaveAttribute('data-quire-tutorial-step', String(step));
      }
      const finish = page.getByTestId('tutorial-finish');
      await expect(finish).toBeVisible();
      await expect(finish.locator('kbd')).toHaveCount(0);
      await expect(finish).not.toContainText('Ctrl+K');
      await expect(finish).not.toContainText('PDF');
      await expect(page.getByTestId('tutorial-finish-shelf')).toBeInViewport();
      await expect(page.getByTestId('tutorial-finish-explore')).toBeInViewport();
      await closeTutorialGuide(page);
      // The export step left the Sheets view open; the checks below read the Spread pill.
      await page.getByTestId('view-mode-spread').click();
      // Finishing a compile replaces the preview's button with the typeset book's button.
      const nextSpread = page.getByTestId('btn-next-spread');
      await expect.poll(async () => (await nextSpread.boundingBox())?.height).toBeGreaterThanOrEqual(36);

      // Row 1 controls (Undo, Redo, Search, Settings, and Native Quit) stay inside 360px on coarse pointers.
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

      // Command palette enforces >= 16px font floor and zero overlapping rows on coarse.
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
    await openOptionsSection(page, 'marks', 'impose-options-dialog');
    const top = (await pane.boundingBox())!.y;
    await page.getByTestId('select-mark-tone').scrollIntoViewIfNeeded();
    await expect(page.getByTestId('select-mark-tone')).toBeInViewport();
    expect((await pane.boundingBox())!.y, 'strip top while the form scrolls').toBe(top);

    // Collapse hides the figure and its tools and keeps the view switch.
    const stage = pane.locator('[data-tab]');
    await expect(stage).toBeVisible();
    await page.getByTestId('btn-toggle-options-preview').click();
    await expect(pane).toHaveAttribute('data-collapsed', 'true');
    await expect(stage).toBeHidden();
    await expect(page.getByTestId('impose-preview-mode')).toBeVisible();
    await expect(page.getByTestId('toggle-print-guides-dialog')).toHaveCount(0);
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
      await page.getByTestId('impose-preview-sheet').click();
      await expect(page.getByTestId('impose-preview-side')).toBeVisible();
      const expectTargets = async (ids: readonly string[]) => {
        for (const id of ids) {
          const box = (await page.getByTestId(id).boundingBox())!;
          expect(box.width, `${id}: width`).toBeGreaterThanOrEqual(36);
          expect(box.height, `${id}: height`).toBeGreaterThanOrEqual(36);
        }
      };
      await expectTargets([
        'toggle-print-guides-dialog',
        'btn-rotate-preview',
        'impose-preview-side',
        'impose-preview-folding',
        'impose-preview-sheet',
        'impose-preview-duplex',
        'impose-preview-creep-tab',
      ]);
      // The orientation pair is Page & Paper's. Its launcher ends the phone sheet's Sheet heading.
      await page.getByTestId('impose-options-close').click();
      const launcher = await ribbonControl(page, 'print', 'ribbon-impose-page-paper');
      // The sheet slides in; a box measured mid-entrance is still scaled down.
      await settleAnimations(page);
      await expectTargets(['ribbon-impose-page-paper']);
      await launcher.click();
      await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
      await expectTargets(['sheet-orientation-portrait-dialog', 'sheet-orientation-landscape-dialog']);
      await page.getByTestId('page-paper-close').click();
      await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
      // The Printer launcher ends the Printer heading and opens Impose Options on its section.
      const printer = await ribbonControl(page, 'print', 'ribbon-printer-options');
      await settleAnimations(page);
      await expectTargets(['ribbon-printer-options']);
      await printer.click();
      const options = page.getByTestId('impose-options-dialog');
      await expect(options).toBeVisible();
      await expect(options.getByTestId('options-section-duplex')).toHaveAttribute('aria-selected', 'true');
      await page.getByTestId('impose-options-close').click();
      await expect(options).toBeHidden();
      // Fonts & Ornaments sits beside the font list on the Design sheet.
      await ribbonControl(page, 'design', 'ribbon-design-fonts');
      await settleAnimations(page);
      await expectTargets(['ribbon-design-fonts']);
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

  test('390x844 Print sheet leads with Print Sheets PDF, and a portrait Quarto sheet shows one side at a time', async ({
    page,
  }) => {
    await openStudio(page, { width: 390, height: 844 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await closeTutorialGuide(page);
    const sheet = page.getByTestId('phone-ribbon-sheet');
    const footer = sheet.locator('[data-q-sheet-footer-actions]');
    const download = footer.getByTestId('ribbon-impose-download');
    const imposeSheets = footer.getByTestId('ribbon-impose-view');

    // The footer keeps the ribbon's accent: Print Sheets PDF is the primary command, before any
    // sheets exist.
    await openTab(page, 'print');
    await expect(sheet).toBeVisible();
    await expect(download).toHaveAttribute('data-q-variant', 'primary');
    await expect(imposeSheets).toHaveAttribute('data-q-variant', 'secondary');
    await expect(download).toBeEnabled();
    await expect(imposeSheets).toBeEnabled();

    await page.getByTestId('select-impose-format').click();
    await page.getByRole('option', { name: /Quarto/ }).click();
    await page.getByTestId('sheet-orientation-portrait').click();
    await imposeSheets.click();
    await expect(page.getByTestId('imposed-sheet-stage')).toBeVisible({ timeout: 40_000 });

    // A phone stage is too narrow to show both sides at full scale: one side and the Back toggle.
    const toolbar = page.getByTestId('imposed-toolbar');
    const backToggle = page.getByTestId('sheet-side-switch');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-sides', 'one');
    await expect(page.locator('[data-testid^="imposed-side-"]')).toHaveCount(1);
    await expect(backToggle).toBeVisible();
    await expect(backToggle).toHaveAttribute('aria-pressed', 'false');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-side', 'front');
    await backToggle.click();
    await expect(backToggle).toHaveAttribute('aria-pressed', 'true');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-side', 'back');
    await backToggle.click();
    await expect(backToggle).toHaveAttribute('aria-pressed', 'false');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-side', 'front');
    await page.getByTestId('btn-next-sheet').click();
    await expect(toolbar).toHaveAttribute('data-quire-sheet-side', 'back');
    await expect(toolbar).toHaveAttribute('data-quire-sheet-index', '1');

    await openTab(page, 'print');
    await expect(sheet).toBeVisible();
    await expect(imposeSheets).toHaveAttribute('data-q-tip', 'Up to date');
    await expect(imposeSheets).toBeDisabled();
    await expect(download).toBeEnabled();
    await expect(download).toHaveAttribute('data-q-variant', 'primary');
  });

  test('390x844 Settings toast stays clear of footer buttons and body controls', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    // A user import and Copy Report exercise the phone's single visible notice slot.
    const sample = buildSampleEpub({ title: 'Settings notices', chapters: 2, paragraphsPerChapter: 2 });
    await importEpubFromWelcome(page, 'settings.epub', sample, 'Settings notices');
    await expect(page.getByTestId('toast-ok')).toBeVisible();

    await page.getByTestId('btn-settings').click();
    const settingsDialog = page.getByTestId('settings-dialog');
    await expect(settingsDialog).toBeVisible();
    await openOptionsSection(page, 'help', 'settings-dialog');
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

  test('412x667 phone runs the tutorial Smart Typography step (Rules drill-in, Peek/Return bar, reachable Apply) and Split Books cleanly', async ({
    page,
  }) => {
    test.setTimeout(90_000);
    await openStudio(page, { width: 412, height: 667 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    const strip = page.getByTestId('tutorial-strip');
    for (const next of ['2', '3']) {
      await page.getByTestId('tutorial-next').click();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', next);
    }

    await page.getByTestId('view-mode-edit').click();
    await openTab(page, 'manuscript');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await page.getByTestId('ribbon-smart-typography').click();

    const smartSheet = page.getByTestId('smart-typography-dialog');
    await expect(smartSheet).toBeVisible();

    // Footer Apply stays above the tutorial strip at the sheet's foot, inside the 667px viewport.
    const applyBtn = page.getByTestId('btn-smart-apply');
    await expect(applyBtn).toBeVisible();
    const applyBox = (await applyBtn.boundingBox())!;
    await expect(strip).toBeVisible();
    const stripBox = (await strip.boundingBox())!;
    expect(applyBox.y + applyBox.height).toBeLessThanOrEqual(stripBox.y + 1);
    expect(applyBox.y + applyBox.height).toBeLessThanOrEqual(668);

    // The sheet may still be finishing its slide-in, so the audit is read until it settles.
    await expect.poll(async () => (await auditLayout(page)).overlayOverlaps).toEqual([]);
    await dismissVisibleNotices(page);
    const smartAudit = await auditLayout(page);
    expect(smartAudit.overlayOverlaps).toEqual([]);
    expect(smartAudit.occludedControls).toEqual([]);

    // Drill into Rules sub-view and return via header Back without closing the sheet.
    await page.getByTestId('btn-edit-open-rules').click();
    await expect(page.getByTestId('edit-rules-pane')).toBeVisible();
    await smartSheet.getByRole('button', { name: 'Back' }).click();
    await expect(smartSheet).toBeVisible();
    await expect(page.getByTestId('edit-rules-pane')).toHaveCount(0);

    // Peek at a match on the manuscript canvas, then return via real browser Back and button.
    const firstMatchJump = smartSheet.locator('[data-testid^="diff-card-"] button[data-q-tip]').first();
    await expect(firstMatchJump).toBeVisible();
    await firstMatchJump.click();
    await expect(page.getByTestId('phone-return-bar')).toBeVisible();
    // Peeking hides the guide and keeps its ring on the way back to the sheet.
    await expectRingOn(page, 'phone-return-back');
    await expect(page.locator(TUTORIAL_GUIDE_SURFACES)).toHaveCount(1);
    await page.goBack();
    await expect(smartSheet).toBeVisible();
    await expect(page.getByTestId('phone-return-bar')).toHaveCount(0);

    await firstMatchJump.click();
    await expect(page.getByTestId('phone-return-bar')).toBeVisible();
    await page.getByTestId('phone-return-back').click();
    await expect(smartSheet).toBeVisible();

    await applyBtn.click();
    await closeTutorialGuide(page);

    // Open Split Books via Manuscript tab sheet and confirm zero horizontal overflow or occlusion at 412x667.
    await openTab(page, 'manuscript');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await page.getByTestId('ribbon-split-books').click();
    await expect(page.getByTestId('split-books-dialog')).toBeVisible();

    // The Smart Typography notice is still up. At 412px Split Books' footer row has room beside
    // Cancel and Apply, so the notice sits there, compact, and covers nothing in the body.
    const splitDialog = page.getByTestId('split-books-dialog');
    const toastStack = page.getByTestId('toast-stack');
    const notice = page.locator('[data-testid="toast-stack"] > [data-q-persistent-overlay]:visible');
    await expect(notice).toHaveCount(1);
    await notice.hover();
    await expect(toastStack).toHaveAttribute('data-q-toast-lane', '');
    const splitFooter = (await splitDialog.locator('[data-q-dialog-footer]').last().boundingBox())!;
    const inRow = (await notice.boundingBox())!;
    expect(inRow.y).toBeGreaterThanOrEqual(splitFooter.y);
    expect(inRow.y + inRow.height).toBeLessThanOrEqual(splitFooter.y + splitFooter.height);
    const coveredByNotice = async () =>
      (await auditLayout(page)).occludedControls
        .filter((c) => (c.coveredBy as unknown as { testId?: string } | null)?.testId?.startsWith('toast-'))
        .map((c) => c.testId);
    expect(await coveredByNotice()).toEqual([]);

    // At 390px the row is too full, so the notice falls back to the lower edge of the body, where it
    // can cover a chapter's Split here button. Hovering holds it while a button is scrolled under it;
    // one tap on its close control clears it, and that button works.
    await page.setViewportSize({ width: 390, height: 667 });
    await expect(toastStack).not.toHaveAttribute('data-q-toast-lane');
    await expect(toastStack).toHaveAttribute('data-q-toast-docked', '');
    await notice.hover();
    const underNotice = await splitDialog.evaluate((dialog, n) => {
      const noticeMiddle = n.y + n.height / 2;
      for (const button of dialog.querySelectorAll<HTMLElement>('[data-testid^="split-here-"]')) {
        // The audit tests a control's centre, so that is what has to be under the notice.
        const r = button.getBoundingClientRect();
        const centreX = r.left + r.width / 2;
        const centreY = r.top + r.height / 2;
        if (r.width === 0 || centreX < n.x || centreX > n.x + n.width) continue;
        if (centreY > n.y + 4 && centreY < n.y + n.height - 4) return button.dataset.testid ?? null;
        let list = button.parentElement;
        while (list && !(list.scrollHeight > list.clientHeight && /auto|scroll/.test(getComputedStyle(list).overflowY))) {
          list = list.parentElement;
        }
        if (!list) continue;
        const scrollTop = list.scrollTop + centreY - noticeMiddle;
        if (scrollTop < 0 || scrollTop > list.scrollHeight - list.clientHeight) continue;
        list.scrollTop = scrollTop;
        return button.dataset.testid ?? null;
      }
      return null;
    }, (await notice.boundingBox())!);
    expect(underNotice, 'a Split here button can sit under the notice').not.toBeNull();
    await expect.poll(coveredByNotice).toContain(underNotice);
    await notice.getByRole('button', { name: 'Dismiss notification' }).click();
    await expect(notice).toHaveCount(0);
    const books = splitDialog.locator('[data-testid^="split-book-"]:not([data-testid^="split-book-warn-"])');
    const booksBefore = await books.count();
    await page.getByTestId(underNotice!).click();
    await expect(books).toHaveCount(booksBefore + 1);
    await page.setViewportSize({ width: 412, height: 667 });

    const splitAudit = await auditLayout(page);
    expect(splitAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    expect(splitAudit.occludedControls).toEqual([]);
    // The split is a draft: closing asks first, and Discard leaves the book as it was.
    await page.keyboard.press('Escape');
    await page.getByTestId('dialog-dirty-discard').click();
    await expect(splitDialog).toHaveCount(0);
  });

  test('412x763 phone exercises Pill More Customize Page, Book Pages picker, Craft Inspector Peek/Return, and Illustrations picker', async ({
    page,
  }) => {
    test.setTimeout(90_000);
    await openStudio(page, { width: 412, height: 763 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });
    await closeTutorialGuide(page);

    // Compile book via Design tab sheet so Craft Inspector has compiled sections,
    // and wait for CompiledSpread (`spread-toolbar`) to mount before opening Pill More.
    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('spread-toolbar')).toBeVisible({ timeout: 30_000 });

    // Pill More sheet opens Customize Page (`canvas-customize-page`) -> Book Pages dialog with phone picker & Add page sheet.
    await page.getByTestId('btn-pill-more').click();
    await expect(page.getByTestId('pill-more-sheet')).toBeVisible();
    const customizeRow = page.getByTestId('canvas-customize-page');
    await expect(customizeRow).toBeVisible();
    await customizeRow.click();
    const pageDesignDialog = page.getByTestId('page-design-dialog');
    await expect(pageDesignDialog).toBeVisible();
    const bpAudit = await auditLayout(page);
    expect(bpAudit.horizontalOverflows.filter((o) => o.testId === 'document')).toEqual([]);
    expect(bpAudit.occludedControls).toEqual([]);

    // Book Pages picker sheet opens and closes via Escape without closing Book Pages.
    await page.getByTestId('book-pages-phone-picker-trigger').click();
    await expect(page.getByTestId('book-pages-picker-sheet')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('book-pages-picker-sheet')).toHaveCount(0);
    await expect(pageDesignDialog).toBeVisible();

    // Add page auto modal sheet stays inside SDK modal layer: tapping a kind keeps both open and Escape closes Add page first.
    await page.getByTestId('book-pages-add-btn').click();
    const addPageSheet = page.getByTestId('book-pages-add-popover');
    await expect(addPageSheet).toBeVisible();
    const epigraphKind = page.getByTestId('book-pages-add-kind-epigraph');
    await expect(epigraphKind).toBeVisible();
    await epigraphKind.click();
    await expect(epigraphKind).toHaveAttribute('aria-selected', 'true');
    await expect(addPageSheet).toBeVisible();
    await expect(pageDesignDialog).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(addPageSheet).toHaveCount(0);
    await expect(pageDesignDialog).toBeVisible();

    // Real browser Back closes Book Pages (after Pill More -> Dialog same-tick swap) without leaving Studio.
    await page.goBack();
    await expect(pageDesignDialog).toHaveCount(0);
    await expect(page.locator('[data-quire-studio]')).toBeVisible();

    // Craft Inspector full sheet + Peek/Return via browser Back and Escape.
    await dismissVisibleNotices(page);
    await page.getByTestId('status-inspector-toggle').click();
    const inspector = page.getByTestId('craft-inspector');
    await expect(inspector).toBeVisible();
    const inspAudit = await auditLayout(page);
    expect(inspAudit.occludedControls).toEqual([]);
    const firstPeekBtn = inspector
      .locator('button[class*="rowLink"], [data-testid^="widow-edit-"]')
      .first();
    await expect(firstPeekBtn).toBeVisible();
    await firstPeekBtn.click();
    await expect(page.getByTestId('phone-return-bar')).toBeVisible();
    await page.goBack();
    await expect(inspector).toBeVisible();
    await expect(page.getByTestId('phone-return-bar')).toHaveCount(0);

    await firstPeekBtn.click();
    await expect(page.getByTestId('phone-return-bar')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(inspector).toBeVisible();
    await expect(page.getByTestId('phone-return-bar')).toHaveCount(0);

    await page.getByTestId('craft-inspector-close').click();
    await expect(inspector).toHaveCount(0);

    // Illustrations phone picker trigger + picker sheet round trip + Ribbon -> Dialog Back swap.
    await openTab(page, 'manuscript');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await page.getByTestId('ribbon-open-images').click();
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    const pickerTrigger = page.getByTestId('images-phone-picker-trigger');
    await expect(pickerTrigger).toBeVisible();
    await pickerTrigger.click();
    await expect(page.getByTestId('images-picker-sheet')).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('images-picker-sheet')).toHaveCount(0);
    await expect(page.getByTestId('images-dialog')).toBeVisible();
    await page.goBack();
    await expect(page.getByTestId('images-dialog')).toHaveCount(0);
    await expect(page.locator('[data-quire-studio]')).toBeVisible();

    // Simulated data-kb-open="true" collapse CSS behavior in Book Options.
    await openTab(page, 'design');
    await expect(page.getByTestId('phone-ribbon-sheet')).toBeVisible();
    await page.getByTestId('btn-more-typeset-options').click();
    const bookOptions = page.getByTestId('typeset-craft-dialog');
    await expect(bookOptions).toBeVisible();
    const optionsFooter = bookOptions.locator('[data-q-dialog-footer]');
    await expect(optionsFooter).toBeVisible();
    await page.evaluate(() => document.documentElement.setAttribute('data-kb-open', 'true'));
    await expect(optionsFooter).toBeHidden();
    const previewPos = await page
      .getByTestId('book-options-preview')
      .evaluate((el) => getComputedStyle(el).position);
    expect(previewPos).toBe('static');
    await page.evaluate(() => document.documentElement.removeAttribute('data-kb-open'));
    await expect(optionsFooter).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(bookOptions).toHaveCount(0);

    // Zero stray [inert] elements remain once all sheets and dialogs are closed.
    await expect(page.locator('[inert]')).toHaveCount(0);
  });

  test('390x844 phone first Expand tap while a ribbon tab sheet is open closes the sheet and unfolds the tutorial dock', async ({
    page,
  }) => {
    await openStudio(page, { width: 390, height: 844 });
    await startTutorialFromWelcome(page);
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible({ timeout: 30_000 });

    const dock = page.getByTestId('tutorial-dock');
    const strip = page.getByTestId('tutorial-strip');
    const ribbonSheet = page.getByTestId('phone-ribbon-sheet');

    // Fold the tutorial dock to the strip, then open a phone ribbon sheet so the strip layers at its foot.
    await expect(dock).toBeVisible();
    await page.getByTestId('tutorial-expand').click();
    await expect(strip).toBeVisible();
    await expect(dock).toHaveCount(0);

    await openTab(page, 'manuscript');
    await expect(ribbonSheet).toBeVisible();
    await expect(strip).toBeVisible();

    // First tap on Expand closes the ribbon tab sheet and unfolds the full dock in one step.
    await strip.getByTestId('tutorial-expand').click();
    await expect(ribbonSheet).toHaveCount(0);
    await expect(dock).toBeVisible();
    await expect(strip).toHaveCount(0);

    // When the dock was already unfolded, opening a ribbon sheet layers the strip and tapping
    // Expand raises the guide sheet above it cleanly without needing a second tap.
    await openTab(page, 'manuscript');
    await expect(ribbonSheet).toBeVisible();
    await expect(strip).toBeVisible();
    const stripExpand = strip.getByTestId('tutorial-expand');
    await expect(stripExpand).toHaveAttribute('aria-expanded', 'false');
    await stripExpand.click();
    await expect(stripExpand).toHaveAttribute('aria-expanded', 'true');
    await expect(strip.getByTestId('tutorial-dock')).toBeVisible();
  });

  test('tutorial change notes keep phone spread zoom steady without triggering stage scrollbars', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 360, height: 667 });
    await startTutorialFromWelcome(page);

    // Switch Fold to Quarto so Page 10 has a widow cue at the compact phone fit height.
    await id('ribbon-tab-print').click();
    await id('ribbon-impose-page-paper').click();
    await id('select-impose-format-dialog').click();
    await page.getByRole('option', { name: /Quarto/i }).click();
    await id('page-paper-close').click();

    // Jump to step 5 (widows), inspect the first widow page, then enable widow guard and compile.
    await id('tutorial-step-button').click();
    await id('tutorial-step-list').getByRole('option').nth(4).click();
    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-tutorial-step', '5');
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });

    await id('status-inspector-toggle').click();
    await id('inspector-tab-widows').click();
    await id('widow-page-0').click();
    if (await id('phone-return-back').isVisible()) await id('phone-return-back').click();
    if (await id('craft-inspector-close').isVisible()) await id('craft-inspector-close').click();

    await id('ribbon-tab-design').click();
    await id('switch-widow-control').click();
    await id('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-widows', '0', { timeout: 40_000 });
    await expect(page.locator('[data-change-note]')).toBeVisible();

    // The scrolling stage sits inside a non-scrolling measurement wrapper, never overflows when
    // the change note is mounted, keeps the note inside its client width, and holds zoom steady.
    const report = await page.evaluate(() => new Promise<{
      parentOverflow: string;
      zooms: string[];
      overflowX: boolean;
      overflowY: boolean;
      noteRight: number;
      clientWidth: number;
    }>((resolve) => {
      const zooms: string[] = [];
      let frames = 0;
      const stage = document.querySelector<HTMLElement>('[data-testid="spread-stage"]')!;
      const parentOverflow = getComputedStyle(stage.parentElement!).overflow;
      let overflowX = false;
      let overflowY = false;
      let noteRight = 0;
      let clientWidth = 0;
      function sample() {
        const z = document.querySelector('[data-testid="zoom-readout"]')?.textContent?.trim() ?? '';
        if (z && zooms[zooms.length - 1] !== z) zooms.push(z);
        if (stage.scrollWidth > stage.clientWidth) overflowX = true;
        if (stage.scrollHeight > stage.clientHeight) overflowY = true;
        const note = document.querySelector('[data-change-note]');
        if (note) noteRight = Math.max(noteRight, note.getBoundingClientRect().right);
        clientWidth = stage.clientWidth;
        if (++frames < 20) requestAnimationFrame(sample);
        else resolve({ parentOverflow, zooms, overflowX, overflowY, noteRight, clientWidth });
      }
      requestAnimationFrame(sample);
    }));

    expect(report.parentOverflow).toBe('visible');
    expect(report.zooms).toHaveLength(1);
    expect(report.overflowX).toBe(false);
    expect(report.overflowY).toBe(false);
    expect(report.noteRight).toBeLessThanOrEqual(report.clientWidth - 3.9);
  });
});

/** A translated instruction can include distinct text nodes around a setting name. */
async function expectWholeWords(label: Locator) {
  const broken = await label.evaluate((el) => {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    const split: string[] = [];
    for (let text = walker.nextNode(); text; text = walker.nextNode()) {
      for (const match of text.textContent!.matchAll(/\S+/gu)) {
        range.setStart(text, match.index);
        range.setEnd(text, match.index + match[0].length);
        const lines = new Set([...range.getClientRects()].map((box) => box.top));
        if (lines.size > 1) split.push(match[0]);
      }
    }
    return split;
  });
  expect(broken, label.toString()).toEqual([]);
}

for (const locale of ['de', 'es']) {
  test.describe(`Spacing feedback on a short phone (${locale})`, () => {
    test.use({ locale, hasTouch: true });

    test('both changed chapters stay readable during the highlight', async ({ page }) => {
      await tightenOnShortPhone(page);
      const tune = page.locator('[data-tutorial-change]:not([aria-current]) [data-tutorial-target^="override-tune-"]').first();
      await expectRingOn(page, (await tune.getAttribute('data-tutorial-target'))!);
      await expectSpacingChangesClear(page);
      await tune.tap();
      await expectOverrideInReach(page);
    });

    test('showing the changes again keeps both rows above the scroll cue after the guide grows', async ({ page }) => {
      await tightenOnShortPhone(page);
      await page.getByTestId('craft-inspector-close').tap();
      await page.getByTestId('tutorial-next').tap();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '7');
      await page.getByTestId('tutorial-prev').tap();
      await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', '6');
      await page.getByTestId('tutorial-show-overrides').tap();
      // The guide folds to a strip at the foot of the sheet and then gains the Tune instruction.
      const strip = page.getByTestId('tutorial-strip');
      await expect(page.getByTestId('tutorial-result')).toContainText('Chapter II');
      await expect.poll(async () => {
        const sheet = (await page.getByTestId('craft-inspector').boundingBox())!;
        return Math.round(sheet.y + sheet.height) - Math.round((await strip.boundingBox())!.y);
      }).toBe(0);
      await expect.poll(() => spacingChangesClear(page)).toBe(true);
    });

    test('a short landscape window leaves room for the Inspector, the status bar and Next', async ({ page }) => {
      await tightenOnShortPhone(page);
      await page.setViewportSize({ width: 568, height: 320 });
      const tab = page.getByTestId('ribbon-tab-design');
      await expect(tab).toHaveAttribute('aria-expanded', 'false');
      const body = page.getByTestId('craft-inspector-body');
      const status = page.getByTestId('status-bar');
      const strip = page.getByTestId('tutorial-strip');
      await expect(strip).toBeVisible();
      for (const box of [await body.boundingBox(), await strip.boundingBox()]) {
        expect(box!.y + box!.height).toBeLessThanOrEqual((await status.boundingBox())!.y + 1);
      }
      await expect(status).toBeInViewport({ ratio: 1 });
      // A changed chapter's summary may wrap past the Inspector's height, which then scrolls; the
      // row's own buttons stay in view and take a press where they are.
      const change = page.locator('[data-tutorial-change]:not([aria-current])').first();
      const tune = change.locator('[data-tutorial-target^="override-tune-"]');
      await expectRingOn(page, (await tune.getAttribute('data-tutorial-target'))!);
      for (const control of [tune, change.locator('[data-testid^="override-delete-"]'), page.getByTestId('tutorial-next')]) {
        const reached = await control.evaluate((el) => {
          const r = el.getBoundingClientRect();
          return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
        });
        expect(reached, `${control} can be pressed in place`).toBe(true);
      }
      // The fold is not a saved preference: a tab shows the ribbon, and it stays while the Inspector is closed.
      await tab.click();
      await expect(tab).toHaveAttribute('aria-expanded', 'true');
      await page.getByTestId('craft-inspector-close').click();
      await expect(tab).toHaveAttribute('aria-expanded', 'true');
      await page.getByTestId('status-inspector-toggle').click();
      await expect(tab).toHaveAttribute('aria-expanded', 'false');
    });
  });
}

/** The endings step at 320x568 with both short endings tightened from the Inspector sheet. */
async function tightenOnShortPhone(page: Page) {
  await openStudio(page, { width: 320, height: 568 });
  await startTutorialFromWelcome(page);
  await turnOnWidowGuard(page);
  await page.getByTestId('tutorial-step-button').tap();
  await page.getByTestId('tutorial-step-list').getByRole('option').nth(5).tap();
  await expectRingOn(page, 'status-inspector-toggle');
  await page.getByTestId('status-inspector-toggle').tap();
  // This is the first Inspector visit. It opens every section with findings.
  await expect(page.getByTestId('inspector-tab-trailing')).toHaveAttribute('aria-expanded', 'true');
  await page.getByTestId('inspector-nudge-apply').tap();
  await expect(page.getByTestId('tutorial-result')).toContainText('2 → 0', { timeout: 40_000 });
}

/** Every highlighted change shows above the Inspector's scroll cue and takes a tap through its full height. */
async function spacingChangesClear(page: Page) {
  return page.locator('[data-tutorial-change]').evaluateAll((rows) => rows.length === 2 && rows.every((el) => {
    const r = el.getBoundingClientRect();
    const cue = el.closest('[data-q-slot="dialog"]')?.querySelector('[data-testid="dialog-scroll-cue"]');
    return (!cue || r.bottom <= cue.getBoundingClientRect().top) &&
      [r.top + 2, r.bottom - 2].every((y) => el.contains(document.elementFromPoint(r.left + r.width / 2, y)));
  }));
}

for (const locale of ['fr', 'de']) {
  test.describe(`Tutorial on a narrow touch screen (${locale})`, () => {
    test.use({ locale, hasTouch: true });

    test('every step shows one action above the footer with most of the screen left for the book', async ({
      page,
    }) => {
      await openStudio(page, { width: 320, height: 568 });
      await startTutorialFromWelcome(page);
      const dock = page.getByTestId('tutorial-dock');
      const next = dock.getByTestId('tutorial-next');
      for (let i = 1; i <= TUTORIAL_STEP_COUNT; i++) {
        await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-tutorial-step', String(i));
        const visible = dock.getByTestId('tutorial-locate');
        await expect(visible).toHaveCount(1);
        await expect(visible).toBeInViewport({ ratio: 1 });
        const title = dock.getByTestId('tutorial-title');
        await expect(title).toBeInViewport({ ratio: 1 });
        await expectWholeWords(title);
        const { offCentreControls } = await auditLayout(page);
        expect(offCentreControls.filter((item) => item.testId === 'tutorial-locate')).toEqual([]);
        if (i === 2) await expect(dock.locator('blockquote mark')).toBeInViewport({ ratio: 1 });
        const rect = (await dock.boundingBox())!;
        expect(rect.height).toBeLessThan(568 * 0.4);
        const heading = (await title.boundingBox())!;
        const picker = (await dock.getByTestId('tutorial-step-button').boundingBox())!;
        expect(heading.y + heading.height / 2).toBeCloseTo(picker.y + picker.height / 2, 0);
        const action = (await visible.boundingBox())!;
        expect(action.y + action.height).toBeLessThanOrEqual((await next.boundingBox())!.y);
        // Opening a ribbon sheet replaces the dock with a narrower instruction beside Skip.
        if (i === 4 || i === 7) {
          const tab = i === 4 ? 'ribbon-tab-design' : 'ribbon-tab-print';
          await expectRingOn(page, tab);
          await page.getByTestId(tab).tap();
          await expectGuidedField(page, i === 4 ? 'btn-more-typeset-options' : 'ribbon-impose-options');
          const strip = page.getByTestId('tutorial-strip');
          const instruction = strip.getByTestId('tutorial-locate').locator(':scope > span').first();
          await expect(instruction).toBeInViewport({ ratio: 1 });
          await expectWholeWords(instruction);
          await page.getByTestId(tab).tap();
          await expect(dock).toBeVisible();
          await expectBackLayerReleased(page);
        }
        if (i < TUTORIAL_STEP_COUNT) await next.tap();
      }
    });
  });
}

test.describe('French on a narrow touch screen', () => {
  test.use({ locale: 'fr', hasTouch: true });

  test('preview links reveal the focused setting above the scroll cue with print warnings', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    const small = { width: 320, height: 568 };
    await openStudio(page, small);
    const pdf = buildSamplePdf({ widthMm: 220, heightMm: 310 });
    await importPdfFromWelcome(page, 'large.pdf', pdf);
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await page.keyboard.press('Control+k');
    await id('command-palette-input').fill('offset x');
    await id('palette-item-back-offset-x').tap();
    await expect(id('impose-options-warnings')).toBeVisible();
    await expect(id('input-offset-x')).toBeFocused();
    await expectReachableField(page, 'input-offset-x');

    const table = id('impose-preview-light-table');
    const registration = table.locator('[data-part="registration"]');
    for (const size of [small, { width: 844, height: 390 }, { width: 390, height: 844 }]) {
      await page.setViewportSize(size);
      if (size.width > size.height) {
        await expect(id('impose-options-preview')).toHaveAttribute('data-collapsed', 'true');
        await id('btn-toggle-options-preview').tap();
      }
      await id('impose-preview-turn-edge').tap();
      await expect(id('select-flip-edge-dialog').locator(':focus')).toHaveCount(1);
      await expectReachableField(page, 'select-flip-edge-dialog');
      await registration.tap();
      await expect(id('input-offset-x')).toBeFocused();
      await expectReachableField(page, 'input-offset-x');
    }

    // A highlighted page must leave the fold available, just as registration leaves the turn edge.
    // Both are Page & Paper's, which draws the same sheet.
    await page.setViewportSize(small);
    await id('impose-options-close').tap();
    await (await ribbonControl(page, 'print', 'ribbon-impose-page-paper')).tap();
    const sheet = id('impose-preview-sheet-face');
    await sheet.locator('[data-part="cells"]').tap();
    await expect(id('select-scaling-mode')).toBeFocused();
    await sheet.locator('[data-part="format"]').tap();
    await expect(id('select-impose-format-dialog')).toBeFocused();

    await id('select-impose-format-dialog').tap();
    await page.getByRole('option', { name: /octavo/i }).tap();
    await expect(id('impose-preview-page-block')).toHaveCount(8);
    await id('page-paper-close').tap();
    await (await ribbonControl(page, 'print', 'ribbon-impose-options')).tap();
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await id('btn-rotate-preview').tap();
    await expect(table).toHaveAttribute('data-rotated', 'true');
    await registration.tap();
    await expect(id('input-offset-x')).toBeFocused();
    await id('impose-preview-turn-edge').tap();
    await expect(id('select-flip-edge-dialog').locator(':focus')).toHaveCount(1);
  });

  test('dense folds keep page numbers separate or make both sides available on focus', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page, { width: 320, height: 568 });
    const pdf = buildSamplePdf({ pages: 64, widthMm: 220, heightMm: 310 });
    await importPdfFromWelcome(page, 'dense.pdf', pdf);
    await expect(id('imposed-sheet-stage')).toBeVisible();
    await dismissVisibleNotices(page);
    await page.keyboard.press('Control+k');
    await id('command-palette-input').fill('offset x');
    await id('palette-item-back-offset-x').tap();
    // The fold is set outside Impose Options, which then draws it on the sheet.
    const setFold = async (name: RegExp, cells: number) => {
      await id('impose-options-close').tap();
      await (await ribbonControl(page, 'print', 'select-impose-format')).tap();
      await page.getByRole('option', { name }).tap();
      await (await ribbonControl(page, 'print', 'ribbon-impose-options')).tap();
      await id('impose-preview-sheet').tap();
      await expect(id('impose-preview-page-block')).toHaveCount(cells);
    };
    const readNumbers = async (view: string) => {
      const numbers = id(view).locator('[data-page-label]');
      await expect(numbers).toHaveCount(16);
      const overlaps = await numbers.evaluateAll((nodes) => {
        const boxes = nodes.map((n) => n.getBoundingClientRect());
        return boxes.some((r, i) => boxes.slice(i + 1).some((q) =>
          r.left < q.right && q.left < r.right && r.top < q.bottom && q.top < r.bottom));
      });
      expect(overlaps, view).toBe(false);
      return numbers.allTextContents();
    };

    await setFold(/octavo/i, 8);
    // Impose Options opens on Printer & duplex, where the Sheet tab was chosen: go back to Duplex.
    await openOptionsSection(page, 'duplex', 'impose-options-dialog');
    await id('impose-preview-duplex').tap();
    const table = 'impose-preview-light-table';
    const pages = await readNumbers(table);
    const rotate = id('btn-rotate-preview');
    await rotate.tap();
    await expect(id(table)).toHaveAttribute('data-rotated', 'true');
    await expect(id(table).locator('[data-page-label]')).toHaveCount(0);
    await rotate.press('Tab');
    await expect(id(table).getByRole('img')).toBeFocused();
    const tip = page.getByRole('tooltip');
    await expect(tip).toBeVisible();
    expect((await tip.innerText()).match(/\d+/g)).toEqual(pages);

    await setFold(/seize/i, 16);
    // Reopening Impose Options starts the preview upright again.
    const sheet = 'impose-preview-sheet-face';
    await expect(id(sheet)).not.toHaveAttribute('data-rotated', 'true');
    await rotate.tap();
    await expect(id(sheet)).toHaveAttribute('data-rotated', 'true');
    await readNumbers(sheet);
    await id('impose-preview-side').tap();
    await expect(id(sheet)).toHaveAttribute('data-side', 'back');
    await readNumbers(sheet);

    await page.setViewportSize({ width: 390, height: 844 });
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    await id('impose-preview-creep-view-sheet').tap();
    const creep = 'impose-preview-creep-sheet';
    await expect(id(creep)).toHaveAttribute('data-rotated', 'true');
    await rotate.tap();
    const inner = await readNumbers(creep);
    await rotate.tap();
    await expect(id(creep).locator('[data-page-label]')).toHaveCount(0);
    await rotate.press('Tab');
    await expect(id(creep).getByRole('img')).toBeFocused();
    await expect(tip).toBeVisible();
    expect((await tip.innerText()).match(/\d+/g)).toEqual(inner);
  });

  test('the chapter preview keeps page turns, zoom and fit visible above the tutorial', async ({ page }) => {
    await openStudio(page, { width: 390, height: 844 });
    await startTutorialFromWelcome(page);
    const paper = page.getByTestId('preview-svg-page-1');
    const toolbar = page.getByTestId('preview-toolbar');
    await expect(paper).toBeVisible();
    for (const width of [390, 360, 320]) {
      await page.setViewportSize({ width, height: width === 320 ? 568 : 844 });
      await expect.poll(() => toolbar.evaluate((el) => {
        const track = el.firstElementChild!;
        const page = document.querySelector('[data-testid="preview-svg-page-1"]')!;
        return el.getBoundingClientRect().top >= page.getBoundingClientRect().bottom + 3 &&
          track.scrollWidth <= track.clientWidth;
      })).toBe(true);
      await expect(page.getByTestId('btn-zoom-fit')).toBeInViewport({ ratio: 1 });
    }
  });

  test('options keep the selected tab in view on rotation and the centre label clear of the blocks', async ({
    page,
  }) => {
    const portrait = { width: 390, height: 844 };
    await openImposeOptions(page, portrait);
    for (const section of ['creep', 'marks']) {
      await openOptionsSection(page, section, 'impose-options-dialog');
      if (section === 'creep') {
        await expect(page.getByTestId('impose-preview-creep')).toHaveAttribute('data-view', 'edge');
        await page.getByTestId('impose-preview-creep-view-stacked').click();
      }
      const selected = page.locator(`[data-section-tab="${section}"][aria-selected="true"]`);
      await expect(selected).toBeInViewport({ ratio: 1 });
      await page.setViewportSize({ width: portrait.height, height: portrait.width });
      await expect(selected).toBeInViewport({ ratio: 1 });
      for (const size of [portrait, { width: 320, height: 568 }]) {
        await page.setViewportSize(size);
        await expect(selected).toBeInViewport({ ratio: 1 });
        if (section === 'creep') {
          const figure = page.getByTestId('impose-preview-creep-stacked');
          const label = figure.getByText('feuille centrale', { exact: true });
          await expect(label).toBeVisible();
          const blocks = figure.getByTestId('impose-preview-creep-block');
          await expect(blocks).toHaveCount(2);
          const bottom = await blocks.evaluateAll((nodes) =>
            Math.max(...nodes.map((node) => node.getBoundingClientRect().bottom)),
          );
          expect((await label.boundingBox())!.y).toBeGreaterThan(bottom);
        }
      }
    }

    // Browsing earlier tabs and focusing one must leave the selected section unchanged.
    const rail = page.locator('[data-q-slot="options-section-rail"]');
    await rail.evaluate((el) => el.scrollTo({ left: 0 }));
    await expect(rail).not.toHaveAttribute('data-scroll-start', '');
    const first = rail.getByRole('tab').first();
    await first.focus();
    await expect(first).toBeFocused();
    await expect(rail.getByRole('tab', { selected: true })).toHaveAttribute('data-section-tab', 'marks');
    expect(await rail.evaluate((el) => el.scrollLeft)).toBe(0);
  });

  test('exaggerated creep leaves a gutter between the printed blocks on both previews', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await openImposeOptions(page, { width: 320, height: 568 });
    await openOptionsSection(page, 'creep', 'impose-options-dialog');
    const input = page.getByTestId('input-creep-mm');
    await input.fill('2');
    await input.press('Enter');
    for (const view of ['stacked', 'sheet']) {
      await page.getByTestId(`impose-preview-creep-view-${view}`).click();
      const figure = page.getByTestId(`impose-preview-creep-${view}`);
      await expect(figure).not.toHaveAttribute('data-shift-drawn', '1.00');
      const blocks = figure.getByTestId('impose-preview-creep-block');
      await expect(blocks).toHaveCount(2);
      const gap = await blocks.evaluateAll(([left, right]) =>
        right.getBoundingClientRect().left - left.getBoundingClientRect().right,
      );
      expect(gap, view).toBeGreaterThan(0);
    }
  });

  test('the marker stays together and the focused paragraph clears the tools and guide', async ({ page }) => {
    await openStudio(page, { width: 320, height: 680 });
    await startTutorialFromWelcome(page);
    await page.getByTestId('tutorial-step-button').tap();
    await page.getByTestId('tutorial-step-list').getByRole('option').nth(1).tap();
    await expectRingOn(page, 'view-mode-edit');
    await page.getByTestId('view-mode-edit').tap();
    const card = page.locator('[data-testid^="block-card-"]').first();
    await expect(card).toBeVisible();
    await dismissVisibleNotices(page);
    await page.evaluate(() => document.fonts.ready);

    const field = card.locator('textarea');
    await expect(field).toBeFocused();
    const selected = () => field.evaluate((el: HTMLTextAreaElement) =>
      el.value.slice(el.selectionStart, el.selectionEnd));
    expect(await selected()).toBe('PIZZA ');
    const markerLines = await card.locator('strong').first().evaluate((marker) => {
      const range = document.createRange();
      range.selectNodeContents(marker);
      return range.getClientRects().length;
    });
    expect(markerLines).toBe(1);

    const { right, secondLineBottom } = await field.evaluate((el) => {
      const rect = el.getBoundingClientRect();
      const style = getComputedStyle(el);
      const top = rect.top + el.clientTop + parseFloat(style.paddingTop);
      return { right: rect.right, secondLineBottom: top + 2 * parseFloat(style.lineHeight) };
    });
    const remove = (await card.locator('[data-testid^="delete-block-"]').boundingBox())!;
    const dock = (await page.getByTestId('tutorial-dock').boundingBox())!;
    expect(remove.x - right).toBeGreaterThanOrEqual(4);
    expect(secondLineBottom).toBeLessThanOrEqual(dock.y);

    // The keyboard toolbar takes the guide's place. Recovery stays beside the paragraph.
    const original = await field.inputValue();
    await field.fill(original.slice(original.indexOf('Indeed')));
    await expect(page.getByTestId('phone-key-bar')).toBeVisible();
    await expectRingOn(page, 'tutorial-restore-paragraph');
    const restore = page.getByTestId('tutorial-restore-paragraph');
    await expect(restore).toBeInViewport({ ratio: 1 });
    await restore.tap();
    await expect(field).toHaveValue(original);
    await expect(field).toBeFocused();
    expect(await selected()).toBe('PIZZA ');
  });
});
