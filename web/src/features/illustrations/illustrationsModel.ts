import type {
  ContractBounds,
  DpiSeverity,
  ImageAlignment,
  ImageBounds,
  ImageDiagnostic,
  ImageDpiMark,
  ImageHeldBy,
  ImagePlacement,
  ImageRotation,
  ImageSpecPatch,
  PageArtworkFit,
} from '@/client/types';
import { computePreviewPlacement, type ImagePreviewLayout, panRange, plateFrameMm } from '@/features/panels/artworkFraming';

export type ImageStageView = 'image' | 'page';

export type ImagePreviewLink =
  | 'placement'
  | 'align'
  | 'fit'
  | 'width'
  | 'caption'
  | 'cap'
  | 'crop'
  | 'rotation'
  | 'tone';

export const IMAGE_PREVIEW_LINKS = {
  placement: { selector: '[data-testid="image-placement-control"]' },
  align: { selector: '[data-testid="image-alignment-control"]' },
  fit: { selector: '[data-testid="image-plate-fit-control"]' },
  width: { selector: '[data-testid="image-slider-width"] input' },
  caption: { selector: null }, // The preview belongs to one of several caption inputs.
  cap: { selector: '[data-testid="image-cap-natural-switch"]' },
  crop: { selector: '[data-testid="image-crop-frame"]' },
  rotation: { selector: '[data-testid="image-rotate-cw"]' },
  tone: { selector: '[data-testid="image-slider-contrast"]' },
} satisfies Record<ImagePreviewLink, { selector: string | null }>;

/** The section (named after its stage view) that owns the control a stage part stands for. */
export function sectionForImageLink(link: ImagePreviewLink): ImageStageView {
  switch (link) {
    case 'placement':
    case 'align':
    case 'fit':
    case 'width':
    case 'cap':
    case 'caption':
      return 'page';
    case 'crop':
    case 'rotation':
    case 'tone':
      return 'image';
  }
}

export interface ImageSpecValues {
  placement: ImagePlacement;
  widthPercent: number;
  capToNaturalSize: boolean;
  grayscale: boolean;
  contrast: number;
  brightness: number;
  rotation: ImageRotation;
  alignment: ImageAlignment;
  plateFit: PageArtworkFit;
  zoom: number;
  offsetX: number;
  offsetY: number;
}

/** Uncommitted slider and crop values, keyed like `ImageSpecPatch`, shown until the patch lands. */
export interface ImageDrafts {
  width_percent?: number;
  contrast?: number;
  brightness?: number;
  zoom?: number;
  offset_x?: number;
  offset_y?: number;
}

export interface LiveImageMetrics {
  marks: ImageDpiMark[];
  capMark: ImageDpiMark | null;
  highestMark: ImageDpiMark | null;
  askedPct: number;
  printedPct: number;
  printedMm: number | null;
  pageHeightPct: number | null;
  plateFrame?: { width: number; height: number };
  minWidthMm: number | null;
  heldBy: ImageHeldBy;
  effectiveDpi: number | null;
  severity: DpiSeverity | null;
  zCap: number | null;
}

/** A nonzero print size must never read as zero at the displayed precision. */
export function printDimension(value: number, format: (n: number, digits: number) => string) {
  return value > 0 && value < 0.1 ? `<${format(0.1, 1)}` : format(value, 1);
}

export function widthReadout(metrics: LiveImageMetrics, format: (n: number, digits: number) => string) {
  const requested = printDimension(metrics.askedPct, format);
  const printed = printDimension(metrics.printedPct, format);
  return metrics.heldBy !== 'none' && requested !== printed ? `${requested}% → ${printed}%` : `${requested}%`;
}

export function cropDefaults(bounds: ImageBounds) {
  return {
    zoom: bounds.zoom.default,
    offset_x: bounds.offset_x.default,
    offset_y: bounds.offset_y.default,
  };
}

export function isCropModified(values: ImageSpecValues, bounds: ImageBounds) {
  const defaults = cropDefaults(bounds);
  return values.zoom !== defaults.zoom || values.offsetX !== defaults.offset_x || values.offsetY !== defaults.offset_y;
}

