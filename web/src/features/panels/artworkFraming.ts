import type {
  ImageRotation,
  LayoutSpec,
  PageArtworkFit,
  PageArtworkFraming,
} from '@/client/types';

export const DEFAULT_PAGE_FRAMING: PageArtworkFraming = {
  fit: 'contain',
  rotation: 'deg0',
  zoom: 1,
  offset_x: 0,
  offset_y: 0,
};

export const ROTATION_ORDER: readonly ImageRotation[] = ['deg0', 'deg90', 'deg180', 'deg270'];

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
 * Mirrors `quire_core::images::compute_framed_geometry` in CSS preview pixels so dialog previews
 * match Typst output 1:1.
 */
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
    effZoom = Math.max(1, Math.min(3, zoom));
  } else {
    if (frameW * aspect <= frameH) {
      baseW = frameW;
      baseH = frameW * aspect;
    } else {
      baseW = frameH / aspect;
      baseH = frameH;
    }
    effZoom = Math.max(minZoom, Math.min(3, zoom));
  }

  const visW = baseW * effZoom;
  const visH = baseH * effZoom;
  const preW = swapped ? visH : visW;
  const preH = swapped ? visW : visH;
  const clampedX = Math.max(-1, Math.min(1, offsetX));
  const clampedY = Math.max(-1, Math.min(1, offsetY));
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
 * Mirrors `quire_core::images::estimate_caption_lines` so the live plate preview reserves the
 * same caption height as the compiled PDF.
 */
export function estimateCaptionLines(caption: string, bodyWidthMm: number): number {
  const trimmed = caption.trim();
  if (!trimmed) return 0;
  const cpl = Math.max(8, Math.floor(bodyWidthMm / 1.65));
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

/**
 * Mirrors `quire_core::images::plate_frame_mm_with_caption` for `FullPagePlate` preview sizing.
 */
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
  const bodyW = Math.max(20, layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm);
  const bodyH = Math.max(20, layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm);
  const text = (caption ?? '').trim();
  if (!text) {
    return fit === 'margins' ? bodyH * 0.94 : layout.trim_height_mm;
  }
  const lines = estimateCaptionLines(text, bodyW);
  const leadingGapPt = Math.max(1.5, layout.leading_pt - layout.font_size_pt);
  const linePitchMm = ((8.5 + leadingGapPt) * 25.4) / 72;
  const textH = lines * linePitchMm;
  if (fit === 'margins') {
    const baselineReserve = bodyH * 0.14;
    const needed = textH + 2.5 + 3.0;
    const maxReserve = bodyH * 0.55;
    const reserve = Math.min(maxReserve, Math.max(baselineReserve, needed));
    return Math.max(20, bodyH - reserve);
  }
  const baselineReserve = Math.max(24, layout.margin_bottom_mm + 14);
  const needed = layout.margin_bottom_mm + 2.5 + textH + 4.0;
  const maxReserve = layout.trim_height_mm * 0.55;
  const reserve = Math.min(maxReserve, Math.max(baselineReserve, needed));
  return Math.max(20, layout.trim_height_mm - reserve);
}
