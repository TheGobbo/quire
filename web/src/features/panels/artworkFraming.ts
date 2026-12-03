import type {
  ImagePlacement,
  ImageRotation,
  LayoutSpec,
  PageArtworkFit,
  PageArtworkFraming,
} from '@/client/types';

// mirrors crates/quire-core/src/model/layout.rs (PageArtworkFraming::default)
export const DEFAULT_PAGE_FRAMING: PageArtworkFraming = {
  fit: 'contain',
  rotation: 'deg0',
  zoom: 1,
  offset_x: 0,
  offset_y: 0,
};

// mirrors crates/quire-core/src/images.rs (compute_framed_geometry, estimate_caption_lines, plate_frame_mm_with_caption)
export const ARTWORK_MAX_ZOOM = 3;
export const ARTWORK_COVER_MIN_ZOOM = 1;
export const ARTWORK_OFFSET_MIN = -1;
export const ARTWORK_OFFSET_MAX = 1;
export const CAPTION_MM_PER_CHAR = 1.65;
export const CAPTION_MIN_CPL = 8;
export const CAPTION_FONT_PT = 8.5;
export const CAPTION_MIN_LEADING_GAP_PT = 1.5;
export const PLATE_MARGINS_NO_CAPTION_FILL = 0.94;
export const PLATE_MARGINS_BASELINE_RESERVE_FRAC = 0.14;
export const PLATE_MAX_RESERVE_FRAC = 0.55;
export const PLATE_MIN_HEIGHT_MM = 20;

const ROTATION_ORDER: readonly ImageRotation[] = ['deg0', 'deg90', 'deg180', 'deg270'];

export function rotationDegrees(rot: ImageRotation | undefined): number {
  switch (rot) {
    case 'deg90':
      return 90;
    case 'deg180':
      return 180;
    case 'deg270':
      return 270;
    default:
      return 0;
  }
}

export function stepRotation(rot: ImageRotation | undefined, delta: 1 | -1): ImageRotation {
  const idx = ROTATION_ORDER.indexOf(rot ?? 'deg0');
  const next = (idx + delta + ROTATION_ORDER.length) % ROTATION_ORDER.length;
  return ROTATION_ORDER[next];
}

/** How an image's tone settings show in a browser preview. */
export interface ImageTonePreview {
  /** CSS `filter` value for the preview `<img>`. */
  filter: string;
  /** Contrast or brightness is on: a CSS filter only approximates the printed raster levels. */
  approximate: boolean;
}

/** Past this distance from neutral the core reprocesses a raster's contrast or brightness. */
const TONE_LEVEL_EPSILON = 1e-3;

/**
 * The preview filter for an image's tone settings. An SVG prints with its own colors, so it
 * gets no filter.
 */
// mirrors crates/quire-core/src/images.rs (prepare_image_for_print)
export function imageTonePreview(image: {
  mime: string;
  grayscale: boolean;
  contrast: number;
  brightness: number;
}): ImageTonePreview {
  const levels =
    Math.abs(image.contrast - 1) > TONE_LEVEL_EPSILON ||
    Math.abs(image.brightness) > TONE_LEVEL_EPSILON;
  if (image.mime.toLowerCase() === 'image/svg+xml' || (!image.grayscale && !levels)) {
    return { filter: 'none', approximate: false };
  }
  const filters = [
    image.grayscale ? 'grayscale(1)' : '',
    levels ? `contrast(${image.contrast}) brightness(${1 + image.brightness})` : '',
  ];
  return { filter: filters.filter(Boolean).join(' '), approximate: levels };
}

export function isDefaultPageFraming(f: PageArtworkFraming | undefined): boolean {
  if (!f) return true;
  return (
    f.fit === 'contain' &&
    f.rotation === 'deg0' &&
    Math.abs(f.zoom - 1) < 1e-4 &&
    Math.abs(f.offset_x) < 1e-4 &&
    Math.abs(f.offset_y) < 1e-4
  );
}

