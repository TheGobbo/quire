import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  applyDragDeltaToOffsets,
  ARTWORK_COVER_MIN_ZOOM,
  ARTWORK_MAX_ZOOM,
  ARTWORK_OFFSET_MAX,
  ARTWORK_OFFSET_MIN,
  CAPTION_FONT_PT,
  CAPTION_MIN_CPL,
  CAPTION_MIN_LEADING_GAP_PT,
  CAPTION_MM_PER_CHAR,
  computeImagePreviewFrame,
  computePreviewPlacement,
  DEFAULT_PAGE_FRAMING,
  estimateCaptionLines,
  imagePreviewLayout,
  imageTonePreview,
  PLATE_MARGINS_BASELINE_RESERVE_FRAC,
  PLATE_MARGINS_NO_CAPTION_FILL,
  PLATE_MAX_RESERVE_FRAC,
  PLATE_MIN_HEIGHT_MM,
  plateFrameMm,
  rectoMarginRectPx,
  stepRotation,
  svgAspectError,
} from './artworkFraming';

describe('artworkFraming', () => {
  it('preserves the printed scale of small pictures and page-height-limited strips at every zoom', () => {
    const layout = imagePreviewLayout(null);
    for (const scale of [0.2, 0.65, 1, 4]) {
      const mockW = layout.trim_width_mm * scale;
      const mockH = layout.trim_height_mm * scale;
      const marginRect = rectoMarginRectPx(mockW, mockH, layout);
      for (const rotation of ['deg0', 'deg90'] as const) {
        for (const [w, h, pct] of [[40, 34, 5], [24, 925, 3.23], [1700, 3, 5]]) {
          const frame = computeImagePreviewFrame({
            placement: 'inline', layout, mockW, mockH, marginRect,
            srcW: rotation === 'deg0' ? w : h, srcH: rotation === 'deg0' ? h : w,
            visualWidthPct: pct, caption: null, rotation, plateFit: 'margins',
            zoom: 1, offsetX: 0, offsetY: 0,
          });
          const body = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
          const expectedW = body * pct / 100;
          expect(frame.frameW / scale).toBeCloseTo(expectedW, 6);
          expect(frame.frameH / scale).toBeCloseTo(expectedW * h / w, 6);
          expect(frame.placement.visW).toBeCloseTo(frame.frameW, 6);
          expect(frame.placement.visH).toBeCloseTo(frame.frameH, 6);
        }
      }
    }
  });

  it('keeps axis travel independent of display scale, including fractions of a pixel', () => {
    for (const scale of [0.2, 0.65, 1, 1.8, 4]) {
      for (const rotation of ['deg0', 'deg90', 'deg180', 'deg270'] as const) {
        const swap = rotation === 'deg90' || rotation === 'deg270';
        for (const fit of ['contain', 'margins', 'cover'] as const) {
          for (const [w, h] of [[148, 210], [147.999, 210], [148, 209.999]]) {
            const p = computePreviewPlacement({
              srcW: swap ? h : w, srcH: swap ? w : h,
              frameW: 148 * scale, frameH: 210 * scale,
              fit, rotation, zoom: 1, minZoom: 1, offsetX: 0, offsetY: 0,
            });
            const x = fit === 'cover' ? h < 210 : w < 148;
            const y = fit === 'cover' ? w < 148 : h < 210;
            expect([p.canPanX, p.canPanY, p.canPan]).toEqual([x, y, x || y]);
            const drag = applyDragDeltaToOffsets({
              startOffsetX: 0, startOffsetY: 0, deltaPxX: 1, deltaPxY: 1,
              panRangeX: p.panRangeX, panRangeY: p.panRangeY,
            });
            const end = fit === 'cover' ? -1 : 1;
            expect(drag).toEqual({ offsetX: x ? end : 0, offsetY: y ? end : 0 });
          }
        }
      }
    }
  });

  it('ignores only the precision lost by proportional SVG sides at the typesetter boundary', () => {
    for (const scale of [0.2, 1.8, 4]) {
      for (const ratio of [0.1, 1, 1.0025, 5.7]) {
        const viewport = [Math.fround(148 * ratio), Math.fround(210 * ratio)] as const;
        for (const fit of ['contain', 'cover'] as const) {
          const placement = (size: readonly [number, number]) => computePreviewPlacement({
            srcW: size[0], srcH: size[1], aspectError: svgAspectError(size),
            frameW: 148 * scale, frameH: 210 * scale,
            fit, rotation: 'deg0', zoom: 1, minZoom: 1, offsetX: 0, offsetY: 0,
          });
          expect(placement(viewport).canPan).toBe(false);
          // The next representable f32 width above 148 is already a real change.
          const wider = placement([148 + 2 ** -16, 210]);
          expect([wider.canPanX, wider.canPanY]).toEqual([fit === 'cover', fit === 'contain']);
        }
      }
    }
  });

  it('leaves offsets untouched on axes with no travel or no movement', () => {
    const start = { startOffsetX: 0.127, startOffsetY: -0.344 };
    for (const range of [0, -0.25, 4]) {
      const drag = applyDragDeltaToOffsets({
        ...start, deltaPxX: 0, deltaPxY: 1, panRangeX: range, panRangeY: 0,
      });
      expect(drag).toEqual({ offsetX: start.startOffsetX, offsetY: start.startOffsetY });
    }
  });

  it('steps clockwise and counter-clockwise through quarter turns', () => {
    expect(stepRotation('deg0', 1)).toBe('deg90');
    expect(stepRotation('deg90', 1)).toBe('deg180');
    expect(stepRotation('deg270', 1)).toBe('deg0');
    expect(stepRotation('deg0', -1)).toBe('deg270');
  });

  it('keeps cover placement gapless across all offsets and swaps dimensions on 90deg rotation', () => {
    const cover0 = computePreviewPlacement({
      srcW: 1200,
      srcH: 600,
      frameW: 148,
      frameH: 210,
      fit: 'cover',
      rotation: 'deg0',
      zoom: 0.5,
      minZoom: 0.25,
      offsetX: -1,
      offsetY: 0,
    });
    expect(cover0.visH).toBeCloseTo(210, 4);
    expect(cover0.visW).toBeCloseTo(420, 4);
    expect(cover0.dx).toBeCloseTo(0, 4);
    expect(cover0.canPanX).toBe(true);
    expect(cover0.canPanY).toBe(false);

    const cover90 = computePreviewPlacement({
      srcW: 1200,
      srcH: 600,
      frameW: 148,
      frameH: 210,
      fit: 'cover',
      rotation: 'deg90',
      zoom: 1,
      minZoom: 0.25,
      offsetX: 0,
      offsetY: 1,
    });
    expect(cover90.visW).toBeCloseTo(148, 4);
    expect(cover90.visH).toBeCloseTo(296, 4);
    expect(cover90.preW).toBeCloseTo(296, 4);
    expect(cover90.preH).toBeCloseTo(148, 4);
    expect(cover90.dy).toBeCloseTo(148 - 296 + (210 - 148), 4);
    expect(cover90.canPanY).toBe(true);
  });

  it('tracks pointer drags 1:1 for both oversized cover crops and undersized emblems', () => {
    // Cover overflow: panRangeX = 148 - 420 = -272; dragging right by +68px moves offset_x toward -1.
    const coverDrag = applyDragDeltaToOffsets({
      startOffsetX: 0,
      startOffsetY: 0,
      deltaPxX: 68,
      deltaPxY: 0,
      panRangeX: -272,
      panRangeY: 0,
    });
    expect(coverDrag.offsetX).toBeCloseTo(-0.5, 2);

    // Undersized emblem: panRangeX = 148 - 74 = +74; dragging right by +18.5px moves offset_x toward +1.
    const smallDrag = applyDragDeltaToOffsets({
      startOffsetX: 0,
      startOffsetY: 0,
      deltaPxX: 18.5,
      deltaPxY: 0,
      panRangeX: 74,
      panRangeY: 136,
    });
    expect(smallDrag.offsetX).toBeCloseTo(0.5, 2);
  });

  it('computes LTR and RTL recto margin rectangles accurately', () => {
    const ltr = rectoMarginRectPx(148, 210, {
      trim_width_mm: 148,
      trim_height_mm: 210,
      margin_inner_mm: 20,
      margin_outer_mm: 12,
      margin_top_mm: 16,
      margin_bottom_mm: 18,
      page_direction: 'ltr',
    });
    expect(ltr.left).toBeCloseTo(20, 4);
    expect(ltr.width).toBeCloseTo(116, 4);

    const rtl = rectoMarginRectPx(148, 210, {
      trim_width_mm: 148,
      trim_height_mm: 210,
      margin_inner_mm: 20,
      margin_outer_mm: 12,
      margin_top_mm: 16,
      margin_bottom_mm: 18,
      page_direction: 'rtl',
    });
    expect(rtl.left).toBeCloseTo(12, 4);
    expect(rtl.width).toBeCloseTo(116, 4);
  });

  it('expands plate caption reserve on small trims while keeping short captions at baseline', () => {
    const a5 = {
      trim_width_mm: 148,
      trim_height_mm: 210,
      margin_inner_mm: 18,
      margin_outer_mm: 14,
      margin_top_mm: 16,
      margin_bottom_mm: 18,
      font_size_pt: 10.5,
      leading_pt: 14.5,
    };
    expect(estimateCaptionLines('Short legend.', 116)).toBe(1);
    expect(plateFrameMm(a5, 'cover', 'Short legend.').height).toBeCloseTo(178, 3);
    expect(plateFrameMm(a5, 'margins', 'Short legend.').height).toBeCloseTo(176 * 0.86, 3);

    const a6 = {
      trim_width_mm: 105,
      trim_height_mm: 148,
      margin_inner_mm: 16,
      margin_outer_mm: 12,
      margin_top_mm: 14,
      margin_bottom_mm: 16,
      font_size_pt: 10.5,
      leading_pt: 14.5,
    };
    const longCap =
      'Descriptive archival plate legend explaining provenance, binding craft, and woodblock details. '.repeat(
        6,
      );
    const hCover = plateFrameMm(a6, 'cover', longCap).height;
    expect(hCover).toBeLessThan(95);
    expect(hCover).toBeGreaterThanOrEqual(148 * 0.45 - 0.1);
  });

  it('previews raster tone with CSS filters and marks contrast or brightness as approximate', () => {
    const png = { mime: 'image/png', grayscale: false, contrast: 1, brightness: 0 };
    expect(imageTonePreview(png)).toEqual({ filter: 'none', approximate: false });
    expect(imageTonePreview({ ...png, grayscale: true })).toEqual({
      filter: 'grayscale(1)',
      approximate: false,
    });
    expect(imageTonePreview({ ...png, contrast: 1.2 })).toEqual({
      filter: 'contrast(1.2) brightness(1)',
      approximate: true,
    });
    expect(imageTonePreview({ ...png, grayscale: true, brightness: -0.25 })).toEqual({
      filter: 'grayscale(1) contrast(1) brightness(0.75)',
      approximate: true,
    });
    expect(imageTonePreview({ ...png, contrast: 1.0005, brightness: 0.0005 }).approximate).toBe(false);
  });

  it('leaves SVG previews unfiltered, as the core prints them untouched', () => {
    for (const mime of ['image/svg+xml', 'IMAGE/SVG+XML']) {
      expect(imageTonePreview({ mime, grayscale: true, contrast: 2, brightness: 0.4 })).toEqual({
        filter: 'none',
        approximate: false,
      });
    }

    // Parity with the rule this mirrors: the core skips SVG and uses the same thresholds.
    const rust = readFileSync(
      path.resolve(
        path.dirname(fileURLToPath(import.meta.url)),
        '../../../../crates/quire-core/src/images.rs',
      ),
      'utf8',
    );
    const prepare = rust.slice(rust.indexOf('pub fn prepare_image_for_print'));
    expect(prepare).toContain(
      'spec.grayscale || (spec.contrast - 1.0).abs() > 1e-3 || spec.brightness.abs() > 1e-3',
    );
    expect(prepare).toContain(
      'if !needs_processing || asset.mime.eq_ignore_ascii_case("image/svg+xml") {',
    );
  });

  it('keeps framing, caption, plate, and fallback layout constants aligned with quire-core', () => {
    const repoRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../..');
    const imagesRust = readFileSync(path.join(repoRoot, 'crates/quire-core/src/images.rs'), 'utf8');
    const layoutRust = readFileSync(
      path.join(repoRoot, 'crates/quire-core/src/model/layout.rs'),
      'utf8',
    );

    const framedFn = imagesRust.slice(
      imagesRust.indexOf('pub fn compute_framed_geometry'),
      imagesRust.indexOf('pub fn page_artwork_frame_mm'),
    );
    expect(framedFn).toContain(
      `zoom.clamp(${ARTWORK_COVER_MIN_ZOOM}.0, ${ARTWORK_MAX_ZOOM}.0)`,
    );
    expect(framedFn).toContain(`zoom.clamp(min_zoom, ${ARTWORK_MAX_ZOOM}.0)`);
    expect(framedFn).toContain(
      `offset_x.clamp(${ARTWORK_OFFSET_MIN}.0, ${ARTWORK_OFFSET_MAX}.0)`,
    );
    expect(framedFn).toContain(
      `offset_y.clamp(${ARTWORK_OFFSET_MIN}.0, ${ARTWORK_OFFSET_MAX}.0)`,
    );

    const captionFn = imagesRust.slice(
      imagesRust.indexOf('pub fn estimate_caption_lines'),
      imagesRust.indexOf('pub fn plate_frame_mm_with_caption'),
    );
    expect(captionFn).toContain(`(body_w_mm / ${CAPTION_MM_PER_CHAR}).floor().max(${CAPTION_MIN_CPL}.0)`);
    expect(captionFn).toContain(`max(${CAPTION_MIN_LEADING_GAP_PT})`);
    expect(captionFn).toContain(`(${CAPTION_FONT_PT} + leading_gap_pt)`);

    const plateStart = imagesRust.indexOf('pub fn plate_frame_mm_with_caption');
    const plateEnd = imagesRust.indexOf('pub fn compute_effective_dpi(');
    expect(plateStart).toBeGreaterThan(-1);
    expect(plateEnd).toBeGreaterThan(plateStart);
    const plateFn = imagesRust.slice(plateStart, plateEnd);
    expect(plateFn).toContain(`body_h * ${PLATE_MARGINS_NO_CAPTION_FILL}`);
    expect(plateFn).toContain(`body_h * ${PLATE_MARGINS_BASELINE_RESERVE_FRAC}`);
    expect(plateFn).toContain(`body_h * ${PLATE_MAX_RESERVE_FRAC}`);
    expect(plateFn).toContain(`trim_height_mm * ${PLATE_MAX_RESERVE_FRAC}`);
    expect(plateFn).toContain(`.max(${PLATE_MIN_HEIGHT_MM}.0)`);

    const framingDefault = layoutRust.slice(
      layoutRust.indexOf('impl Default for PageArtworkFraming'),
      layoutRust.indexOf('pub struct PageArtworkFramingPatch'),
    );
    expect(framingDefault).toContain('fit: PageArtworkFit::Contain');
    expect(framingDefault).toContain('rotation: ImageRotation::Deg0');
    expect(framingDefault).toContain(`zoom: ${DEFAULT_PAGE_FRAMING.zoom}.0`);
    expect(framingDefault).toContain(`offset_x: ${DEFAULT_PAGE_FRAMING.offset_x}.0`);
    expect(framingDefault).toContain(`offset_y: ${DEFAULT_PAGE_FRAMING.offset_y}.0`);

    // LayoutSpec::default() takes each value from a bounds.rs constant; the fallback must match it.
    const fallback = imagePreviewLayout(null);
    const boundsRust = readFileSync(
      path.join(repoRoot, 'crates/quire-core/src/model/bounds.rs'),
      'utf8',
    );
    const layoutDefault = layoutRust.slice(layoutRust.indexOf('impl Default for LayoutSpec'));
    const defaults: Array<[keyof typeof fallback, string]> = [
      ['trim_width_mm', 'TRIM_WIDTH_DEFAULT_MM'],
      ['trim_height_mm', 'TRIM_HEIGHT_DEFAULT_MM'],
      ['margin_inner_mm', 'MARGIN_INNER_DEFAULT_MM'],
      ['margin_outer_mm', 'MARGIN_OUTER_DEFAULT_MM'],
      ['margin_top_mm', 'MARGIN_TOP_DEFAULT_MM'],
      ['margin_bottom_mm', 'MARGIN_BOTTOM_DEFAULT_MM'],
      ['font_size_pt', 'FONT_SIZE_DEFAULT_PT'],
      ['leading_pt', 'LEADING_DEFAULT_PT'],
    ];
    for (const [field, constName] of defaults) {
      expect(layoutDefault).toContain(`${field}: ${constName},`);
      const m = new RegExp(`pub const ${constName}: f64 = ([0-9.]+);`).exec(boundsRust);
      expect(m, `bounds.rs missing ${constName}`).not.toBeNull();
      expect(fallback[field], field).toBe(Number(m![1]));
    }
  });
});
