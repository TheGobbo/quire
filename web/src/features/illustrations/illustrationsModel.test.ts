import { describe, expect, it } from 'vitest';
import type { ImageDiagnostic } from '@/client/types';
import { imagePreviewLayout } from '@/features/panels/artworkFraming';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { DRAG_HIT_TARGET_PX } from '@/ui';
import {
  computeBoundaryRect,
  computeCropRect,
  computeLiveImageMetrics,
  cropFitSpan,
  cropHandleLayout,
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
  it('reserves three independent targets at either end of every compact crop', () => {
    const { zoom, offset_x: offset } = TEST_CONTRACT_BOUNDS.image;
    for (const hit of Object.values(DRAG_HIT_TARGET_PX)) {
      for (const side of [3 * hit, 3 * hit + 1, 4 * hit, 9 * hit]) {
        for (const ratio of [1 / 30000, 0.2, 1, 1.5]) {
          const span = cropFitSpan(side, hit, ratio, zoom.max);
          for (const pos of [offset.min, offset.default, offset.max]) {
            const length = Math.min(1, ratio / zoom.max);
            const start = (1 - length) * ((pos + 1) / 2);
            for (const horizontal of [true, false]) {
              const crop = {
                left: start, top: start, width: length, height: length, ratioX: ratio, ratioY: ratio,
                canMoveX: true, canMoveY: true, canResizeX: true, canResizeY: true,
              };
              const box = horizontal ? { w: span, h: 1 } : { w: 1, h: span };
              const layout = cropHandleLayout(crop, box, hit, { width: side, height: side });
              const centre = side / 2 + (start + length / 2 - 0.5) * span;
              const west = centre - length * span / 2 + layout.shift - layout.spread;
              const east = centre + length * span / 2 + layout.shift + layout.spread;
              expect(layout.visible(horizontal ? 'x' : 'y')).toBe(true);
              expect(west - hit / 2).toBeGreaterThanOrEqual(-1e-9);
              expect(east + hit / 2).toBeLessThanOrEqual(side + 1e-9);
              expect(west + hit / 2).toBeLessThan(centre);
              expect(east - hit / 2).toBeGreaterThan(centre);
              expect(east - west).toBeGreaterThanOrEqual(2 * hit - 1e-9);
            }
          }
        }
      }
    }
  });

  it('keeps the selected vector placement at its height ceiling without applying a raster DPI cap', () => {
    const layout = imagePreviewLayout(null);
    for (const limit of [0.01, 8.4, 35]) {
      const source: ImageDiagnostic = {
        ...sampleDiag, mime: 'image/svg+xml', width_px: null, height_px: null,
        effective_dpi: null, effective_width_percent: limit, severity: 'ok',
        limits: { ...sampleDiag.limits!, svg_viewport: [10, 120], held_by: 'page_height',
          width_pct_page_height: limit, width_pct_caption_toggle: limit / 2 },
      };
      for (const widthPercent of [TEST_CONTRACT_BOUNDS.image.width_percent.min, 85, 100]) {
        for (const text of ['', 'A caption']) {
          const height = text ? limit / 2 : limit;
          const metrics = computeLiveImageMetrics(source, { ...defaultValues, widthPercent }, 100, { text, layout });
          expect(metrics).toMatchObject({
            printedPct: Math.min(widthPercent, height), effectiveDpi: null, marks: [], capMark: null,
            heldBy: height < widthPercent ? 'page_height' : 'none',
          });
          expect(metrics.printedMm).toBeCloseTo(Math.min(widthPercent, height) * 1.16);
        }
      }
    }
  });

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

  it('classifies the displayed measurement during width and zoom drags on both sides of each threshold', () => {
    for (const placement of ['inline', 'full_page_plate'] as const) {
      for (const [raw, expected, severity] of [
        [148.91, 148.9, 'critical'], [149.94, 149.9, 'critical'], [149.96, 150, 'low'],
        [199.86, 199.9, 'low'], [199.96, 200, 'ok'], [200.2, 200.2, 'ok'],
      ] as const) {
        const zoom = 1.25;
        const widthPercent = raw < 149 ? 5 : 55;
        const marks = sampleDiag.limits!.dpi_marks.map((mark) => ({
          ...mark,
          width_pct: placement === 'inline' ? (widthPercent * raw * zoom) / mark.dpi : null,
          zoom: (zoom * raw) / mark.dpi,
        }));
        const item = {
          ...sampleDiag, placement, limits: { ...sampleDiag.limits!, dpi_marks: marks },
        };
        const draft = { ...defaultValues, placement, widthPercent, zoom, capToNaturalSize: false };
        expect(computeLiveImageMetrics(item, draft)).toMatchObject({ effectiveDpi: expected, severity });
      }
    }
  });

  it('does not carry old DPI marks across a pending rotation or frame change', () => {
    for (const change of [{ rotation: 'deg90' }, { placement: 'full_page_plate' }] as const) {
      expect(computeLiveImageMetrics(sampleDiag, { ...defaultValues, ...change }))
        .toMatchObject({ severity: null, effectiveDpi: null, marks: [], capMark: null });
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

  it('allows source cropping on the overfilled axis even for a near-fit plate', () => {
    const layout = imagePreviewLayout(null);
    for (const [width, height] of [[148, 210], [127.5, 219.75]]) {
      for (const [dx, dy] of [[0, 0], [0.001, 0], [0, 0.001]]) {
        const crop = computeCropRect({
          placement: 'full_page_plate', plateFit: 'cover', rotation: 'deg90',
          srcW: height + dy, srcH: width + dx, layout, plateFrame: { width, height },
          caption: null, zoom: 1, offsetX: 1, offsetY: 1, minZoom: 1,
        });
        expect([crop.canMoveX, crop.canMoveY]).toEqual([dx > 0, dy > 0]);
        expect(crop.left + crop.width).toBeCloseTo(1, 12);
        expect(crop.top + crop.height).toBeCloseTo(1, 12);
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
      layout: imagePreviewLayout(null), caption: null,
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
      layout: imagePreviewLayout(null), caption: null,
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
      layout: imagePreviewLayout(null), caption: null,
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

  it('anchors the opposite edge or corner through rotation and at the zoom limit', () => {
    const { zoom, offset_x: offset } = TEST_CONTRACT_BOUNDS.image;
    for (const rotation of ['deg0', 'deg90'] as const) {
      for (const srcW of [165, 30000]) {
        const frame = {
          placement: 'full_page_plate', plateFit: 'cover', rotation,
          srcW, srcH: srcW === 165 ? 120 : 1, layout: imagePreviewLayout(null), caption: null,
          zoom: zoom.min, offsetX: 0, offsetY: 0, minZoom: zoom.min,
        } as const;
        const startCrop = computeCropRect(frame);
        for (const handle of ['n', 'ne', 'e', 'se', 's', 'sw', 'w', 'nw'] as const) {
          const fixed = (crop: typeof startCrop) => [
            crop.left + crop.width * (handle.includes('w') ? 1 : handle.includes('e') ? 0 : 0.5),
            crop.top + crop.height * (handle.includes('n') ? 1 : handle.includes('s') ? 0 : 0.5),
          ];
          const [x, y] = fixed(startCrop);
          const resized = resizeCropFromHandle({
            handle, startCrop, pointerNormX: x, pointerNormY: y, boxW: 240, boxH: 180,
            zCap: 2, zoomBounds: zoom, offsetBounds: offset,
          });
          expect(resized).toMatchObject({ zoom: zoom.max, hitMax: true });
          const [afterX, afterY] = fixed(computeCropRect({ ...frame, ...resized }));
          // Offsets round to hundredths of half the available travel.
          expect(afterX).toBeCloseTo(x, 2);
          expect(afterY).toBeCloseTo(y, 2);
        }
      }
    }
  });

  it('snaps a narrow crop only on the moving axis', () => {
    for (const handle of ['n', 's', 'w', 'e'] as const) {
      const horizontal = handle === 'w' || handle === 'e';
      const drag = (span: number) => resizeCropFromHandle({
        handle, boxW: horizontal ? 300 : 5, boxH: horizontal ? 5 : 300,
        startCrop: computeCropRect({
          placement: 'inline', plateFit: 'margins', rotation: 'deg0',
          srcW: 300, srcH: 300, layout: imagePreviewLayout(null), caption: null,
          zoom: 1, offsetX: 0, offsetY: 0, minZoom: 1,
        }),
        pointerNormX: handle === 'w' ? 1 - span : span,
        pointerNormY: handle === 'n' ? 1 - span : span,
        zCap: 2,
        zoomBounds: TEST_CONTRACT_BOUNDS.image.zoom,
        offsetBounds: TEST_CONTRACT_BOUNDS.image.offset_x,
      }).zoom;
      expect(drag(0.8)).toBeCloseTo(1.25);
      expect(drag(0.51)).toBe(2);
    }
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
