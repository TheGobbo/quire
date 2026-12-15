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
import { computePreviewPlacement } from '@/features/panels/artworkFraming';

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
  width: { selector: '[data-testid="image-slider-width"]' },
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
  minWidthPct: number | null;
  minWidthMm: number | null;
  heldBy: ImageHeldBy;
  effectiveDpi: number | null;
  severity: DpiSeverity | null;
  zCap: number | null;
}

/** Builds reset patch strictly from `ContractBounds` (zero hardcoded numeric literals). */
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
    zoom: img.zoom.default,
    offset_x: img.offset_x.default,
    offset_y: img.offset_y.default,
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
    Math.abs(values.contrast - bounds.image.contrast.default) > 0.01 ||
    Math.abs(values.brightness - bounds.image.brightness.default) > 0.01 ||
    Math.abs(values.widthPercent - bounds.image.width_percent.default) > 0.1 ||
    values.capToNaturalSize !== def.cap_to_natural_size ||
    values.rotation !== def.rotation ||
    values.alignment !== def.alignment ||
    values.plateFit !== def.plate_fit ||
    Math.abs(values.zoom - bounds.image.zoom.default) > 0.01 ||
    Math.abs(values.offsetX - bounds.image.offset_x.default) > 0.01 ||
    Math.abs(values.offsetY - bounds.image.offset_y.default) > 0.01 ||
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

/**
 * Computes live Width track marks, printed width, effective DPI, `held_by`, and severity
 * during a Width slider or Crop frame drag strictly from the core's reported `item.limits`
 * (spec 2.6). Never embeds 150, 200, 25.4, 0.74, 0.82, or 10 mm constants in TypeScript.
 */
