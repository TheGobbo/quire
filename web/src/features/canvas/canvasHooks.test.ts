import { describe, expect, it } from 'vitest';
import {
  classifySwipeTurn,
  fitScale,
  SINGLE_PAGE_MAX_STAGE_WIDTH,
  STAGE_PAD,
  STAGE_PAD_COMPACT,
  stepZoomIn,
  stepZoomOut,
  ZOOM_STEPS,
} from './canvasHooks';

describe('stepZoomIn / stepZoomOut', () => {
  it('walks strictly monotonically across every step even when rounded fitScale drifts', () => {
    // Reproduces the 1024x768 A5 spread case where `fitScale` rounds to 1% and `scale / baseScale`
    // lands slightly above a step (e.g. 1.506 for step 1.5), which previously trapped zoomOut.
    const stage = { width: 780, height: 590 };
    const spreadPt = { width: 840, height: 595 };
    const base = fitScale(stage, spreadPt, STAGE_PAD, 1, 'spread');
    expect(base).toBeGreaterThan(0);

    let zoom = 1;
    const walkedUp: number[] = [];
    for (let i = 0; i < ZOOM_STEPS.length; i += 1) {
      const measured = fitScale(stage, spreadPt, STAGE_PAD, zoom, 'stepped') / base;
      const next = stepZoomIn('stepped', zoom, measured);
      if (zoom < ZOOM_STEPS[ZOOM_STEPS.length - 1]) {
        expect(next).toBeGreaterThan(zoom);
      }
      walkedUp.push(next);
      zoom = next;
    }
    expect(zoom).toBe(ZOOM_STEPS[ZOOM_STEPS.length - 1]);
    expect(walkedUp[0]).toBe(1.25);

    for (let i = 0; i < ZOOM_STEPS.length; i += 1) {
      const measured = fitScale(stage, spreadPt, STAGE_PAD, zoom, 'stepped') / base;
      const next = stepZoomOut('stepped', zoom, measured);
      if (zoom > ZOOM_STEPS[0]) {
        expect(next).toBeLessThan(zoom);
      }
      zoom = next;
    }
    expect(zoom).toBe(ZOOM_STEPS[0]);
  });

  it('steps cleanly away from a width-fit ratio without snapping onto the same zoom', () => {
    expect(stepZoomOut('width', 1, 1.506)).toBe(1.25);
    expect(stepZoomIn('width', 1, 1.494)).toBe(2);
    expect(stepZoomOut('width', 1, 1.85)).toBe(1.5);
    expect(stepZoomIn('width', 1, 1.85)).toBe(2);
  });
});

describe('classifySwipeTurn', () => {
  it('maps horizontal swipes cleanly in LTR and RTL while rejecting vertical or short gestures', () => {
    expect(classifySwipeTurn(-72, 10, 180, 'ltr')).toBe('next');
    expect(classifySwipeTurn(72, -12, 180, 'ltr')).toBe('prev');
    expect(classifySwipeTurn(-72, 10, 180, 'rtl')).toBe('prev');
    expect(classifySwipeTurn(72, -12, 180, 'rtl')).toBe('next');

    // Too short, too vertical, or too slow
    expect(classifySwipeTurn(-30, 0, 120, 'ltr')).toBeNull();
    expect(classifySwipeTurn(-60, 50, 180, 'ltr')).toBeNull();
    expect(classifySwipeTurn(-90, 5, 950, 'ltr')).toBeNull();
  });

  it('keeps fit-mode sheet scales within the stage width across phone widths and leaves 760px desktop in 2-up', () => {
    const a4Landscape = { width: 841.89, height: 595.28 };
    for (const width of [360, 375, 390, 393, 412, 414, 430]) {
      const stage = { width, height: 620 };
      const scale = fitScale(stage, a4Landscape, STAGE_PAD, 1, 'spread');
      expect(Math.floor(a4Landscape.width * scale) + STAGE_PAD.inline * 2).toBeLessThanOrEqual(width);
    }
    // 760px desktop with 261px docked left pane leaves 499px stage width, which stays 2-up.
    expect(SINGLE_PAGE_MAX_STAGE_WIDTH).toBeLessThan(499);
    expect(SINGLE_PAGE_MAX_STAGE_WIDTH).toBeGreaterThanOrEqual(430);
  });

  it('never overflows floored stage bounds in 1-up or 2-up fit mode across odd, even, and fractional sizes', () => {
    const pages = [
      { width: 297.64, height: 420.94 }, // A6 / Quarto on A4
      { width: 419.53, height: 595.28 }, // A5 / Folio on A4
      { width: 396, height: 612 },       // Half Letter
    ];
    for (const page of pages) {
      for (const rawW of [320.4, 359.7, 360.2, 480.6, 501.3, 761.8, 1024.5]) {
        for (const rawH of [497.6, 498.0, 540.9, 667.4, 768.2]) {
          const stage = { width: Math.floor(rawW), height: Math.floor(rawH) };
          const single = stage.width <= SINGLE_PAGE_MAX_STAGE_WIDTH;
          const pad = single ? STAGE_PAD_COMPACT : STAGE_PAD;
          const content = { width: single ? page.width : page.width * 2, height: page.height };
          const scale = fitScale(stage, content, pad, 1, 'spread');
          const pw = Math.floor(page.width * scale);
          const ph = Math.floor(page.height * scale);
          const totalW = (single ? pw : pw * 2) + pad.inline * 2;
          const totalH = ph + pad.top + pad.bottom;
          expect(totalW, `${rawW}x${rawH}`).toBeLessThanOrEqual(rawW);
          expect(totalH, `${rawW}x${rawH}`).toBeLessThanOrEqual(rawH);
        }
      }
    }
  });
});