/** Formats a `-1..=1` framing offset as a signed whole percent (`+25%`, `0%`, `-40%`). */
export function formatSignedPercent(value: number): string {
  const pct = Math.round(value * 100) || 0;
  return pct > 0 ? `+${pct}%` : `${pct}%`;
}

export interface PreviewFramePlacement {
  visW: number;
  visH: number;
  preW: number;
  preH: number;
  dx: number;
  dy: number;
  left: number;
  top: number;
  deg: number;
  panRangeX: number;
  panRangeY: number;
  canPanX: boolean;
  canPanY: boolean;
  canPan: boolean;
}

/**
 * CSS-pixel geometry for placing a rotated, zoomed, and focal-positioned image so dialog
 * previews match Typst output 1:1.
 */
// mirrors crates/quire-core/src/images.rs (compute_framed_geometry)
export function computePreviewPlacement(params: {
  srcW: number;
  srcH: number;
  frameW: number;
  frameH: number;
  fit: PageArtworkFit;
  rotation: ImageRotation;
  zoom: number;
  minZoom: number;
  offsetX: number;
  offsetY: number;
}): PreviewFramePlacement {
  const { frameW, frameH, fit, rotation, zoom, minZoom, offsetX, offsetY } = params;
  const safeW = Math.max(1e-3, params.srcW);
  const safeH = Math.max(1e-3, params.srcH);
  const swapped = rotation === 'deg90' || rotation === 'deg270';
  const rotW = swapped ? safeH : safeW;
  const rotH = swapped ? safeW : safeH;
  const aspect = rotH / rotW;

  let baseW: number;
  let baseH: number;
  let effZoom: number;
  if (fit === 'cover') {
    if (frameW * aspect >= frameH) {
      baseW = frameW;
      baseH = frameW * aspect;
    } else {
      baseW = frameH / aspect;
      baseH = frameH;
    }
    effZoom = Math.max(ARTWORK_COVER_MIN_ZOOM, Math.min(ARTWORK_MAX_ZOOM, zoom));
  } else {
    if (frameW * aspect <= frameH) {
      baseW = frameW;
      baseH = frameW * aspect;
    } else {
      baseW = frameH / aspect;
      baseH = frameH;
    }
    effZoom = Math.max(minZoom, Math.min(ARTWORK_MAX_ZOOM, zoom));
  }

  const visW = baseW * effZoom;
  const visH = baseH * effZoom;
  const preW = swapped ? visH : visW;
  const preH = swapped ? visW : visH;
  const clampedX = Math.max(ARTWORK_OFFSET_MIN, Math.min(ARTWORK_OFFSET_MAX, offsetX));
  const clampedY = Math.max(ARTWORK_OFFSET_MIN, Math.min(ARTWORK_OFFSET_MAX, offsetY));
  const panRangeX = frameW - visW;
  const panRangeY = frameH - visH;
  const dx = panRangeX * ((clampedX + 1) * 0.5);
  const dy = panRangeY * ((clampedY + 1) * 0.5);
  const cx = dx + visW * 0.5;
  const cy = dy + visH * 0.5;

  return {
    visW,
    visH,
    preW,
    preH,
    dx,
    dy,
    left: cx - preW * 0.5,
    top: cy - preH * 0.5,
    deg: rotationDegrees(rotation),
    panRangeX,
    panRangeY,
    canPanX: Math.abs(panRangeX) > 1,
    canPanY: Math.abs(panRangeY) > 1,
    canPan: Math.abs(panRangeX) > 1 || Math.abs(panRangeY) > 1,
  };
}

/**
 * Converts a pointer drag delta in preview pixels into new clamped `offset_x`/`offset_y` values
 * so dragging tracks the cursor 1:1 in both contain (small emblem) and cover/zoomed (panning) modes.
 */
