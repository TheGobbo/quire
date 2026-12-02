import { buildSamplePng } from './fixtures';
import { openStudio } from './helpers';
import { expect, test } from './test';

test.describe('Image framing, rotation, alignment, and full-page artwork fit', () => {
  test('Customize Book Pages frames wide artwork with Fit/Fill/Margins, rotation, scale, and live DPI', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man');
    await page.getByTestId('tour-exit').click();
    await expect(page.getByTestId('tour-bar')).toBeHidden();

    // Open Book Options > Custom Pages.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('btn-more-typeset-options').click();
    await expect(page.getByTestId('typeset-craft-dialog')).toBeVisible();
    await page.getByTestId('book-options-customize-pages').click();
    const dialog = page.getByTestId('page-design-dialog');
    await expect(dialog).toBeVisible();

    // Guard unsaved text edits on slot switch and commit via Enter.
    const titleInput = page.getByTestId('page-design-title-input');
    const originalTitle = await titleInput.inputValue();
    await titleInput.fill('Unsaved Title Draft');
    await page.getByTestId('page-design-slot-select').click();
    await page.getByRole('option', { name: 'End-of-Book Page' }).click();
    await expect(dialog.getByRole('button', { name: 'Keep editing' })).toBeVisible();
    await dialog.getByRole('button', { name: 'Keep editing' }).click();
    await expect(titleInput).toHaveValue('Unsaved Title Draft');
    await titleInput.fill(originalTitle);
    await titleInput.press('Enter');
    await expect(dialog.getByRole('button', { name: 'Keep editing' })).toHaveCount(0);

    // Upload a 2:1 wide landscape PNG (800x400) onto an A5 portrait Title Page (148x210 mm).
    const widePng = buildSamplePng(800, 400);
    await page.getByTestId('page-design-file-input').setInputFiles({
      name: `wide-cover-${Date.now()}.png`,
      mimeType: 'image/png',
      buffer: widePng,
    });
    await expect(page.getByTestId('page-design-artwork-preview')).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId('page-design-fit-control')).toBeVisible();
    const uploadTelemetry = await page.evaluate(() => window.__quireAgent.getCraftTelemetry());
    expect(uploadTelemetry.lastToast).toMatch(/Registered/);

    // Default Fit page (contain): 800px across 148mm -> ~137 DPI.
    const dpiBadge = page.getByTestId('page-design-artwork-dpi');
    await expect(dpiBadge).toHaveText('137 DPI', { timeout: 15_000 });

    // Switch to Fill page (cover): 400px stretches across 210mm -> ~48 DPI, and X pan unlocks.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Fill page' }).click();
    await expect(dpiBadge).toHaveText('48 DPI', { timeout: 15_000 });
    await expect(page.getByTestId('page-design-reset-framing')).toBeVisible();

    // Rotate 90° clockwise: 400x800 portrait across 148mm -> ~68 DPI.
    await page.getByTestId('page-design-rotate-cw').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('90°');
    await expect(dpiBadge).toHaveText('68 DPI', { timeout: 15_000 });

    // Switch to Margins: 400x800 portrait is height-bound by body_h (~176mm) -> ~115 DPI.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Margins' }).click();
    await expect(dpiBadge).toHaveText('115 DPI', { timeout: 15_000 });

    // Audit layout while framing controls are open.
    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);

    // Reset framing returns to 0° and Contain (~137 DPI).
    await page.getByTestId('page-design-reset-framing').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('0°');
    await expect(dpiBadge).toHaveText('137 DPI', { timeout: 15_000 });
    await expect(page.getByTestId('page-design-reset-framing')).toBeHidden();

    // Apply Fill page + 90°, close dialog, and compile cleanly.
    await page.getByTestId('page-design-fit-control').getByRole('radio', { name: 'Fill page' }).click();
    await page.getByTestId('page-design-rotate-cw').click();
    await expect(page.getByTestId('page-design-rotation-value')).toHaveText('90°');
    await dialog.getByRole('button', { name: 'Close', exact: true }).click();
    await expect(dialog).toBeHidden();

    // Close Book Options if it re-opened, then compile.
    const bookOpt = page.getByTestId('typeset-craft-dialog');
    if (await bookOpt.isVisible()) {
      await bookOpt.getByRole('button', { name: 'Close Book Options' }).click();
      await expect(bookOpt).toBeHidden();
    }
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
  });

  test('Illustrations Studio rotates, aligns, zooms/pans, switches Plate fit, resets, and compiles', async ({
    page,
  }) => {
    await openStudio(page, { width: 1366, height: 768 });
    await page.getByTestId('welcome-tutorial-book').click();
    await expect(page.getByTestId('project-title')).toHaveText('The Little Gingerbread Man');
    await page.getByTestId('tour-exit').click();
    await expect(page.getByTestId('tour-bar')).toBeHidden();

    await page.getByTestId('ribbon-tab-edit').click();
    await page.getByTestId('ribbon-open-images').click();
    const dialog = page.getByTestId('images-dialog');
    await expect(dialog).toBeVisible();

    // Inline controls visible; X/Y pan sliders hidden until Scale > 100%.
    await expect(page.getByTestId('image-rotation-value')).toHaveText('0°');
    await expect(page.getByTestId('image-alignment-control')).toBeVisible();
    await expect(page.getByTestId('image-slider-offset-x')).toHaveCount(0);

    // Rotate 90° CW and align Left.
    await page.getByTestId('image-rotate-cw').click();
    await expect(page.getByTestId('image-rotation-value')).toHaveText('90°');
    await page.getByTestId('image-alignment-control').getByRole('radio', { name: 'Left' }).click();
    await expect(page.getByTestId('image-reset-defaults')).toBeVisible();

    // Zoom to 150% via the agent slider surface so X/Y pan controls reveal.
    const zoomRes = await page.evaluate(() =>
      window.__quireAgent.act({
        steps: [{ ref: 'Scale', action: 'setValue', args: [150] }],
      }),
    );
    expect(zoomRes.ok).toBe(true);
    await expect(page.getByTestId('image-slider-offset-x')).toBeVisible();
    await expect(page.getByTestId('image-slider-offset-y')).toBeVisible();

    // Switch to Plate -> Plate fit control appears (Margins / Fit page / Fill page).
    await page.getByTestId('image-placement-control').getByRole('radio', { name: 'Plate' }).click();
    await expect(page.getByTestId('image-plate-fit-control')).toBeVisible();
    await page.getByTestId('image-plate-fit-control').getByRole('radio', { name: 'Fill page' }).click();

    // X (+100%) and Y (-100%) thumbs must remain separated with no overlap.
    const extremeOffsets = await page.evaluate(() =>
      window.__quireAgent.act({
        steps: [
          { ref: 'X position', action: 'setValue', args: [100] },
          { ref: 'Y position', action: 'setValue', args: [-100] },
        ],
      }),
    );
    expect(extremeOffsets.ok).toBe(true);
    const xThumb = await page.getByTestId('image-slider-offset-x').boundingBox();
    const yThumb = await page.getByTestId('image-slider-offset-y').boundingBox();
    expect(xThumb && yThumb && xThumb.x + xThumb.width < yThumb.x).toBe(true);

    // Escape mid-drag cancels the pan and must not open the lightbox on mouseup.
    const livePreview = page.getByTestId('image-live-preview');
    const frameBox = await livePreview.evaluate((img) => {
      const r = img.parentElement!.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    await page.mouse.move(frameBox.x, frameBox.y);
    await page.mouse.down();
    await page.mouse.move(frameBox.x - 36, frameBox.y - 24, { steps: 4 });
    await page.keyboard.press('Escape');
    await page.mouse.up();
    await expect(dialog).toBeVisible();
    await expect(page.getByTestId('image-inspect-viewer')).toHaveCount(0);

    const audit = await page.evaluate(() => window.__quireAgent.auditLayout());
    expect(audit.clippedControls).toEqual([]);
    expect(audit.occludedControls).toEqual([]);
    expect(audit.contrastIssues).toEqual([]);

    // Compact viewport (760x700): scrolling controls keeps the live preview pinned in view.
    await page.setViewportSize({ width: 760, height: 700 });
    const bwSwitch = dialog.getByRole('switch', { name: 'B&W Grayscale' });
    await bwSwitch.scrollIntoViewIfNeeded();
    const previewBox = await page.getByTestId('image-page-preview').boundingBox();
    expect(previewBox && previewBox.y >= 0 && previewBox.height > 40).toBe(true);
    await page.setViewportSize({ width: 1366, height: 768 });

    // Hidden placement shows a single Hidden status badge (never "OK").
    await page.getByTestId('image-placement-control').getByRole('radio', { name: 'Hidden' }).click();
    await expect(page.getByTestId('image-stage-status-badge')).toHaveText('Hidden');

    // Reset restores defaults (0°, Inline, 100%, Reset hidden).
    await page.getByTestId('image-reset-defaults').click();
    await expect(page.getByTestId('image-rotation-value')).toHaveText('0°');
    await expect(page.getByTestId('image-alignment-control')).toBeVisible();
    await expect(page.getByTestId('image-reset-defaults')).toBeHidden();

    // Rotate once more, close, and compile cleanly.
    await page.getByTestId('image-rotate-ccw').click();
    await expect(page.getByTestId('image-rotation-value')).toHaveText('270°');
    await dialog.getByRole('button', { name: 'Close' }).click();
    await expect(dialog).toBeHidden();

    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-compile-book').click();
    const compiled = await page.evaluate(() => window.__quireAgent.waitForCompile(45_000));
    expect(compiled.compileState).toBe('ready');
  });
});
