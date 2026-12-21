import { readFile } from 'node:fs/promises';
import type { Page } from '@playwright/test';
import { expect, test } from './test';
import { buildFormattedInlineEpub, extractZipEntries } from './fixtures';
import { chooseExport, importEpubFromWelcome, openStudio, openTab } from './helpers';

const FORMATTED_EPUB = buildFormattedInlineEpub();

interface LayoutAudit {
  clippedControls: unknown[];
  occludedControls: unknown[];
  contrastIssues: unknown[];
  horizontalOverflows: unknown[];
  runtimeErrors: string[];
}

async function auditLayout(page: Page): Promise<LayoutAudit> {
  return page.evaluate(() =>
    (window as unknown as { __quireAgent: { auditLayout: () => LayoutAudit } }).__quireAgent.auditLayout(),
  );
}

// Pause one actual save at the transport. The next keystroke must still belong to the user.
async function holdEdit(page: Page, native: boolean) {
  if (native) {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    await page.route('**/mcp', async (route) => {
      const req = route.request();
      if (req.method() === 'POST' && req.postDataJSON()?.params?.name === 'edit_block') await gate;
      await route.continue();
    });
    return release;
  }
  type Gate = Window & { releaseEdit?: () => void };
  await page.evaluate(() => {
    const post = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (this: Worker, ...args: unknown[]) {
      const msg = args[0] as { args?: Array<{ edit_text?: { edit_block?: unknown } }> };
      const send = () => post.apply(this, args as Parameters<Worker['postMessage']>);
      if (!msg?.args?.[0]?.edit_text?.edit_block) return send();
      Worker.prototype.postMessage = post;
      (window as Gate).releaseEdit = send;
    };
  });
  return async () => {
    await expect.poll(() => page.evaluate(() => Boolean((window as Gate).releaseEdit))).toBe(true);
    await page.evaluate(() => (window as Gate).releaseEdit!());
  };
}