export function applyDragDeltaToOffsets(params: {
  startOffsetX: number;
  startOffsetY: number;
  deltaPxX: number;
  deltaPxY: number;
  panRangeX: number;
  panRangeY: number;
}): { offsetX: number; offsetY: number } {
  const round2 = (v: number) => Math.round(Math.max(-1, Math.min(1, v)) * 100) / 100;
  const nextX =
    Math.abs(params.panRangeX) > 1
      ? round2(params.startOffsetX + (2 * params.deltaPxX) / params.panRangeX)
      : round2(params.startOffsetX);
  const nextY =
    Math.abs(params.panRangeY) > 1
      ? round2(params.startOffsetY + (2 * params.deltaPxY) / params.panRangeY)
      : round2(params.startOffsetY);
  return { offsetX: nextX, offsetY: nextY };
}

/**
 * Returns the CSS-pixel inset rect of the page's typographic margin box on a recto preview page
 * of `(pageW, pageH)` px, honoring LTR/RTL binding side.
 */
export function rectoMarginRectPx(
  pageW: number,
  pageH: number,
  layout: Pick<
    LayoutSpec,
    | 'trim_width_mm'
    | 'trim_height_mm'
    | 'margin_inner_mm'
    | 'margin_outer_mm'
    | 'margin_top_mm'
    | 'margin_bottom_mm'
    | 'page_direction'
  >,
): { left: number; top: number; width: number; height: number; bottom: number } {
  const trimW = Math.max(10, layout.trim_width_mm);
  const trimH = Math.max(10, layout.trim_height_mm);
  const leftMm = layout.page_direction === 'rtl' ? layout.margin_outer_mm : layout.margin_inner_mm;
  const rightMm = layout.page_direction === 'rtl' ? layout.margin_inner_mm : layout.margin_outer_mm;
  const left = (leftMm / trimW) * pageW;
  const right = (rightMm / trimW) * pageW;
  const top = (layout.margin_top_mm / trimH) * pageH;
  const bottom = (layout.margin_bottom_mm / trimH) * pageH;
  return {
    left,
    top,
    width: Math.max(12, pageW - left - right),
    height: Math.max(12, pageH - top - bottom),
    bottom,
  };
}

/**
 * Conservative line-count estimate so the live plate preview reserves the same caption height as
 * the compiled PDF.
 */
// mirrors crates/quire-core/src/images.rs (estimate_caption_lines)
export function estimateCaptionLines(caption: string, bodyWidthMm: number): number {
  const trimmed = caption.trim();
  if (!trimmed) return 0;
  const cpl = Math.max(CAPTION_MIN_CPL, Math.floor(bodyWidthMm / CAPTION_MM_PER_CHAR));
  let totalLines = 0;
  for (const rawLine of trimmed.split('\n')) {
    let lineLen = 0;
    let lines = 1;
    const words = rawLine.trim().split(/\s+/).filter(Boolean);
    for (const word of words) {
      const wlen = [...word].length;
      if (lineLen === 0) {
        lines += Math.floor(Math.max(0, wlen - 1) / cpl);
        lineLen = ((wlen - 1) % cpl) + 1;
      } else if (lineLen + 1 + wlen <= cpl) {
        lineLen += 1 + wlen;
      } else {
        lines += 1 + Math.floor(Math.max(0, wlen - 1) / cpl);
        lineLen = ((wlen - 1) % cpl) + 1;
      }
    }
    totalLines += lines;
  }
  return Math.max(1, totalLines);
}