export function computeLiveImageMetrics(
  item: ImageDiagnostic | null,
  values: ImageSpecValues,
  widthMax = 100,
): LiveImageMetrics {
  const limits = item?.limits ?? null;
  const rawMarks = limits?.dpi_marks ?? [];
  const capRaw = rawMarks.find((m) => m.is_cap) ?? null;
  const highestRaw = rawMarks.length > 0 ? rawMarks[0] : null;
  const flags = item && imageReadoutFlags(item);

  if (!item || !limits || flags?.isSvg || flags?.isUnreadable || values.placement === 'hidden') {
    const colMm = limits?.column_width_mm ?? null;
    const printedPct = Math.min(widthMax, values.widthPercent);
    return {
      marks: rawMarks,
      capMark: capRaw,
      highestMark: highestRaw,
      askedPct: values.widthPercent,
      printedPct,
      printedMm:
        values.placement === 'inline' && colMm != null ? (printedPct / 100) * colMm : null,
      pageHeightPct: limits?.width_pct_page_height ?? null,
      minWidthPct: limits?.width_pct_minimum ?? null,
      minWidthMm: limits?.min_width_mm ?? null,
      heldBy: 'none',
      effectiveDpi: item?.effective_dpi ?? null,
      severity: item?.limits === null ? null : item?.severity ?? null,
      zCap: null,
    };
  }

  const savedZoom = Math.max(1e-3, item.zoom || 1);
  const draftZoom = Math.max(1e-3, values.zoom || 1);
  const zoomScale = savedZoom / draftZoom;
  const pH = limits.width_pct_page_height ?? null;
  const pMin = limits.width_pct_minimum ?? null;
  const askedPct = values.widthPercent;
  // The ticks are rounded for display. Interpolate between them only during a drag,
  // otherwise a value just below a threshold can acquire a green badge.
  if (
    values.placement === item.placement &&
    values.rotation === item.rotation &&
    values.plateFit === item.plate_fit &&
    values.capToNaturalSize === item.cap_to_natural_size &&
    askedPct === item.width_percent &&
    draftZoom === savedZoom
  ) {
    const inline = values.placement === 'inline';
    const printedPct = inline ? item.effective_width_percent ?? askedPct : widthMax;
    return {
      marks: rawMarks,
      capMark: capRaw,
      highestMark: highestRaw,
      askedPct,
      printedPct,
      printedMm: inline ? (printedPct / 100) * limits.column_width_mm : null,
      pageHeightPct: inline ? pH : null,
      minWidthPct: pMin,
      minWidthMm: limits.min_width_mm,
      heldBy: limits.held_by,
      effectiveDpi: item.effective_dpi ?? null,
      severity: item.severity,
      zCap: capRaw?.zoom ?? null,
    };
  }
  const savedAskedEff = pH != null ? Math.min(item.width_percent, pH) : item.width_percent;
  const draftAskedEff = pH != null ? Math.min(askedPct, pH) : askedPct;
  const widthZoomScale = draftAskedEff > 1e-4 ? savedAskedEff / draftAskedEff : 1;

  // Scale each reported mark's width_pct by savedZoom/draftZoom and zoom by savedAsked/draftAsked.
  const scaledMarks: ImageDpiMark[] = rawMarks.map((m) => ({
    ...m,
    width_pct: m.width_pct != null ? m.width_pct * zoomScale : null,
    zoom: m.zoom != null ? m.zoom * widthZoomScale : null,
  }));
  const capMark = scaledMarks.find((m) => m.is_cap) ?? null;
  const highestMark = scaledMarks.length > 0 ? scaledMarks[0] : null;

  if (values.placement === 'full_page_plate') {
    const zCap = capMark?.zoom ?? null;
    const effectiveDpi =
      capMark != null && zCap != null
        ? (capMark.dpi * zCap) / draftZoom
        : item.effective_dpi != null
          ? item.effective_dpi * zoomScale
          : null;
    let severity: DpiSeverity = 'ok';
    for (const m of scaledMarks) {
      if (m.zoom != null && draftZoom > m.zoom + 1e-4) {
        severity = m.severity_below;
      }
    }
    return {
      marks: scaledMarks,
      capMark,
      highestMark,
      askedPct,
      printedPct: widthMax,
      printedMm: null,
      pageHeightPct: null,
      minWidthPct: pMin,
      minWidthMm: limits.min_width_mm,
      heldBy: 'none',
      effectiveDpi,
      severity,
      zCap,
    };
  }

  // Inline raster calculation strictly from reported marks and ceilings.
  const pCap = capMark?.width_pct ?? null;
  const natHold =
    values.capToNaturalSize && pCap != null
      ? Math.max(pCap, pMin ?? 0)
      : null;

  let holdPoint = widthMax;
  let heldBy: ImageHeldBy = 'none';
  if (pH != null && pH < holdPoint) {
    holdPoint = pH;
  }
  if (natHold != null && natHold < holdPoint) {
    holdPoint = natHold;
  }

  const printedPct = Math.min(askedPct, holdPoint);
  if (askedPct > holdPoint + 0.05) {
    if (pH != null && (natHold == null || pH <= natHold + 0.05)) {
      heldBy = 'page_height';
    } else if (natHold != null) {
      heldBy = pMin != null && pCap != null && pCap < pMin - 0.05 ? 'minimum_size' : 'natural_dpi';
    }
  } else if (
    values.capToNaturalSize &&
    pMin != null &&
    pCap != null &&
    pCap < pMin - 0.05 &&
    printedPct <= pMin + 0.05
  ) {
    heldBy = 'minimum_size';
  }

  const effectiveDpi =
    capMark != null && pCap != null && printedPct > 1e-4
      ? (capMark.dpi * pCap) / printedPct
      : item.effective_dpi ?? null;

  let severity: DpiSeverity = 'ok';
  for (const m of scaledMarks) {
    if (m.width_pct != null && printedPct > m.width_pct + 0.05) {
      severity = m.severity_below;
    }
  }

  return {
    marks: scaledMarks,
    capMark,
    highestMark,
    askedPct,
    printedPct,
    printedMm: (printedPct / 100) * limits.column_width_mm,
    pageHeightPct: pH,
    minWidthPct: pMin,
    minWidthMm: limits.min_width_mm,
    heldBy,
    effectiveDpi,
    severity,
    zCap: capMark?.zoom ?? null,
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
  /** True when an axis is currently clipped by the frame (edge handles active). */
  clipsX: boolean;
  clipsY: boolean;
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
  frameW: number;
  frameH: number;
  zoom: number;
  offsetX: number;
  offsetY: number;
  minZoom: number;
}): NormalizedCropRect {
  const { placement, plateFit, rotation, srcW, srcH, frameW, frameH, zoom, offsetX, offsetY, minZoom } =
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
      canMoveX: 1 - w > 1e-4,
      canMoveY: 1 - h > 1e-4,
      clipsX: true,
      clipsY: true,
    };
  }

  const basePlacement = computePreviewPlacement({
    srcW,
    srcH,
    frameW,
    frameH,
    fit: plateFit,
    rotation,
    zoom: 1,
    minZoom,
    offsetX: 0,
    offsetY: 0,
  });
  const ratioX = frameW / Math.max(1e-3, basePlacement.visW);
  const ratioY = frameH / Math.max(1e-3, basePlacement.visH);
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
    canMoveX: 1 - w > 1e-4,
    canMoveY: 1 - h > 1e-4,
    clipsX: w < 1 - 1e-4 || plateFit === 'cover',
    clipsY: h < 1 - 1e-4 || plateFit === 'cover',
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

  const candidates: number[] = [];
  if (hasW) {
    const frac = Math.max(1e-4, anchorX - Math.min(anchorX - 1e-4, Math.max(0, pointerNormX)));
    candidates.push(startCrop.ratioX / frac);
  } else if (hasE) {
    const frac = Math.max(1e-4, Math.max(anchorX + 1e-4, Math.min(1, pointerNormX)) - anchorX);
    candidates.push(startCrop.ratioX / frac);
  }
  if (hasN) {
    const frac = Math.max(1e-4, anchorY - Math.min(anchorY - 1e-4, Math.max(0, pointerNormY)));
    candidates.push(startCrop.ratioY / frac);
  } else if (hasS) {
    const frac = Math.max(1e-4, Math.max(anchorY + 1e-4, Math.min(1, pointerNormY)) - anchorY);
    candidates.push(startCrop.ratioY / frac);
  }

  const rawZoom = candidates.length > 0 ? Math.min(...candidates) : zoomBounds.min;
  const hitMax = rawZoom >= zoomBounds.max - 1e-4;
  let nextZoom = Math.max(zoomBounds.min, Math.min(zoomBounds.max, rawZoom));

  // Snap to zCap dotted boundary when within snapPx of its size on either axis.
  if (zCap != null && zCap >= zoomBounds.min && zCap <= zoomBounds.max) {
    const curW = Math.min(1, startCrop.ratioX / nextZoom) * boxW;
    const capW = Math.min(1, startCrop.ratioX / zCap) * boxW;
    const curH = Math.min(1, startCrop.ratioY / nextZoom) * boxH;
    const capH = Math.min(1, startCrop.ratioY / zCap) * boxH;
    if (Math.abs(curW - capW) <= snapPx || Math.abs(curH - capH) <= snapPx) {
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
  const nextOffsetX = 1 - newW > 1e-4 ? clampOff((newLeft / (1 - newW)) * 2 - 1) : 0;
  const nextOffsetY = 1 - newH > 1e-4 ? clampOff((newTop / (1 - newH)) * 2 - 1) : 0;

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