export function imageResetDefaults(bounds: ContractBounds): ImageSpecPatch {
  const img = bounds.image;
  return {
    placement: 'inline',
    grayscale: false,
    contrast: img.contrast.default,
    brightness: img.brightness.default,
    width_percent: img.width_percent.default,
    cap_to_natural_size: true,
    rotation: 'deg0',
    alignment: 'center',
    plate_fit: 'margins',
    ...cropDefaults(img),
    caption_override: null,
    occurrence_caption_overrides: null,
  };
}

/**
 * Builds the patch that sets one occurrence's caption override (`null` restores its source
 * caption). A legacy asset-wide `caption_override` is first spread onto every occurrence so the
 * other uses keep the caption they print today.
 */
export function occurrenceCaptionPatch(
  item: ImageDiagnostic,
  occurrenceKey: string,
  nextOverride: string | null,
): ImageSpecPatch {
  const legacyGlobal = item.caption_override ?? null;
  if (legacyGlobal !== null) {
    const nextMap: Record<string, string | null> = {};
    for (const occ of item.occurrences ?? []) {
      nextMap[occ.occurrence_key] =
        occ.occurrence_key === occurrenceKey
          ? nextOverride
          : (occ.caption_override ?? legacyGlobal);
    }
    return { caption_override: null, occurrence_caption_overrides: nextMap };
  }
  return { occurrence_caption_overrides: { [occurrenceKey]: nextOverride } };
}

export function isImageModified(
  item: ImageDiagnostic,
  values: ImageSpecValues,
  bounds: ContractBounds,
): boolean {
  const def = imageResetDefaults(bounds);
  return (
    values.placement !== def.placement ||
    values.grayscale !== def.grayscale ||
    values.contrast !== def.contrast ||
    values.brightness !== def.brightness ||
    values.widthPercent !== def.width_percent ||
    values.capToNaturalSize !== def.cap_to_natural_size ||
    values.rotation !== def.rotation ||
    values.alignment !== def.alignment ||
    values.plateFit !== def.plate_fit ||
    isCropModified(values, bounds.image) ||
    (item.caption_override ?? null) !== null ||
    (item.occurrences ?? []).some((occ) => (occ.caption_override ?? null) !== null)
  );
}

export function imageReadoutFlags(item: ImageDiagnostic) {
  const oversized = Boolean(item.raster_overflow);
  const isSvg = !oversized && !item.unreadable && item.mime.toLowerCase() === 'image/svg+xml';
  return {
    isSvg,
    isHidden: item.placement === 'hidden',
    isUnreadable: oversized || Boolean(item.unreadable) ||
      (!isSvg && (item.width_px == null || item.height_px == null)),
    oversized,
  };
}

export type ImageReadoutFlags = ReturnType<typeof imageReadoutFlags>;

/** A focused caption can reserve a different amount of the page for the same source. */
export function focusedFigure(item: ImageDiagnostic, key: string | null): ImageDiagnostic | null {
  if (!key || item.occurrence_key === key) return item;
  const occurrence = item.occurrences?.find((o) => o.occurrence_key === key);
  if (!occurrence) return item;
  // The inventory includes every caption, but only this book's occurrences are measured.
  if (occurrence.severity == null) return null;
  return {
    ...item,
    occurrence_key: key,
    page: null,
    limits: occurrence.limits ?? item.limits,
    effective_width_percent: occurrence.effective_width_percent,
    effective_dpi: occurrence.effective_dpi,
    severity: occurrence.severity,
  };
}

// mirrors crates/quire-core/src/images.rs (compute_effective_dpi)
// Round the measurement once. The slider's visual tolerance must never
// suppress a warning for the DPI shown alongside it.
function draftResolution(estimate: number | null, marks: ImageDpiMark[]) {
  if (estimate == null) return { effectiveDpi: null, severity: null };
  const effectiveDpi = Math.round(estimate * 10) / 10;
  let severity: DpiSeverity = 'ok';
  for (const mark of marks) {
    if (effectiveDpi < mark.dpi) severity = mark.severity_below;
  }
  return { effectiveDpi, severity };
}

interface PreviewCaption {
  text: string;
  layout: ImagePreviewLayout;
}