/** Frame height in mm for `FullPagePlate` preview sizing. */
// mirrors crates/quire-core/src/images.rs (plate_frame_mm_with_caption)
export function plateFrameHeightMm(
  layout: Pick<
    LayoutSpec,
    | 'trim_width_mm'
    | 'trim_height_mm'
    | 'margin_inner_mm'
    | 'margin_outer_mm'
    | 'margin_top_mm'
    | 'margin_bottom_mm'
    | 'font_size_pt'
    | 'leading_pt'
  >,
  fit: PageArtworkFit,
  caption: string | null | undefined,
): number {
  const bodyW = Math.max(
    PLATE_MIN_HEIGHT_MM,
    layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm,
  );
  const bodyH = Math.max(
    PLATE_MIN_HEIGHT_MM,
    layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm,
  );
  const text = (caption ?? '').trim();
  if (!text) {
    return fit === 'margins' ? bodyH * PLATE_MARGINS_NO_CAPTION_FILL : layout.trim_height_mm;
  }
  const lines = estimateCaptionLines(text, bodyW);
  const leadingGapPt = Math.max(CAPTION_MIN_LEADING_GAP_PT, layout.leading_pt - layout.font_size_pt);
  const linePitchMm = ((CAPTION_FONT_PT + leadingGapPt) * 25.4) / 72;
  const textH = lines * linePitchMm;
  if (fit === 'margins') {
    const baselineReserve = bodyH * PLATE_MARGINS_BASELINE_RESERVE_FRAC;
    const needed = textH + 2.5 + 3.0;
    const maxReserve = bodyH * PLATE_MAX_RESERVE_FRAC;
    const reserve = Math.min(maxReserve, Math.max(baselineReserve, needed));
    return Math.max(PLATE_MIN_HEIGHT_MM, bodyH - reserve);
  }
  const baselineReserve = Math.max(24, layout.margin_bottom_mm + 14);
  const needed = layout.margin_bottom_mm + 2.5 + textH + 4.0;
  const maxReserve = layout.trim_height_mm * PLATE_MAX_RESERVE_FRAC;
  const reserve = Math.min(maxReserve, Math.max(baselineReserve, needed));
  return Math.max(PLATE_MIN_HEIGHT_MM, layout.trim_height_mm - reserve);
}

/** The layout fields the Images dialog page mockup reads. */
export type ImagePreviewLayout = Pick<
  LayoutSpec,
  | 'trim_width_mm'
  | 'trim_height_mm'
  | 'margin_inner_mm'
  | 'margin_outer_mm'
  | 'margin_top_mm'
  | 'margin_bottom_mm'
  | 'page_direction'
  | 'font_size_pt'
  | 'leading_pt'
>;

/** The active layout, or A5 defaults while no volume settings are loaded. */
// mirrors crates/quire-core/src/model/layout.rs (LayoutSpec::default)
export function imagePreviewLayout(
  layout: ImagePreviewLayout | null | undefined,
): ImagePreviewLayout {
  return {
    trim_width_mm: layout?.trim_width_mm ?? 148,
    trim_height_mm: layout?.trim_height_mm ?? 210,
    margin_inner_mm: layout?.margin_inner_mm ?? 18,
    margin_outer_mm: layout?.margin_outer_mm ?? 14,
    margin_top_mm: layout?.margin_top_mm ?? 16,
    margin_bottom_mm: layout?.margin_bottom_mm ?? 18,
    page_direction: layout?.page_direction ?? 'ltr',
    font_size_pt: layout?.font_size_pt ?? 10,
    leading_pt: layout?.leading_pt ?? 13.5,
  };
}

/** Trim size in PDF points, the unit the canvas fit-scale math works in. */
export function trimSizePt(
  layout: Pick<LayoutSpec, 'trim_width_mm' | 'trim_height_mm'>,
): { width: number; height: number } {
  return {
    width: (layout.trim_width_mm * 72) / 25.4,
    height: (layout.trim_height_mm * 72) / 25.4,
  };
}

/** Mock page size in CSS pixels at `scale` px per point; a 260 px wide page before the stage is measured. */
export function mockPageSizePx(
  scale: number,
  layout: Pick<LayoutSpec, 'trim_width_mm' | 'trim_height_mm'>,
): { mockW: number; mockH: number } {
  const pagePt = trimSizePt(layout);
  return {
    mockW: scale > 0 ? Math.round(pagePt.width * scale) : 260,
    mockH:
      scale > 0
        ? Math.round(pagePt.height * scale)
        : Math.round((260 * layout.trim_height_mm) / layout.trim_width_mm),
  };
}

