import { describe, expect, it } from 'vitest';
import type { ImageDiagnostic } from '@/client/types';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  computeBoundaryRect,
  computeCropRect,
  computeLiveImageMetrics,
  cropPixelDimensions,
  focusedFigure,
  imageReadoutFlags,
  imageResetDefaults,
  isImageModified,
  occurrenceCaptionPatch,
  resizeCropFromHandle,
  type ImageSpecValues,
} from './illustrationsModel';

const sampleDiag: ImageDiagnostic = {
  role: 'illustration',
  asset_id: 'fig-1.png',
  mime: 'image/png',
  size_bytes: 120_000,
  width_px: 1200,
  height_px: 900,
  placement: 'inline',
  grayscale: false,
  contrast: 1,
  brightness: 0,
  width_percent: 85,
  cap_to_natural_size: true,
  rotation: 'deg0',
  alignment: 'center',
  plate_fit: 'margins',
  zoom: 1,
  offset_x: 0,
  offset_y: 0,
  effective_dpi: 240,
  effective_width_percent: 85,
  severity: 'ok',
  limits: {
    dpi_marks: [
      { dpi: 200, width_pct: 80, zoom: 1.5, severity_below: 'low', is_cap: false },
      { dpi: 150, width_pct: 100, zoom: 2.0, severity_below: 'critical', is_cap: true },
    ],
    column_width_mm: 116,
    width_pct_page_height: 100,
    width_pct_minimum: 9,
    min_width_mm: 10,
    held_by: 'none',
    visible_px: 1200,
  },
};

const defaultValues: ImageSpecValues = {
  placement: 'inline',
  grayscale: false,
  contrast: 1,
  brightness: 0,
  widthPercent: 85,
  capToNaturalSize: true,
  rotation: 'deg0',
  alignment: 'center',
  plateFit: 'margins',
  zoom: 1,
  offsetX: 0,
  offsetY: 0,
};