/** Only an uncommitted plate caption needs a synchronous estimate of the frame. */
function previewPlate(
  item: ImageDiagnostic,
  values: ImageSpecValues,
  draft: PreviewCaption | undefined,
) {
  const saved = item.limits?.plate_frame_mm;
  if (!saved || values.placement !== 'full_page_plate') return {};
  const frame = { width: saved[0], height: saved[1] };
  if (!draft) return { plateFrame: frame };
  const plateFrame = plateFrameMm(draft.layout, values.plateFit, draft.text);
  if (plateFrame.height === frame.height || !item.width_px || !item.height_px) return { plateFrame };
  // A changed clip box scales both axes uniformly. Scale the measured DPI marks with it.
  const placedWidth = (box: typeof frame) => computePreviewPlacement({
    srcW: item.width_px!, srcH: item.height_px!, frameW: box.width, frameH: box.height,
    fit: values.plateFit, rotation: values.rotation, zoom: 1, minZoom: 1, offsetX: 0, offsetY: 0,
  }).visW;
  return { plateFrame, zoomScale: placedWidth(frame) / placedWidth(plateFrame) };
}

/** Interpolate the core's width and crop marks only while the controls have a draft. */
export function computeLiveImageMetrics(
  item: ImageDiagnostic | null,
  values: ImageSpecValues,
  widthMax = 100,
  caption?: PreviewCaption,
): LiveImageMetrics {
  const limits = item?.limits;
  const askedPct = values.widthPercent;
  const inline = values.placement === 'inline';
  const flags = item && imageReadoutFlags(item);
  const changedFrame = item && (
    item.placement !== values.placement ||
    item.rotation !== values.rotation ||
    (!inline && item.plate_fit !== values.plateFit)
  );
  if (!item || !limits || flags?.isUnreadable || values.placement === 'hidden' || changedFrame) {
    return {
      marks: [], capMark: null, highestMark: null, askedPct, printedPct: askedPct, printedMm: null,
      pageHeightPct: null, minWidthMm: null, heldBy: 'none', effectiveDpi: null,
      severity: flags?.isUnreadable ? item?.severity ?? null : null, zCap: null,
    };
  }

  const occurrence = caption && item.occurrences?.find((o) => o.occurrence_key === item.occurrence_key);
  const savedCaption = occurrence
    ? occurrence.effective_caption
    : item.caption_override ?? item.source_caption;
  const savedText = savedCaption?.trim() ?? '';
  const draft = caption && caption.text.trim() !== savedText ? caption : undefined;
  const toggled = draft && Boolean(draft.text.trim()) !== Boolean(savedText);
  const savedLimit = limits.width_pct_page_height ?? null;
  const pageHeightPct = toggled ? limits.width_pct_caption_toggle ?? savedLimit : savedLimit;
  const plate = previewPlate(item, values, draft);
  const sameSize = pageHeightPct === savedLimit && plate.zoomScale == null &&
    values.capToNaturalSize === item.cap_to_natural_size &&
    askedPct === item.width_percent && values.zoom === item.zoom;

  const rawMarks = flags?.isSvg ? [] : limits.dpi_marks;
  const zoomScale = item.zoom / values.zoom;
  const frameScale = inline
    ? Math.min(item.width_percent, savedLimit ?? widthMax) / Math.min(askedPct, pageHeightPct ?? widthMax)
    : plate.zoomScale ?? 1;
  const marks = sameSize ? rawMarks : rawMarks.map((m) => ({
    ...m,
    width_pct: m.width_pct != null ? m.width_pct * zoomScale : null,
    zoom: m.zoom != null ? m.zoom * frameScale : null,
  }));
  const capMark = marks.find((m) => m.is_cap) ?? null;
  const zCap = capMark?.zoom ?? null;
  const common = {
    marks, capMark, highestMark: marks[0] ?? null, askedPct, pageHeightPct, zCap,
    minWidthMm: limits.min_width_mm, plateFrame: plate.plateFrame,
  };
  const printedWidth = (pct: number) => (pct / 100) * limits.column_width_mm;
  if (sameSize) {
    const printedPct = inline ? item.effective_width_percent ?? askedPct : widthMax;
    return {
      ...common, printedPct, printedMm: inline ? printedWidth(printedPct) : null,
      heldBy: limits.held_by, effectiveDpi: item.effective_dpi ?? null, severity: item.severity,
    };
  }
  if (!inline) {
    const dpi = capMark && zCap != null ? (capMark.dpi * zCap) / values.zoom : null;
    return {
      ...common, printedPct: widthMax, printedMm: null, heldBy: 'none',
      ...draftResolution(dpi, marks),
    };
  }

  const cap = capMark?.width_pct;
  const floor = limits.width_pct_minimum ?? 0;
  const natural = values.capToNaturalSize && cap != null ? Math.max(cap, floor) : widthMax;
  const height = pageHeightPct ?? widthMax;
  const printedPct = Math.min(askedPct, height, natural);
  const heldBy = printedPct === askedPct ? 'none'
    : height < natural ? 'page_height'
      : cap != null && cap < floor ? 'minimum_size' : 'natural_dpi';
  const dpi = capMark && cap != null ? (capMark.dpi * cap) / printedPct : null;
  return {
    ...common, printedPct, printedMm: printedWidth(printedPct), heldBy,
    ...draftResolution(dpi, marks),
  };
}