/** Caption type in the mockup: 8.5 pt at the page scale, on the layout's leading gap. */
export function previewCaptionStyle(
  scale: number,
  layout: Pick<LayoutSpec, 'font_size_pt' | 'leading_pt'>,
): { fontSize: string; lineHeight: number } {
  return {
    fontSize: `${Math.max(1, 8.5 * scale).toFixed(2)}px`,
    lineHeight: (8.5 + Math.max(0, layout.leading_pt - layout.font_size_pt)) / 8.5,
  };
}

/**
 * The width an inline image shows at in the mockup, in percent of the text block. The core
 * reports the printed width after the natural-size cap and the height budget. While a width
 * slider drags, a capped image keeps that ceiling so the preview never grows past what prints.
 */
export function imageVisualWidthPercent(params: {
  placement: ImagePlacement;
  widthPercent: number;
  draftWidth: number | null;
  effectivePct: number | null;
  capToNaturalSize: boolean;
}): { capBinds: boolean; visualWidthPct: number } {
  const { placement, widthPercent, draftWidth, effectivePct, capToNaturalSize } = params;
  const capBinds = capToNaturalSize && effectivePct != null && effectivePct < widthPercent - 0.5;
  const visualWidthPct =
    placement === 'full_page_plate'
      ? 100
      : draftWidth !== null
        ? Math.max(
            12,
            capBinds && effectivePct != null ? Math.min(draftWidth, effectivePct) : draftWidth,
          )
        : Math.max(12, Math.min(100, effectivePct ?? widthPercent));
  return { capBinds, visualWidthPct };
}

export interface ImagePreviewFrame {
  frameW: number;
  frameH: number;
  placement: PreviewFramePlacement;
}

/**
 * The frame an image occupies on the mock page and the artwork's placement inside it. A plate
 * frames against the margin box or the trim, less the caption reserve. An inline or hidden image
 * frames at its own aspect inside the text block.
 */
export function computeImagePreviewFrame(params: {
  placement: ImagePlacement;
  layout: ImagePreviewLayout;
  mockW: number;
  mockH: number;
  marginRect: { width: number; height: number };
  srcW: number;
  srcH: number;
  visualWidthPct: number;
  /** The caption that prints, or null when none does. */
  caption: string | null;
  rotation: ImageRotation;
  plateFit: PageArtworkFit;
  zoom: number;
  offsetX: number;
  offsetY: number;
}): ImagePreviewFrame {
  const { layout, mockW, mockH, marginRect, srcW, srcH, caption, rotation, plateFit } = params;
  if (params.placement === 'full_page_plate') {
    const fW = plateFit === 'margins' ? marginRect.width : mockW;
    const frameHmm = plateFrameHeightMm(layout, plateFit, caption);
    const fH = mockH * (frameHmm / Math.max(1, layout.trim_height_mm));
    const frameW = Math.max(12, fW);
    const frameH = Math.max(12, fH);
    return {
      frameW,
      frameH,
      placement: computePreviewPlacement({
        srcW,
        srcH,
        frameW,
        frameH,
        fit: plateFit,
        rotation,
        zoom: params.zoom,
        minZoom: 1,
        offsetX: params.offsetX,
        offsetY: params.offsetY,
      }),
    };
  }
  const boxW = Math.max(12, marginRect.width * (params.visualWidthPct / 100));
  const swapped = rotation === 'deg90' || rotation === 'deg270';
  const aspect = swapped ? srcW / Math.max(1e-3, srcH) : srcH / Math.max(1e-3, srcW);
  const maxH = Math.max(24, marginRect.height * (caption !== null ? 0.74 : 0.82));
  const rawH = Math.min(boxW * aspect, maxH);
  const rawW = Math.min(rawH / Math.max(1e-6, aspect), boxW);
  const frameW = Math.max(8, rawW);
  const frameH = Math.max(8, rawH);
  return {
    frameW,
    frameH,
    placement: computePreviewPlacement({
      srcW,
      srcH,
      frameW,
      frameH,
      fit: 'contain',
      rotation,
      zoom: params.zoom,
      minZoom: 1,
      offsetX: params.offsetX,
      offsetY: params.offsetY,
    }),
  };
}
