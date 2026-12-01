import { describe, expect, it } from 'vitest';
import { fitScale, STAGE_PAD, stepZoomIn, stepZoomOut, ZOOM_STEPS } from './canvasHooks';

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