export interface NormalizedCropRect {
  /** Fraction `[0, 1]` of the rotated image box. */
  left: number;
  top: number;
  width: number;
  height: number;
  /** Visible width/height ratios at zoom = 1 (`frame / base`). */
  ratioX: number;
  ratioY: number;
  /** True when the crop frame leaves room to move along that axis. */
  canMoveX: boolean;
  canMoveY: boolean;
  /** The image reaches both edges on this axis, so a handle can resize it. */
  canResizeX: boolean;
  canResizeY: boolean;
}

/**
 * Computes the normalized `[0, 1]` crop rectangle on the rotated source image matching the core's
 * uniform `zoom` + `offset_x`/`offset_y` framing geometry (`computePreviewPlacement`, spec 2.5).
 */
export function computeCropRect(params: {
  placement: ImagePlacement;
  plateFit: PageArtworkFit;
  rotation: ImageRotation;
  srcW: number;
  srcH: number;
  aspectError?: number;
  layout: ImagePreviewLayout;
  plateFrame?: LiveImageMetrics['plateFrame'];
  caption: string | null;
  zoom: number;
  offsetX: number;
  offsetY: number;
  minZoom: number;
}): NormalizedCropRect {
  const { placement, plateFit, rotation, srcW, srcH, layout, caption, zoom, offsetX, offsetY, minZoom } =
    params;
  if (placement !== 'full_page_plate') {
    const z = Math.max(minZoom, zoom);
    const w = Math.min(1, 1 / z);
    const h = Math.min(1, 1 / z);
    const left = (1 - w) * ((offsetX + 1) * 0.5);
    const top = (1 - h) * ((offsetY + 1) * 0.5);
    return {
      left,
      top,
      width: w,
      height: h,
      ratioX: 1,
      ratioY: 1,
      canMoveX: panRange(1, w) > 0,
      canMoveY: panRange(1, h) > 0,
      canResizeX: true,
      canResizeY: true,
    };
  }

  const { width: frameW, height: frameH } = params.plateFrame ?? plateFrameMm(layout, plateFit, caption);
  const basePlacement = computePreviewPlacement({
    srcW,
    srcH,
    frameW,
    frameH,
    fit: plateFit,
    aspectError: params.aspectError,
    rotation,
    zoom: 1,
    minZoom,
    offsetX: 0,
    offsetY: 0,
  });
  const ratioX = basePlacement.canPanX ? frameW / Math.max(1e-3, basePlacement.visW) : 1;
  const ratioY = basePlacement.canPanY ? frameH / Math.max(1e-3, basePlacement.visH) : 1;
  const z = Math.max(minZoom, zoom);
  const w = Math.min(1, ratioX / z);
  const h = Math.min(1, ratioY / z);
  const left = (1 - w) * ((offsetX + 1) * 0.5);
  const top = (1 - h) * ((offsetY + 1) * 0.5);
  return {
    left,
    top,
    width: w,
    height: h,
    ratioX,
    ratioY,
    canMoveX: panRange(1, w, params.aspectError) > 0,
    canMoveY: panRange(1, h, params.aspectError) > 0,
    canResizeX: panRange(z, ratioX, params.aspectError) >= 0,
    canResizeY: panRange(z, ratioY, params.aspectError) >= 0,
  };
}