test.describe('Text View Inline Formatting, Canonical Markup & Block Alignment', () => {
  test('typing after applying a block preserves the old wording as a new draft and keeps focus', async ({ page }, info) => {
    const id = (name: string) => page.getByTestId(name);
    await openStudio(page);
    await id('input-import-file').setInputFiles({
      name: 'typing.md', mimeType: 'text/markdown', buffer: Buffer.from('# One\n\nFirst\n\nSecond\n'),
    });
    await id('tree-node-1').click();
    await id('view-mode-edit').click();
    await id('block-prose-1-0').click();
    const first = id('block-editor-1-0');
    const release = await holdEdit(page, info.project.name === 'local-native');
    await first.fill('First!');
    await first.press('Control+Enter');
    await expect(id('save-block-1-0')).toBeDisabled();
    await first.press('Backspace');
    await first.press('Control+Enter');
    await id('block-prose-1-1').click();
    const second = id('block-editor-1-1');
    await second.fill('Second!');
    await release();
    await expect(id('block-prose-1-0')).toHaveText('First');
    await expect(second).toBeFocused();
    await page.keyboard.type('?');
    await expect(second).toHaveValue('Second!?');
    await second.press('Control+Enter');
    await expect(id('block-prose-1-1')).toHaveText('Second!?');
    for (const expected of ['Second', 'First!', 'First']) {
      await id('btn-undo').click();
      await expect(id(expected === 'Second' ? 'block-prose-1-1' : 'block-prose-1-0')).toHaveText(expected);
    }
  });

  test('a lost block edit reply keeps both retry and restoring the old wording available', async ({
    page, runtimeErrors,
  }, info) => {
    test.skip(info.project.name !== 'local-native', 'Drops the reply after a real MCP edit');
    runtimeErrors.allow(/net::ERR_CONNECTION_RESET/);
    const id = (key: string) => page.getByTestId(key);
    await openStudio(page);
    await id('input-import-file').setInputFiles({
      name: 'review.md', mimeType: 'text/markdown', buffer: Buffer.from('# One\n\nFirst\n\nSecond\n'),
    });
    await id('tree-node-1').click();
    await id('view-mode-edit').click();
    let dropped = false;
    await page.route('**/mcp', async (route) => {
      const req = route.request();
      if (dropped || req.method() !== 'POST' || req.postDataJSON().params?.name !== 'edit_block') {
        return route.continue();
      }
      dropped = true;
      const reply = await route.fetch();
      expect((await reply.json()).result.isError).toBe(false);
      await route.abort('connectionreset');
    });
    await id('block-prose-1-0').click();
    const editor = id('block-editor-1-0');
    await editor.fill('Replacement');
    await editor.press('Control+Enter');
    await expect.poll(() => page.evaluate(() => window.__quireAgent.getCraftTelemetry().lastError)).toBeTruthy();
    await expect(id('save-block-1-0')).toBeEnabled();
    await editor.press('Control+Enter');
    await expect(id('block-error-1-0')).toBeVisible();
    await expect(id('save-block-1-0')).toBeEnabled();
    await editor.fill('First');
    await editor.press('Control+Enter');
    await expect(id('block-prose-1-0')).toHaveText('First');
    await id('btn-undo').click();
    await expect(id('block-prose-1-0')).toHaveText('Replacement');
  });

  test('Delete protects the selected draft and keeps its text when other blocks shift', async ({ page }) => {
    const id = (s: string) => page.getByTestId(s);
    await openStudio(page);
    await id('input-import-file').setInputFiles({
      name: 'drafts.md', mimeType: 'text/markdown',
      buffer: Buffer.from('# One\n\nFirst\n\nSecond\n\nThird\n\nFourth\n'),
    });
    await id('tree-node-1').click();
    await id('view-mode-edit').click();
    const toggle = async (index: number) => {
      const card = id(`block-card-1-${index}`);
      await card.hover();
      await card.getByRole('checkbox', { name: `Select block ${index + 1}`, exact: true }).click();
    };
    await id('block-prose-1-1').click();
    const next = 'Keep this version of the second paragraph.';
    await id('block-editor-1-1').fill(next);
    await expect(id('block-editor-1-1')).toHaveAccessibleName('Block 2 (paragraph)');
    await id('block-actions-1-1').click();
    await expect(id('delete-block-1-1')).toHaveAttribute('aria-disabled', 'true');
    await expect(id('delete-block-1-1')).toContainText(/Apply or discard/);
    await id('select-blocks-1-1').click();
    await toggle(0);
    await expect(id('btn-delete-selected-blocks')).toBeDisabled();
    await expect(id('btn-delete-selected-blocks')).toHaveAttribute('data-q-tip', /Apply or discard/);
    await toggle(1);
    await toggle(2);
    await id('btn-delete-selected-blocks').click();
    await expect(id('block-editor-1-0')).toHaveValue(next);
    await expect(id('block-editor-1-0')).toHaveAccessibleName('Block 1 (paragraph)');
    await expect(id('save-block-1-0')).toHaveAccessibleName('Apply block 1');
    await expect(id('block-prose-1-1')).toHaveText('Fourth');
    await id('save-block-1-0').click();
    await expect(id('block-prose-1-0')).toHaveText(next);
    await id('btn-undo').click();
    await expect(id('block-prose-1-0')).toHaveText('Second');
    await id('btn-undo').click();
    await expect(id('block-prose-1-0')).toHaveText('First');
    await expect(id('block-prose-1-1')).toHaveText('Second');
  });

  test('renders inline runs, suppresses dominant body left-class, preserves spans on plain edit, validates canonical markup, and round-trips alignment via Typst and .quire', async ({
    page,
    runtimeErrors,
  }) => {
    // Expected 422 response when deliberately submitting invalid markup to verify inline error recovery.
    runtimeErrors.allow(/422|canonical markup|non-canonical/i);

    await openStudio(page, { width: 1366, height: 860 });
    await importEpubFromWelcome(page, 'typesetter-proof.epub', FORMATTED_EPUB, 'Typesetter Proof');

    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();

    // 1. Resting proof prose renders all inline semantics and suppresses dominant `.calibre1` left class.
    const firstProse = page.locator('[data-testid^="block-prose-"]').first();
    await expect(firstProse).toBeVisible();
    await expect(firstProse).toHaveAttribute('data-align', 'inherit');
    await expect(firstProse.locator('em')).toHaveText('linen thread');
    await expect(firstProse.locator('strong')).toHaveText('every folio');
    await expect(firstProse.locator('sup')).toHaveText('st');
    await expect(firstProse.locator('sub')).toHaveText('2');
    await expect(firstProse.locator('[data-testid="inline-footnote"]')).toContainText(
      'Sized with wheat paste.',
    );

    const rubyProse = page
      .locator('[data-testid^="block-prose-"]')
      .filter({ hasText: 'Line two with' })
      .first();
    await expect(rubyProse).toHaveAttribute('data-align', 'inherit');
    await expect(rubyProse.locator('br')).toHaveCount(1);
    await expect(rubyProse.locator('ruby rt')).toHaveText('かんじ');

    const centeredProse = page
      .locator('[data-testid^="block-prose-"]')
      .filter({ hasText: 'Dedicated to the Bindery' })
      .first();
    await expect(centeredProse).toHaveAttribute('data-align', 'center');

    const signedProse = page
      .locator('[data-testid^="block-prose-"]')
      .filter({ hasText: 'Signed, Master Binder' })
      .first();
    await expect(signedProse).toHaveAttribute('data-align', 'right');

    // Semantic read-only blocks: blockquote with nested emphasis + right-aligned attribution, centered heading, list.
    const quote = page.locator('blockquote').first();
    await expect(quote).toBeVisible();
    await expect(quote.locator('em')).toHaveText('good paper');
    await expect(quote.locator('[data-align="right"]')).toContainText('The Guild');

    const centeredHeading = page
      .locator('[data-testid^="block-prose-"]')
      .filter({ hasText: 'Part II: Notes' })
      .first();
    await expect(centeredHeading).toHaveAttribute('data-align', 'center');

    const listBlock = page.getByTestId('text-edit-view').locator('ul').first();
    await expect(listBlock.locator('strong')).toHaveText('checked');
    await expect(listBlock.locator('em')).toHaveText('folded');

    // 2. Multi-point plain-text edit preserves untouched inline spans in the middle.
    // Browser WASM Text view notes CJK fallback fonts on chapters with CJK glyphs (not in Native).
    const telemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    const cjkHint = page.getByTestId('text-cjk-fallback-hint');
    if (telemetry.runtime === 'browser_wasm') {
      await expect(cjkHint).toBeVisible();
    } else {
      await expect(cjkHint).toHaveCount(0);
    }

    // Block with ruby + <br/> shows both compact corner pills in Plain mode.
    await rubyProse.click();
    const rubyCue = page.locator('[data-testid^="block-plain-inline-cue-"]').first();
    await expect(rubyCue).toBeVisible();
    await expect(rubyCue).toContainText(/ruby/i);
    await expect(rubyCue).toContainText('↵');
    await page.keyboard.press('Escape');

    await firstProse.click();
    const firstEditor = page.locator('[data-testid^="block-editor-"]').first();
    await expect(firstEditor).toBeVisible();
    const plainCue = page.locator('[data-testid^="block-plain-inline-cue-"]').first();
    await expect(plainCue).toBeVisible();
    await expect(plainCue).toContainText(/note/i);
    const plainValue = await firstEditor.inputValue();
    expect(plainValue).not.toContain('<i>');
    const multiEditedPlain = plainValue
      .replace(/^The /, 'A ')
      .replace(/sizing\.$/, 'paste.');
    await firstEditor.fill(multiEditedPlain);
    await page.locator('[data-testid^="save-block-"]').first().click();

    await expect(firstProse).toBeVisible();
    await expect(firstProse).toContainText(/^A linen thread/);
    await expect(firstProse).toContainText(/paste\./);
    await expect(firstProse.locator('em')).toHaveText('linen thread');
    await expect(firstProse.locator('strong')).toHaveText('every folio');
    await expect(firstProse.locator('[data-testid="inline-footnote"]')).toContainText(
      'Sized with wheat paste.',
    );

    // 3. Opt-in Markup mode: canonical syntax, pressed state, inline error keeps draft, valid save + Undo/Redo.
    const markupToggle = page.getByTestId('btn-toggle-markup-mode');
    await expect(markupToggle).toHaveAttribute('aria-pressed', 'false');
    await markupToggle.click();
    await expect(markupToggle).toHaveAttribute('aria-pressed', 'true');
    await firstProse.click();
    await expect(firstEditor).toBeVisible();
    await expect(page.locator('[data-testid^="block-format-markup-"]').first()).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await expect(page.locator('[data-testid^="block-format-plain-"]').first()).toHaveAttribute(
      'aria-pressed',
      'false',
    );
    await expect(page.locator('[data-testid^="block-plain-inline-cue-"]')).toHaveCount(0);
    const markupValue = await firstEditor.inputValue();
    expect(markupValue).toContain('<i>linen thread</i>');
    expect(markupValue).toContain('<b>every folio</b>');
    expect(markupValue).toContain('<fn>Sized with wheat paste.</fn>');

    // Invalid non-canonical tag shows actionable inline alert and preserves draft without closing editor.
    const invalidDraft = 'A <strong>non-canonical</strong> draft.';
    await firstEditor.fill(invalidDraft);
    const saveBtn = page.locator('[data-testid^="save-block-"]').first();
    const [taBox, saveBox] = await Promise.all([firstEditor.boundingBox(), saveBtn.boundingBox()]);
    expect(taBox && saveBox).toBeTruthy();
    // Save button sits in the edit bar below the textarea and must never overlap the text area.
    expect(saveBox!.y).toBeGreaterThanOrEqual(taBox!.y + taBox!.height - 1);
    await saveBtn.click();
    const blockError = page.locator('[data-testid^="block-error-"]').first();
    await expect(blockError).toBeVisible();
    await expect(blockError).toContainText('<b>');
    await expect(firstEditor).toHaveValue(invalidDraft);

    // Invalid tag matching transport keywords (e.g. <WASM>) stays an inline error, never sets lastError.
    await firstEditor.fill('<WASM>tag</WASM>');
    await saveBtn.click();
    await expect(blockError).toContainText('<WASM>');
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute('data-quire-last-error', '');

    // Valid canonical markup with nested bold+italic and ruby saves, updates resting prose, and restores focus.
    const updatedMarkup =
      'A <b><i>nested linen</i></b> proof with <ruby>紙<rt>かみ</rt></ruby> and <fn>Fresh note.</fn>';
    await firstEditor.fill(updatedMarkup);
    await saveBtn.click();
    await expect(blockError).toHaveCount(0);
    await expect(firstProse.locator('strong em')).toHaveText('nested linen');
    await expect(firstProse.locator('ruby rt')).toHaveText('かみ');
    await expect(firstProse.locator('[data-testid="inline-footnote"]')).toContainText('Fresh note.');
    await expect(page.locator(':focus')).toHaveAttribute('data-testid', /^edit-block-/);

    // Undo and Redo restore exact inline structure.
    await page.getByTestId('btn-undo').click();
    await expect(firstProse.locator('em')).toHaveText('linen thread');
    await page.getByTestId('btn-redo').click();
    await expect(firstProse.locator('strong em')).toHaveText('nested linen');

    // 4. Alignment controls (Center -> Right -> Auto -> Undo -> Right), draft-safe align Undo,
    //    Escape focus restoration, edit-panel unsaved-draft note, and layout audit in Light & Dark.
    await page.getByTestId('btn-plain-mode').click();
    await expect(markupToggle).toHaveAttribute('aria-pressed', 'false');
    // After saving ruby + footnote markup in step 3, Plain mode cues both inline kinds on block 0.
    await firstProse.click();
    const richPlainCue = page.locator('[data-testid^="block-plain-inline-cue-"]').first();
    await expect(richPlainCue).toBeVisible();
    await expect(richPlainCue).toContainText(/note/i);
    await expect(richPlainCue).toContainText(/ruby/i);
    await page.keyboard.press('Escape');
    await centeredProse.click();
    const activeEditBar = page.locator('[data-testid^="block-edit-bar-"]').first();
    await expect(activeEditBar).toBeVisible();
    await expect(activeEditBar.locator('[data-testid^="block-align-center-"]')).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    // Plain-mode centered textarea must span full prose column width (never shrink-wrap left).
    const centeredEditor = page.locator('[data-testid^="block-editor-"]').first();
    const [centeredTaBox, centeredBarBox] = await Promise.all([
      centeredEditor.boundingBox(),
      activeEditBar.boundingBox(),
    ]);
    expect(centeredTaBox && centeredBarBox).toBeTruthy();
    expect(centeredTaBox!.width).toBeGreaterThanOrEqual(centeredBarBox!.width - 12);

    await page.emulateMedia({ reducedMotion: 'reduce' });
    for (const theme of ['light', 'dark'] as const) {
      await page.evaluate((t) => {
        document.documentElement.dataset.theme = t;
      }, theme);
      await page.evaluate(
        () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))),
      );
      const audit = await auditLayout(page);
      expect(audit.clippedControls, `clipped controls in ${theme}`).toEqual([]);
      expect(audit.occludedControls, `occluded controls in ${theme}`).toEqual([]);
      expect(audit.contrastIssues, `contrast issues in ${theme}`).toEqual([]);
      expect(audit.horizontalOverflows, `horizontal overflows in ${theme}`).toEqual([]);
      expect(audit.runtimeErrors, `runtime errors in ${theme}`).toEqual([]);
    }
    await page.evaluate(() => {
      document.documentElement.dataset.theme = 'light';
    });

    // Type an unsaved draft, commit Align right, then Undo alignment: draft must stay intact!
    const draftOriginal = await centeredEditor.inputValue();
    const unsavedDraft = `${draftOriginal} (unsaved draft)`;
    await centeredEditor.fill(unsavedDraft);

    // Edit review tools disclose active unsaved drafts while a draft is open.
    await openTab(page, 'manuscript');
    await page.getByTestId('ribbon-smart-typography').click();
    await expect(page.getByTestId('edit-panel-drafts-note')).toBeVisible();
    await page.getByTestId('btn-edit-review-close').click();

    await activeEditBar.locator('[data-testid^="block-align-right-"]').click();
    await expect(activeEditBar.locator('[data-testid^="block-align-right-"]')).toHaveAttribute(
      'aria-pressed',
      'true',
    );
    await page.getByTestId('btn-undo').click();
    await expect(centeredEditor).toBeVisible();
    await expect(centeredEditor).toHaveValue(unsavedDraft);
    await expect(activeEditBar.locator('[data-testid^="block-align-center-"]')).toHaveAttribute(
      'aria-pressed',
      'true',
    );

    // Discard draft, then apply Right -> Close, Auto -> Escape (restores focus to edit-block-*), Undo -> Right.
    await activeEditBar.locator('[data-testid^="cancel-block-"]').click();
    await expect(page.locator(':focus')).toHaveAttribute('data-testid', /^edit-block-/);

    await centeredProse.click();
    await activeEditBar.locator('[data-testid^="block-align-right-"]').click();
    await page.keyboard.press('Escape');
    await expect(centeredProse).toHaveAttribute('data-align', 'right');
    await expect(page.locator(':focus')).toHaveAttribute('data-testid', /^edit-block-/);

    await centeredProse.click();
    await page.locator('[data-testid^="block-align-inherit-"]').first().click();
    await page.locator('[data-testid^="cancel-block-"]').first().click();
    await expect(centeredProse).toHaveAttribute('data-align', 'inherit');

    await page.getByTestId('btn-undo').click();
    await expect(centeredProse).toHaveAttribute('data-align', 'right');

    // 5. Compile to Typst PDF and round-trip through .quire archive.
    await openTab(page, 'design');
    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.locator('[data-quire-studio]')).toHaveAttribute(
      'data-quire-compile-state',
      'ready',
      { timeout: 40_000 },
    );

    const [download] = await Promise.all([
      page.waitForEvent('download'),
      (await chooseExport(page, 'quire')).click(),
    ]);
    const archivePath = test.info().outputPath('typesetter-proof.quire');
    await download.saveAs(archivePath);
    // Japanese ruby in a default-font book must not bundle the host's CJK collections.
    const names = extractZipEntries(await readFile(archivePath)).map((entry) => entry.name);
    expect(names.filter((name) => name.startsWith('custom_fonts/'))).toEqual([]);

    // Close and reload the saved .quire archive to verify markup + alignment persistence.
    await page.getByTestId('ribbon-close-book').click();
    if (telemetry.runtime !== 'browser_wasm') {
      // Playwright verified the archive on disk. Studio cannot observe that save.
      await expect(page.getByTestId('replace-book-confirm')).toBeVisible();
      await page.getByTestId('confirm-close-book').click();
    }
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-file').setInputFiles(archivePath);
    await expect(page.getByTestId('project-title')).toHaveText('Typesetter Proof', {
      timeout: 20_000,
    });

    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    const reloadedFirst = page.locator('[data-testid^="block-prose-"]').first();
    await expect(reloadedFirst.locator('strong em')).toHaveText('nested linen');
    await expect(reloadedFirst.locator('ruby rt')).toHaveText('かみ');
    await expect(reloadedFirst.locator('[data-testid="inline-footnote"]')).toContainText(
      'Fresh note.',
    );
    const reloadedDedication = page
      .locator('[data-testid^="block-prose-"]')
      .filter({ hasText: 'Dedicated to the Bindery' })
      .first();
    await expect(reloadedDedication).toHaveAttribute('data-align', 'right');
  });
});