describe('illustrationsModel', () => {
  it('attributes a DPI limit only when it reduces the requested width', () => {
    const item = {
      ...sampleDiag,
      limits: {
        ...sampleDiag.limits!,
        dpi_marks: [{ dpi: 150, width_pct: 4, is_cap: true, severity_below: 'critical' as const }],
      },
    };
    for (const widthPercent of [5, 8, 9, 10, 70]) {
      const metrics = computeLiveImageMetrics(item, { ...defaultValues, widthPercent });
      expect(metrics.heldBy).toBe(widthPercent > 9 ? 'minimum_size' : 'none');
      expect(metrics.printedPct).toBe(Math.min(widthPercent, 9));
    }
  });

  it('uses the measured resolution between drags even when tick rounding crosses a threshold', () => {
    for (const placement of ['inline', 'full_page_plate'] as const) {
      for (const [dpi, severity] of [[149.9, 'critical'], [199.9, 'low'], [200, 'ok']] as const) {
        const item = { ...sampleDiag, placement, effective_dpi: dpi, severity, cap_to_natural_size: false };
        const settings = { ...defaultValues, placement, capToNaturalSize: false };
        const saved = computeLiveImageMetrics(item, settings);
        expect(saved).toMatchObject({ effectiveDpi: dpi, severity });
        const zoomed = computeLiveImageMetrics(item, { ...settings, zoom: 3 });
        expect(zoomed.effectiveDpi).toBeLessThan(dpi);
        expect(computeLiveImageMetrics(item, settings)).toEqual(saved);
      }
    }
  });

  it('does not use one book to estimate print size or DPI in another, even during drags', () => {
    const item: ImageDiagnostic = {
      ...sampleDiag,
      occurrence_key: '1:0',
      occurrences: [
        { occurrence_key: '1:0', node_id: 1, block_index: 0, node_title: 'First', severity: 'ok' },
        { occurrence_key: '2:0', node_id: 2, block_index: 0, node_title: 'Next' },
      ],
    };
    for (const placement of ['inline', 'full_page_plate'] as const) {
      for (const zoom of [1, 2]) {
        const values = { ...defaultValues, placement, zoom };
        expect(computeLiveImageMetrics(focusedFigure(item, '2:0'), values)).toMatchObject({
          effectiveDpi: null, printedMm: null, severity: null, capMark: null, marks: [], zCap: null,
        });
        expect(computeLiveImageMetrics(focusedFigure(item, '1:0'), values))
          .toEqual(computeLiveImageMetrics(item, values));
      }
    }
  });

  it('distinguishes valid vectors from failed raster and vector decodes, even while hidden', () => {
    const svg = { ...sampleDiag, mime: 'image/svg+xml', width_px: null, height_px: null };
    expect(imageReadoutFlags(svg)).toMatchObject({ isSvg: true, isUnreadable: false });
    for (const mime of ['image/svg+xml', 'image/png']) {
      for (const placement of ['inline', 'hidden'] as const) {
        expect(imageReadoutFlags({ ...svg, mime, placement, unreadable: true })).toMatchObject({
          isSvg: false,
          isHidden: placement === 'hidden',
          isUnreadable: true,
        });
      }
    }
  });

  it('computes crop frame and pixel dimensions from uniform zoom and offset', () => {
    const full = computeCropRect({
      placement: 'inline',
      plateFit: 'margins',
      rotation: 'deg0',
      srcW: 1200,
      srcH: 900,
      frameW: 200,
      frameH: 150,
      zoom: 1,
      offsetX: 0,
      offsetY: 0,
      minZoom: 1,
    });
    expect(full.left).toBeCloseTo(0, 5);
    expect(full.top).toBeCloseTo(0, 5);
    expect(full.width).toBeCloseTo(1, 5);
    expect(full.height).toBeCloseTo(1, 5);

    const zoomed = computeCropRect({
      placement: 'inline',
      plateFit: 'margins',
      rotation: 'deg0',
      srcW: 1200,
      srcH: 900,
      frameW: 200,
      frameH: 150,
      zoom: 2,
      offsetX: 0.5,
      offsetY: -0.5,
      minZoom: 1,
    });
    expect(zoomed.width).toBeCloseTo(0.5, 5);
    expect(zoomed.height).toBeCloseTo(0.5, 5);
    expect(zoomed.left).toBeGreaterThan(0.25);
    expect(zoomed.top).toBeLessThan(0.25);

    const dims = cropPixelDimensions(sampleDiag, 'deg0', zoomed);
    expect(dims).toEqual({ width: 600, height: 450 });
  });

  it('computes 150 DPI boundary rect and resizes crop handles within bounds', () => {
    const startCrop = computeCropRect({
      placement: 'inline',
      plateFit: 'margins',
      rotation: 'deg0',
      srcW: 1200,
      srcH: 900,
      frameW: 200,
      frameH: 150,
      zoom: 1,
      offsetX: 0,
      offsetY: 0,
      minZoom: 1,
    });
    const bound = computeBoundaryRect({
      zCap: 2.0,
      crop: startCrop,
      placement: 'inline',
      capToNaturalSize: true,
      zoomMin: 1,
      zoomMax: 4,
    });
    expect(bound).not.toBeNull();
    expect(bound!.width).toBeCloseTo(0.5, 5);

    const resized = resizeCropFromHandle({
      handle: 'se',
      startCrop,
      pointerNormX: 0.6,
      pointerNormY: 0.6,
      boxW: 200,
      boxH: 150,
      zCap: 2.0,
      zoomBounds: { min: 1, max: 4, default: 1 },
      offsetBounds: { min: -1, max: 1, default: 0 },
    });
    expect(resized.zoom).toBeGreaterThan(1);
    expect(resized.zoom).toBeLessThanOrEqual(4);
  });

  it('detects modified state against reset defaults', () => {
    const defaults = imageResetDefaults(TEST_CONTRACT_BOUNDS);
    expect(defaults.width_percent).toBe(TEST_CONTRACT_BOUNDS.image.width_percent.default);
    expect(isImageModified(sampleDiag, defaultValues, TEST_CONTRACT_BOUNDS)).toBe(false);
    expect(
      isImageModified(sampleDiag, { ...defaultValues, grayscale: true }, TEST_CONTRACT_BOUNDS),
    ).toBe(true);
    expect(
      isImageModified(sampleDiag, { ...defaultValues, widthPercent: 65 }, TEST_CONTRACT_BOUNDS),
    ).toBe(true);
  });

  it('patches one occurrence caption and spreads a legacy asset-wide override', () => {
    const occurrences = [
      { occurrence_key: 'a:1', node_id: 1, block_index: 1, node_title: 'One' },
      { occurrence_key: 'b:2', node_id: 2, block_index: 2, node_title: 'Two', caption_override: 'Kept' },
      { occurrence_key: 'c:3', node_id: 3, block_index: 3, node_title: 'Three' },
    ];
    expect(occurrenceCaptionPatch({ ...sampleDiag, occurrences }, 'a:1', 'New')).toEqual({
      occurrence_caption_overrides: { 'a:1': 'New' },
    });
    expect(
      occurrenceCaptionPatch({ ...sampleDiag, occurrences, caption_override: 'Old' }, 'a:1', null),
    ).toEqual({
      caption_override: null,
      occurrence_caption_overrides: { 'a:1': null, 'b:2': 'Kept', 'c:3': 'Old' },
    });
  });
});