/** Computes the centered dotted `zCap` boundary rectangle clamped inside `[0, 1]`. */
export function computeBoundaryRect(params: {
  zCap: number | null;
  crop: NormalizedCropRect;
  placement: ImagePlacement;
  capToNaturalSize: boolean;
  zoomMin: number;
  zoomMax: number;
}): { left: number; top: number; width: number; height: number } | null {
  const { zCap, crop, placement, capToNaturalSize, zoomMin, zoomMax } = params;
  if (zCap == null || !Number.isFinite(zCap) || zCap > zoomMax) return null;
  if (zCap < zoomMin) {
    if (placement === 'inline' && capToNaturalSize) {
      return { left: 0, top: 0, width: 1, height: 1 };
    }
    return null;
  }
  const w = Math.min(1, crop.ratioX / zCap);
  const h = Math.min(1, crop.ratioY / zCap);
  const cx = crop.left + crop.width * 0.5;
  const cy = crop.top + crop.height * 0.5;
  const left = Math.max(0, Math.min(1 - w, cx - w * 0.5));
  const top = Math.max(0, Math.min(1 - h, cy - h * 0.5));
  return { left, top, width: w, height: h };
}

export type CropHandleId = 'nw' | 'n' | 'ne' | 'e' | 'se' | 's' | 'sw' | 'w';

/** Fit once for the entire gesture. At either end of travel, the crop centre still
 * needs a full handle between it and the edge of the workspace. */
export function cropFitSpan(available: number, hit: number, ratio: number, maxZoom: number) {
  const travel = 1 - Math.min(1, ratio / maxZoom);
  const fit = available - hit;
  // Leave at least one whole CSS pixel of the pan area on each side of its centre.
  const movable = travel > 0 ? (available - 2 * (hit + 1)) / travel : fit;
  return Math.max(1, Math.min(fit, movable));
}

/** Keep a distinct pan target between resize handles on narrow or very small crops. */
export function cropHandleLayout(
  crop: NormalizedCropRect,
  box: { w: number; h: number },
  hit: number,
  viewport: { width: number; height: number },
) {
  const w = crop.width * box.w;
  const h = crop.height * box.h;
  const compact = Math.min(w, h) < hit || Math.max(w, h) < 2 * hit;
  const axis = crop.canResizeX && (!crop.canResizeY || w >= h) ? 'x' : 'y';
  // Only spread the targets, never the crop itself. The pan target may shift
  // toward the centre of the workspace when a grip reaches the outer edge.
  const spread = compact ? Math.max(0, hit - (axis === 'x' ? w : h) / 2) : 0;
  const centre = axis === 'x' ? (crop.left - 0.5) * box.w + w / 2 : (crop.top - 0.5) * box.h + h / 2;
  const room = Math.max(0, ((axis === 'x' ? viewport.width : viewport.height) - 3 * hit) / 2);
  const shift = spread > 0 ? Math.min(room, Math.max(-room, centre)) - centre : 0;
  return {
    axis, spread, shift,
    visible(edge?: 'x' | 'y') {
      if (compact) return edge === axis;
      return !edge || (edge === 'x' ? h : w) >= 2 * hit;
    },
  };
}

/**
 * Resizes the crop frame from a dragged corner or edge handle while keeping the opposite
 * anchor fixed, snapping within `snapPx` to the `zCap` boundary if present (spec 2.5).
 */
export function resizeCropFromHandle(params: {
  handle: CropHandleId;
  startCrop: NormalizedCropRect;
  pointerNormX: number;
  pointerNormY: number;
  boxW: number;
  boxH: number;
  zCap: number | null;
  zoomBounds: ImageBounds['zoom'];
  offsetBounds: ImageBounds['offset_x'];
  snapPx?: number;
}): { zoom: number; offsetX: number; offsetY: number; hitMax: boolean } {
  const {
    handle,
    startCrop,
    pointerNormX,
    pointerNormY,
    boxW,
    boxH,
    zCap,
    zoomBounds,
    offsetBounds,
    snapPx = 6,
  } = params;

  const hasW = handle.includes('w');
  const hasE = handle.includes('e');
  const hasN = handle.includes('n');
  const hasS = handle.includes('s');

  const anchorX = hasW
    ? startCrop.left + startCrop.width
    : hasE
      ? startCrop.left
      : startCrop.left + startCrop.width * 0.5;
  const anchorY = hasN
    ? startCrop.top + startCrop.height
    : hasS
      ? startCrop.top
      : startCrop.top + startCrop.height * 0.5;

  // A very thin cover can occupy a tiny fraction of its source even before zoom.
  // Crossing the anchor reaches the zoom limit, regardless of that fraction.
  const x = hasW ? anchorX - Math.max(0, pointerNormX) : Math.min(1, pointerNormX) - anchorX;
  const y = hasN ? anchorY - Math.max(0, pointerNormY) : Math.min(1, pointerNormY) - anchorY;
  const rawZoom = Math.min(
    (hasW || hasE) && x > 0 ? startCrop.ratioX / x : Infinity,
    (hasN || hasS) && y > 0 ? startCrop.ratioY / y : Infinity,
  );
  const hitMax = rawZoom >= zoomBounds.max - 1e-4;
  let nextZoom = Math.max(zoomBounds.min, Math.min(zoomBounds.max, rawZoom));

  // A short or fully exposed axis can remain within the snap radius for the
  // whole gesture. Compare only the moving edges, including both on a corner.
  if (zCap != null && zCap >= zoomBounds.min && zCap <= zoomBounds.max) {
    const near = (ratio: number, size: number) => {
      const span = (zoom: number) => Math.min(1, ratio / zoom) * size;
      const travel = span(zoomBounds.min) - span(zoomBounds.max);
      return travel > 2 * snapPx && Math.abs(span(nextZoom) - span(zCap)) <= snapPx;
    };
    if ((!(hasW || hasE) || near(startCrop.ratioX, boxW)) &&
        (!(hasN || hasS) || near(startCrop.ratioY, boxH))) {
      nextZoom = zCap;
    }
  }

  nextZoom = Math.round(nextZoom * 1000) / 1000;
  const newW = Math.min(1, startCrop.ratioX / nextZoom);
  const newH = Math.min(1, startCrop.ratioY / nextZoom);

  let newLeft = hasW ? anchorX - newW : hasE ? anchorX : anchorX - newW * 0.5;
  let newTop = hasN ? anchorY - newH : hasS ? anchorY : anchorY - newH * 0.5;
  newLeft = Math.max(0, Math.min(1 - newW, newLeft));
  newTop = Math.max(0, Math.min(1 - newH, newTop));

  const clampOff = (v: number) =>
    Math.round(Math.max(offsetBounds.min, Math.min(offsetBounds.max, v)) * 100) / 100;
  const nextOffsetX = panRange(1, newW) > 0 ? clampOff((newLeft / (1 - newW)) * 2 - 1) : 0;
  const nextOffsetY = panRange(1, newH) > 0 ? clampOff((newTop / (1 - newH)) * 2 - 1) : 0;

  return {
    zoom: nextZoom,
    offsetX: nextOffsetX,
    offsetY: nextOffsetY,
    hitMax,
  };
}

/** Source pixel dimensions visible inside the active crop frame. */
export function cropPixelDimensions(
  item: Pick<ImageDiagnostic, 'width_px' | 'height_px'>,
  rotation: ImageRotation,
  crop: NormalizedCropRect,
): { width: number; height: number } | null {
  if (item.width_px == null || item.height_px == null) return null;
  const swapped = rotation === 'deg90' || rotation === 'deg270';
  const rotW = swapped ? item.height_px : item.width_px;
  const rotH = swapped ? item.width_px : item.height_px;
  return {
    width: Math.max(1, Math.round(rotW * crop.width)),
    height: Math.max(1, Math.round(rotH * crop.height)),
  };
}
