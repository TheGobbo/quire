import { MODAL_LAYER_QUERY, MODAL_QUERY } from './dialogFocus';
import { PERSISTENT_OVERLAY_QUERY } from './QOverlays';
import { isFixedContainingBlock } from './scroll';

/** The element a finding points at: the nearest `data-testid` at or above it, its tag, and its text. */
export interface AuditTarget {
  testId: string | null;
  tag: string;
  text: string;
}

export interface LayoutMeasurements {
  viewport: { width: number; height: number; devicePixelRatio: number };
  theme: string | null;
  locale: string | null;
  clippedControls: (AuditTarget & {
    /**
     * `content`: wider than its box, or holds a label cut by its own box (the widths are then the
     * label's); `wrap`: a ribbon label on more than one line; `viewport`: cut by the window edge.
     * Text marked with `USER_TEXT_ATTR` may be cut by design and is not counted.
     */
    reason: 'content' | 'wrap' | 'viewport';
    scrollWidth: number;
    clientWidth: number;
    lines: number;
  })[];
  /**
   * Plain dialog paragraphs, toolbars, tab lists, and the document wider than their box.
   * A ribbon track scrolls by design and is never listed (see `scrollsByDesign`).
   */
  horizontalOverflows: (AuditTarget & { scrollWidth: number; clientWidth: number })[];
  /** Modal dialogs, then visible docked tool panels. */
  openDialogs: {
    testId: string | null;
    kind: 'modal' | 'panel';
    /** The body or an inner `overflow-y: auto | scroll` container has more content than fits. */
    scrollable: boolean;
    /** Of the first container that scrolls, or of the body when none does. */
    bottomPaddingPx: number;
    /** `null` when the dialog has no footer. */
    footerVisible: boolean | null;
  }[];
  /** Enabled controls in the top modal, or in the docked panels when no modal is open, past the visible bottom of their clip container. */
  belowFoldControls: (AuditTarget & {
    /** The clipping ancestor, or `null` when the window edge clips the control. */
    container: string | null;
    hiddenPx: number;
    containerScrollable: boolean;
  })[];
  /** One entry per `(testId, color, background, required)`. Only the top modal is checked while one is open. */
  contrastIssues: ContrastIssue[];
  disabledParityIssues: (AuditTarget & { opacity: number; cursor: string })[];
  overlayOverlaps: {
    overlay: string | null;
    dialog: string | null;
    target: 'footer' | 'dismiss' | 'watch';
  }[];
  /** Controls in the top bar or the ribbon whose boxes intersect, disabled ones included. */
  overlappingControls: {
    a: AuditTarget;
    b: AuditTarget;
    area: 'top-bar' | 'ribbon';
    overlapPx: { width: number; height: number };
  }[];
  /** Enabled on-screen controls whose center hit-tests to an unrelated element. Only the top dialog's controls when one is open. */
  occludedControls: (AuditTarget & { coveredBy: AuditTarget })[];
  /**
   * On-screen controls that centre their content whose visible content (label, icon and label as
   * one group, or a lone icon) sits more than 1px off the control's centre on an axis it centres.
   * `dx` and `dy` are in CSS pixels, positive right and down.
   */
  offCentreControls: (AuditTarget & { dx: number; dy: number })[];
}

export type ContrastIssue = AuditTarget & {
  ratio: number;
  required: number;
  color: string;
  background: string;
  count: number;
};

type Rgba = [number, number, number, number];

const CONTROL_QUERY = 'button, [role="button"], [role="tab"], label, [data-q-slot="ribbon-label"]';
const SCROLLER_QUERY =
  '[role="toolbar"], [data-q-slot="ribbon-toolbar"], [data-q-slot="ribbon-track"], [data-q-slot="tabs-list"]';
const CONTRAST_ROOT_QUERY =
  '[data-testid="top-bar"], [data-q-slot="ribbon-toolbar"], [data-testid="status-bar"], [data-q-slot="dialog"], ' +
  '[data-testid="left-pane"], aside, [data-testid="craft-inspector"], [data-q-audit-root]';
const DISABLED_QUERY = ':disabled, [aria-disabled="true"]';
const INTERACTIVE_CONTROL_QUERY =
  'button, input, select, textarea, a[href], [role="button"], [role="switch"], [role="checkbox"], ' +
  '[role="radio"], [role="tab"], [role="menuitem"], [role="option"], [role="slider"], ' +
  '[role="combobox"], [role="listbox"], [role="spinbutton"], [role="textbox"], [role="treeitem"]';
const TOAST_QUERY = '[data-testid="toast-stack"] > *';
const OVERLAY_QUERY = `${PERSISTENT_OVERLAY_QUERY}, [data-testid="hover-tooltip"], ${TOAST_QUERY}`;
const OCCLUSION_QUERY = 'button, [role="button"], [role="tab"]';
const FOOTER_CONTROL_QUERY = 'button, a, input, select, [role="button"]';
const PANEL_QUERY =
  '[data-testid="find-replace-dialog"], [data-testid="smart-typography-dialog"], [data-testid="craft-inspector"]';
const BAR_CONTROL_QUERY = 'button, [role="button"], [role="tab"], input, select';
const BAR_AREAS = [
  ['top-bar', '[data-testid="top-bar"]'],
  ['ribbon', '[data-q-slot="ribbon-toolbar"]'],
] as const;
const CENTRED_CONTROL_QUERY = 'button, [role="button"], [role="tab"], [role="menuitem"]';
const OFF_CENTRE_TOLERANCE_PX = 1;
const FOLD_CONTROL_QUERY =
  'button, input, select, textarea, [role="button"], [role="switch"], [role="checkbox"], [role="tab"]';

function srgbByteToLin(c: number): number {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function linToSrgbByte(c: number): number {
  const clamped = Math.max(0, Math.min(1, c));
  return (clamped <= 0.0031308 ? clamped * 12.92 : 1.055 * clamped ** (1 / 2.4) - 0.055) * 255;
}

function parseCssNumber(raw: string, pctScale = 1): number | null {
  const s = raw.trim();
  if (s === 'none') return 0;
  if (s.endsWith('%')) {
    const n = Number(s.slice(0, -1));
    return Number.isFinite(n) ? (n / 100) * pctScale : null;
  }
  const n = Number(s);
  return Number.isFinite(n) ? n : null;
}

function oklabToRgba(L: number, A: number, B: number, a: number): Rgba {
  const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3;
  const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3;
  const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3;
  const lr = +4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s;
  const lg = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s;
  const lb = -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s;
  return [linToSrgbByte(lr), linToSrgbByte(lg), linToSrgbByte(lb), Math.max(0, Math.min(1, a))];
}

export function oklchToRgba(L: number, C: number, Hdeg: number, a: number): Rgba {
  const rad = (Hdeg * Math.PI) / 180;
  return oklabToRgba(L, C * Math.cos(rad), C * Math.sin(rad), a);
}

/** Converts sRGB bytes to OKLCH as `[L, C, H in degrees, alpha]`. */
export function rgbaToOklch([r, g, b, a]: Rgba): [number, number, number, number] {
  const lr = srgbByteToLin(r);
  const lg = srgbByteToLin(g);
  const lb = srgbByteToLin(b);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s;
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  const H = ((Math.atan2(B, A) * 180) / Math.PI + 360) % 360;
  return [L, Math.hypot(A, B), H, a];
}

/**
 * Parses `rgb()`/`rgba()`, `oklch()`, `oklab()`, and `color(srgb ...)` strings that
 * `getComputedStyle` returns for sRGB and OKLCH-derived tokens; other spaces give `null`.
 */
export function parseCssColor(value: string): Rgba | null {
  const trimmed = value.trim();
  const rgbMatch = /^rgba?\(([^)]+)\)$/.exec(trimmed);
  if (rgbMatch) {
    const parts = rgbMatch[1].split(/[\s,/]+/).filter(Boolean).map(Number);
    if (parts.length < 3 || parts.some((n) => !Number.isFinite(n))) return null;
    return [parts[0], parts[1], parts[2], parts[3] ?? 1];
  }
  const oklchMatch = /^oklch\(([^)]+)\)$/.exec(trimmed);
  if (oklchMatch) {
    const [coordsRaw, alphaRaw] = oklchMatch[1].split('/');
    const coords = coordsRaw.trim().split(/\s+/).filter(Boolean);
    if (coords.length !== 3) return null;
    const L = parseCssNumber(coords[0], 1);
    const C = parseCssNumber(coords[1], 0.4);
    const hRaw = coords[2].trim();
    const H =
      hRaw === 'none'
        ? 0
        : hRaw.endsWith('deg')
          ? Number(hRaw.slice(0, -3))
          : hRaw.endsWith('rad')
            ? (Number(hRaw.slice(0, -3)) * 180) / Math.PI
            : hRaw.endsWith('turn')
              ? Number(hRaw.slice(0, -4)) * 360
              : Number(hRaw);
    const a = alphaRaw !== undefined ? parseCssNumber(alphaRaw, 1) : 1;
    if (L === null || C === null || !Number.isFinite(H) || a === null) return null;
    return oklchToRgba(L, C, H, a);
  }
  const oklabMatch = /^oklab\(([^)]+)\)$/.exec(trimmed);
  if (oklabMatch) {
    const [coordsRaw, alphaRaw] = oklabMatch[1].split('/');
    const coords = coordsRaw.trim().split(/\s+/).filter(Boolean);
    if (coords.length !== 3) return null;
    const L = parseCssNumber(coords[0], 1);
    const A = parseCssNumber(coords[1], 0.4);
    const B = parseCssNumber(coords[2], 0.4);
    const a = alphaRaw !== undefined ? parseCssNumber(alphaRaw, 1) : 1;
    if (L === null || A === null || B === null || a === null) return null;
    return oklabToRgba(L, A, B, a);
  }
  const srgbMatch = /^color\(srgb\s+([^)]+)\)$/.exec(trimmed);
  if (srgbMatch) {
    const [coordsRaw, alphaRaw] = srgbMatch[1].split('/');
    const coords = coordsRaw.trim().split(/\s+/).filter(Boolean);
    if (coords.length !== 3) return null;
    const r = parseCssNumber(coords[0], 1);
    const g = parseCssNumber(coords[1], 1);
    const b = parseCssNumber(coords[2], 1);
    const a = alphaRaw !== undefined ? parseCssNumber(alphaRaw, 1) : 1;
    if (r === null || g === null || b === null || a === null) return null;
    return [
      Math.max(0, Math.min(1, r)) * 255,
      Math.max(0, Math.min(1, g)) * 255,
      Math.max(0, Math.min(1, b)) * 255,
      Math.max(0, Math.min(1, a)),
    ];
  }
  return null;
}

/** Paints `top` over an opaque `bottom`. */
export function composite(top: Rgba, bottom: Rgba): Rgba {
  const a = top[3];
  return [
    top[0] * a + bottom[0] * (1 - a),
    top[1] * a + bottom[1] * (1 - a),
    top[2] * a + bottom[2] * (1 - a),
    1,
  ];
}

function luminance([r, g, b]: Rgba): number {
  return 0.2126 * srgbByteToLin(r) + 0.7152 * srgbByteToLin(g) + 0.0722 * srgbByteToLin(b);
}

/** WCAG 2 contrast ratio between two opaque colors, from 1 to 21. */
export function contrastRatio(a: Rgba, b: Rgba): number {
  const la = luminance(a);
  const lb = luminance(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

function cssRgb([r, g, b]: Rgba): string {
  return `rgb(${Math.round(r)}, ${Math.round(g)}, ${Math.round(b)})`;
}

function target(el: Element): AuditTarget {
  return {
    testId: el.closest<HTMLElement>('[data-testid]')?.dataset.testid ?? null,
    tag: el.tagName.toLowerCase(),
    text: (el.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 60),
  };
}

/** Rendered, with a box larger than the 1px `.q-sr-only` clip. */
function shown(el: Element): boolean {
  const r = el.getBoundingClientRect();
  if (r.width < 2 || r.height < 2) return false;
  return el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
}

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** The intersection of two boxes, or `null` when they only touch. */
export function intersection(a: Box, b: Box): (Box & { width: number; height: number }) | null {
  const left = Math.max(a.left, b.left);
  const top = Math.max(a.top, b.top);
  const right = Math.min(a.right, b.right);
  const bottom = Math.min(a.bottom, b.bottom);
  const width = right - left;
  const height = bottom - top;
  return width > 0.5 && height > 0.5 ? { left, top, right, bottom, width, height } : null;
}

function overlaps(a: DOMRect, b: DOMRect): boolean {
  return intersection(a, b) !== null;
}

function inViewport(r: DOMRect): boolean {
  return r.top >= -0.5 && r.left >= -0.5 && r.bottom <= innerHeight + 0.5 && r.right <= innerWidth + 0.5;
}

/** Partly past the left or right window edge, outside any sideways scroller that would explain it. */
function cutByViewport(el: Element): boolean {
  const r = el.getBoundingClientRect();
  if (r.right <= 0 || r.left >= innerWidth) return false;
  if (r.left >= -1 && r.right <= innerWidth + 1) return false;
  for (let node = el.parentElement; node && node !== document.documentElement; node = node.parentElement) {
    const overflowX = getComputedStyle(node).overflowX;
    if ((overflowX === 'auto' || overflowX === 'scroll') && node.scrollWidth > node.clientWidth + 1) {
      return false;
    }
  }
  return true;
}

export interface ScrollAncestorBox {
  rect: Box;
  overflowX: string;
  overflowY: string;
}

/** True when a CSS overflow keyword establishes a scrollable axis the user can scroll to reach off-bounds controls. */
export function isScrollableOverflow(overflow: string): boolean {
  return overflow === 'auto' || overflow === 'scroll';
}

/**
 * True when `(x, y)` sits outside an ancestor that actually scrolls on that axis (scrolled out of
 * view). Non-scrollable `hidden`/`clip` ancestors do NOT count as scrolled away, so a control pushed
 * past a fixed container edge is still reported by `occludedControls`.
 */
export function isPointScrolledAway(
  x: number,
  y: number,
  ancestors: readonly ScrollAncestorBox[],
): boolean {
  for (const { rect, overflowX, overflowY } of ancestors) {
    if (isScrollableOverflow(overflowX) && (x < rect.left || x >= rect.right)) return true;
    if (isScrollableOverflow(overflowY) && (y < rect.top || y >= rect.bottom)) return true;
  }
  return false;
}

/**
 * Returns the index of the first non-scrollable (`hidden` or `clip`) ancestor whose clip box
 * excludes `(x, y)` on that axis, or `-1` when `(x, y)` sits inside every non-scrollable clip box.
 */
export function findNonScrollableClipIndex(
  x: number,
  y: number,
  ancestors: readonly ScrollAncestorBox[],
): number {
  for (let i = 0; i < ancestors.length; i += 1) {
    const { rect, overflowX, overflowY } = ancestors[i];
    if ((overflowX === 'hidden' || overflowX === 'clip') && (x < rect.left || x >= rect.right)) {
      return i;
    }
    if ((overflowY === 'hidden' || overflowY === 'clip') && (y < rect.top || y >= rect.bottom)) {
      return i;
    }
  }
  return -1;
}

const SUPPORTS_OPEN_POPOVER = typeof CSS !== 'undefined' && CSS.supports?.('selector(:popover-open)');

/**
 * Walks ancestors that actually participate in CSS overflow clipping for `el`, stopping at
 * viewport-anchored `position: fixed` boundaries unless a further ancestor creates a fixed
 * containing block (transform/filter/contain).
 */
function walkOverflowAncestors(
  el: Element,
  visit: (node: HTMLElement, style: CSSStyleDeclaration) => void,
): void {
  let fixedPending = getComputedStyle(el).position === 'fixed';
  // A native top-layer popover still clips its own contents, but escapes all outer clips.
  const popover = SUPPORTS_OPEN_POPOVER ? el.closest(':popover-open') : null;
  const boundary = popover?.parentElement ?? document.documentElement;
  for (let node = el.parentElement; node && node !== boundary; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (fixedPending) {
      if (!isFixedContainingBlock(style)) continue;
      fixedPending = false;
    }
    visit(node, style);
    if (style.position === 'fixed') {
      fixedPending = true;
    }
  }
}

/** Returns the first non-scrollable (`hidden` / `clip`) ancestor clipping `(x, y)`, or `null`. */
function nonScrollableClipper(el: Element, x: number, y: number): Element | null {
  const nodes: Element[] = [];
  const boxes: ScrollAncestorBox[] = [];
  walkOverflowAncestors(el, (node, style) => {
    const clipsX = style.overflowX === 'hidden' || style.overflowX === 'clip';
    const clipsY = style.overflowY === 'hidden' || style.overflowY === 'clip';
    if (!clipsX && !clipsY) return;
    nodes.push(node);
    boxes.push({
      rect: node.getBoundingClientRect(),
      overflowX: style.overflowX,
      overflowY: style.overflowY,
    });
  });
  const idx = findNonScrollableClipIndex(x, y, boxes);
  return idx >= 0 ? nodes[idx] : null;
}

/** The point is outside an ancestor scrollport on a scrollable axis, so the element is scrolled out of view there. */
function scrolledAway(el: Element, x: number, y: number): boolean {
  const ancestors: ScrollAncestorBox[] = [];
  walkOverflowAncestors(el, (node, style) => {
    if (!isScrollableOverflow(style.overflowX) && !isScrollableOverflow(style.overflowY)) return;
    ancestors.push({
      rect: node.getBoundingClientRect(),
      overflowX: style.overflowX,
      overflowY: style.overflowY,
    });
  });
  return isPointScrolledAway(x, y, ancestors);
}

/** A box that hides its overflow (an ellipsis label, say) and holds more than it shows. */
export function cutsItsContent(overflowX: string, scrollWidth: number, clientWidth: number): boolean {
  return (overflowX === 'hidden' || overflowX === 'clip') && scrollWidth > clientWidth + 1;
}

/**
 * Marks text the user or their book supplied: a book or chapter title, an asset or file name, a
 * slice of the manuscript. Such text may end in an ellipsis, but only where its full form can be
 * reached (a tip, the open list, the selected item's heading, the manuscript itself). Text Quire
 * writes carries no mark and is never cut: the audit reports it as a clipped control.
 */
export const USER_TEXT_ATTR = 'data-q-user-text';
const USER_TEXT_QUERY = `[${USER_TEXT_ATTR}]`;

/** Only the decorative image may spill past a crop. The frame must still be filled. */
function filledImageCrop(frame: HTMLElement): boolean {
  if (!frame.hasAttribute('data-q-image-crop') || frame.textContent?.trim()) return false;
  const image = frame.firstElementChild;
  if (
    !image?.matches('img:only-child[alt=""]:not([tabindex], [role], [aria-label], [aria-labelledby], [usemap])') ||
    getComputedStyle(image).pointerEvents !== 'none'
  ) {
    return false;
  }
  const art = image.getBoundingClientRect();
  const box = frame.getBoundingClientRect();
  return (
    art.left <= box.left + 1 && art.right >= box.right - 1 &&
    art.top <= box.top + 1 && art.bottom >= box.bottom - 1
  );
}

/**
 * The first shown element inside a control that cuts its content. Form fields scroll their text on
 * purpose, and user text (`USER_TEXT_ATTR`) may be cut by design.
 */
function truncatedPart(control: Element): HTMLElement | null {
  for (const el of control.querySelectorAll<HTMLElement>('*')) {
    if (!(el instanceof HTMLElement) || el.matches('input, textarea, select') || !shown(el)) continue;
    if (el.closest(USER_TEXT_QUERY)) continue;
    if (cutsItsContent(getComputedStyle(el).overflowX, el.scrollWidth, el.clientWidth) && !filledImageCrop(el)) {
      return el;
    }
  }
  return null;
}

/**
 * A ribbon track is the one scroller built to overflow: its commands scroll by the arrows QToolbar
 * adds at each hidden edge. Its overflow is never listed, by what the box is and not by whether an
 * arrow has rendered yet, so an audit taken in the frame after a resize, before QToolbar has
 * measured, reads the same as one taken later. The rest is held in e2e/13-ribbon-layout.spec.ts:
 * that no tab scrolls at 1366 in any locale, and that a track that scrolls shows its arrows.
 */
export function scrollsByDesign(slot: string | undefined): boolean {
  return slot === 'ribbon-track';
}

function lineCount(el: Element): number {
  const range = document.createRange();
  range.selectNodeContents(el);
  return new Set([...range.getClientRects()].map((r) => Math.round(r.top))).size;
}

/**
 * Text color and the background it sits on, both opaque, with every translucent layer and
 * ancestor opacity between the text and the first opaque background folded in. Returns `null`
 * when a background image or a non-sRGB color is in the way, since the result would be a guess.
 */
function textColors(el: HTMLElement): { fg: Rgba; bg: Rgba } | null {
  const fg = parseCssColor(getComputedStyle(el).color);
  if (!fg) return null;
  const layers: Rgba[] = [];
  let opacity = 1;
  let bgReached = false;
  for (let node: Element | null = el; node; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (style.backgroundImage !== 'none') return null;
    const bg = parseCssColor(style.backgroundColor);
    if (!bg) return null;
    if (bg[3] > 0) layers.push(bg);
    if (bg[3] >= 1) {
      bgReached = true;
      break;
    }
    opacity *= Number(style.opacity);
  }
  let bg: Rgba = bgReached ? layers.pop()! : [255, 255, 255, 1];
  while (layers.length) bg = composite(layers.pop()!, bg);
  return { fg: composite([fg[0], fg[1], fg[2], fg[3] * opacity], bg), bg };
}

function effectiveOpacity(el: Element): number {
  let opacity = 1;
  for (let node: Element | null = el; node; node = node.parentElement) {
    opacity *= Number(getComputedStyle(node).opacity);
  }
  return opacity;
}

/**
 * Merges findings with the same `testId`, colors, and threshold into one entry with a `count`,
 * keeping the lowest ratio and the first element's tag and text.
 */
export function groupContrastIssues(issues: Omit<ContrastIssue, 'count'>[]): ContrastIssue[] {
  const groups = new Map<string, ContrastIssue>();
  for (const issue of issues) {
    const key = JSON.stringify([issue.testId, issue.color, issue.background, issue.required]);
    const group = groups.get(key);
    if (group) {
      group.count += 1;
      group.ratio = Math.min(group.ratio, issue.ratio);
    } else {
      groups.set(key, { ...issue, count: 1 });
    }
  }
  return [...groups.values()];
}

function contrastIssues(topModal: HTMLElement | undefined): ContrastIssue[] {
  const texts = new Set<HTMLElement>();
  // Text behind a modal sits under its backdrop, so only the top modal is read.
  const roots = topModal ? [topModal] : document.querySelectorAll(CONTRAST_ROOT_QUERY);
  for (const root of roots) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node.textContent?.trim() && node.parentElement) texts.add(node.parentElement);
    }
  }
  const issues: Omit<ContrastIssue, 'count'>[] = [];
  for (const el of texts) {
    if (!shown(el) || el.closest('svg, [aria-hidden="true"], [data-disabled]')) continue;
    if (el.closest(DISABLED_QUERY)) continue;
    const colors = textColors(el);
    if (!colors) continue;
    const style = getComputedStyle(el);
    const size = Number.parseFloat(style.fontSize);
    const large = size >= 24 || (size >= 18.66 && Number(style.fontWeight) >= 700);
    const required = large ? 3 : 4.5;
    const ratio = contrastRatio(colors.fg, colors.bg);
    if (ratio < required) {
      issues.push({
        ...target(el),
        ratio: Math.round(ratio * 100) / 100,
        required,
        color: cssRgb(colors.fg),
        background: cssRgb(colors.bg),
      });
    }
  }
  return groupContrastIssues(issues);
}

function scrollsY(el: HTMLElement): boolean {
  return isScrollableOverflow(getComputedStyle(el).overflowY) && el.scrollHeight > el.clientHeight + 1;
}

function clipsOverflow(el: Element): boolean {
  const style = getComputedStyle(el);
  return style.overflowX !== 'visible' || style.overflowY !== 'visible';
}

/** The part of the box that every overflow-clipping ancestor lets show, or `null` when none of it does. */
function visibleBox(el: Element): Box | null {
  let box: Box | null = el.getBoundingClientRect();
  for (let node = el.parentElement; box && node && node !== document.documentElement; node = node.parentElement) {
    if (clipsOverflow(node)) box = intersection(box, node.getBoundingClientRect());
  }
  return box;
}

function overlappingControls(): LayoutMeasurements['overlappingControls'] {
  const found: LayoutMeasurements['overlappingControls'] = [];
  for (const [area, query] of BAR_AREAS) {
    for (const root of document.querySelectorAll(query)) {
      if (!shown(root)) continue;
      const controls = [...root.querySelectorAll(BAR_CONTROL_QUERY)]
        .filter(shown)
        .map((el) => [el, visibleBox(el)] as const)
        .filter((c): c is readonly [Element, Box] => c[1] !== null);
      for (let i = 0; i < controls.length; i++) {
        for (let j = i + 1; j < controls.length; j++) {
          const [a, boxA] = controls[i];
          const [b, boxB] = controls[j];
          if (a.contains(b) || b.contains(a)) continue;
          const overlap = intersection(boxA, boxB);
          if (overlap) {
            found.push({
              a: target(a),
              b: target(b),
              area,
              overlapPx: { width: Math.round(overlap.width), height: Math.round(overlap.height) },
            });
          }
        }
      }
    }
  }
  return found;
}

export function containerName(el: HTMLElement): string | null {
  if (el.dataset.testid) return el.dataset.testid;
  if (el.hasAttribute('data-q-dialog-body')) return 'dialog-body';
  if (el.dataset.qSlot) return el.dataset.qSlot;
  return el.classList[0] ?? null;
}

/**
 * True when `el` is an interactive control whose disabled styling (dimmed opacity or `not-allowed`
 * cursor) must match its `:disabled` / `aria-disabled="true"` state. Non-interactive wrapper
 * containers (such as `.optSubs` around individually dimmed rows) are excluded.
 */
export function isDisabledParityTarget(el: Element): boolean {
  return el.matches(INTERACTIVE_CONTROL_QUERY);
}

function belowFoldControls(roots: HTMLElement[]): LayoutMeasurements['belowFoldControls'] {
  const found: LayoutMeasurements['belowFoldControls'] = [];
  for (const root of roots) {
    for (const el of root.querySelectorAll<HTMLElement>(FOLD_CONTROL_QUERY)) {
      if (el.closest('[data-q-dialog-footer], [data-q-dialog-dismiss]')) continue;
      if (el.matches(DISABLED_QUERY) || !shown(el)) continue;
      let clip: HTMLElement | null = null;
      let clipBottom = innerHeight;
      walkOverflowAncestors(el, (node, style) => {
        if (style.overflowY === 'visible') return;
        const bottom = node.getBoundingClientRect().bottom;
        if (bottom < clipBottom) {
          clip = node;
          clipBottom = bottom;
        }
      });
      const bottom = el.getBoundingClientRect().bottom;
      if (bottom > clipBottom + 1) {
        found.push({
          ...target(el),
          container: clip ? containerName(clip) : null,
          hiddenPx: Math.round(bottom - clipBottom),
          containerScrollable: clip ? scrollsY(clip) : false,
        });
      }
    }
  }
  return found;
}

/** The computed properties that say whether a box centres its content. */
export type CentringStyle = Pick<
  CSSStyleDeclaration,
  'display' | 'flexDirection' | 'justifyContent' | 'justifyItems' | 'alignItems' | 'alignContent' | 'textAlign'
>;

/**
 * The axes on which a control declares its content centred: flex or grid centring, centred text,
 * and a native `<button>`, which centres its content vertically on its own.
 */
export function centringAxes(style: CentringStyle, nativeButton: boolean): { x: boolean; y: boolean } {
  const centre = (value: string) => /(^|\s)center$/.test(value);
  if (style.display.includes('flex')) {
    const row = !style.flexDirection.startsWith('column');
    const main = centre(style.justifyContent);
    const cross = centre(style.alignItems);
    return row ? { x: main, y: cross } : { x: cross, y: main };
  }
  if (style.display.includes('grid')) {
    return {
      x: centre(style.justifyContent) || centre(style.justifyItems),
      y: centre(style.alignContent) || centre(style.alignItems),
    };
  }
  return { x: style.textAlign === 'center', y: nativeButton };
}

/** How far the centre of everything in `content` sits from the centre of `frame`; `null` when nothing shows. */
export function centreOffset(frame: Box, content: readonly Box[]): { dx: number; dy: number } | null {
  if (content.length === 0) return null;
  const left = Math.min(...content.map((b) => b.left));
  const right = Math.max(...content.map((b) => b.right));
  const top = Math.min(...content.map((b) => b.top));
  const bottom = Math.max(...content.map((b) => b.bottom));
  return {
    dx: (left + right - frame.left - frame.right) / 2,
    dy: (top + bottom - frame.top - frame.bottom) / 2,
  };
}

/** The element's own box, before a transform: a turning spinner's bounds grow as it turns. */
function layoutBox(el: Element, style: CSSStyleDeclaration): Box {
  const r = el.getBoundingClientRect();
  if (style.transform === 'none' || !(el instanceof HTMLElement)) return r;
  const cx = (r.left + r.right) / 2;
  const cy = (r.top + r.bottom) / 2;
  const w = el.offsetWidth / 2;
  const h = el.offsetHeight / 2;
  return { left: cx - w, top: cy - h, right: cx + w, bottom: cy + h };
}

function paintsItself(style: CSSStyleDeclaration): boolean {
  const bg = parseCssColor(style.backgroundColor);
  return (
    (bg !== null && bg[3] > 0) ||
    style.backgroundImage !== 'none' ||
    Number.parseFloat(style.borderTopWidth) > 0 ||
    Number.parseFloat(style.borderLeftWidth) > 0
  );
}

/**
 * The boxes a reader sees inside a control, each cut by the overflow that clips it: text (by its
 * glyph run, never a padded wrapper), icons and images, and boxes that paint their own background
 * or border (a spinner, a chip). Empty slots, hidden elements and absolutely placed corner badges
 * count for nothing. A ribbon label counts as its whole two-line slot, which keeps icons aligned
 * while centring the words independently.
 */
function visibleContent(control: HTMLElement, frame: Box): Box[] {
  const found: Box[] = [];
  const add = (box: Box, clip: Box) => {
    const cut = intersection(box, clip);
    if (cut) found.push(cut);
  };
  const walk = (node: Element, clip: Box) => {
    for (const child of node.childNodes) {
      if (child.nodeType === Node.TEXT_NODE) {
        const text = child.textContent ?? '';
        const start = text.search(/\S/);
        if (start < 0 || !node.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) continue;
        const range = document.createRange();
        range.setStart(child, start);
        range.setEnd(child, text.trimEnd().length);
        for (const rect of range.getClientRects()) add(rect, clip);
        continue;
      }
      if (!(child instanceof Element)) continue;
      const style = getComputedStyle(child);
      if (style.position === 'absolute' || style.position === 'fixed') continue;
      if (!child.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true })) continue;
      const box = layoutBox(child, style);
      if (child instanceof SVGSVGElement || child.matches('img, canvas, video, [data-q-slot="ribbon-label"]')) {
        add(box, clip);
        continue;
      }
      const fillsControl =
        box.right - box.left >= (frame.right - frame.left) * 0.9 &&
        box.bottom - box.top >= (frame.bottom - frame.top) * 0.9;
      if (paintsItself(style) && !fillsControl) add(box, clip);
      walk(child, style.overflowX === 'visible' ? clip : (intersection(box, clip) ?? clip));
    }
  };
  walk(control, frame);
  return found;
}

/**
 * The element whose computed style decides the centring: the control, or a flex or grid wrapper
 * that is its only child and spans its width.
 */
function centringBox(control: HTMLElement): HTMLElement {
  let box = control;
  for (let depth = 0; depth < 3; depth++) {
    const children = [...box.children].filter((c) => !/absolute|fixed/.test(getComputedStyle(c).position));
    const hasText = [...box.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && n.textContent?.trim());
    const only = children[0];
    if (children.length !== 1 || hasText || !(only instanceof HTMLElement)) break;
    const display = getComputedStyle(only).display;
    if (!display.includes('flex') && !display.includes('grid')) break;
    if (Math.abs(only.getBoundingClientRect().width - box.clientWidth) > 2) break;
    box = only;
  }
  return box;
}

function offCentreControls(): LayoutMeasurements['offCentreControls'] {
  const found: LayoutMeasurements['offCentreControls'] = [];
  for (const el of document.querySelectorAll<HTMLElement>(CENTRED_CONTROL_QUERY)) {
    if (!shown(el) || el.closest('[inert]') || el.scrollWidth > el.clientWidth + 1) continue;
    const r = el.getBoundingClientRect();
    if (!overlaps(r, new DOMRect(0, 0, innerWidth, innerHeight))) continue;
    const axes = centringAxes(getComputedStyle(centringBox(el)), el instanceof HTMLButtonElement);
    if (!axes.x && !axes.y) continue;
    const left = r.left + el.clientLeft;
    const top = r.top + el.clientTop;
    const frame = { left, top, right: left + el.clientWidth, bottom: top + el.clientHeight };
    const offset = centreOffset(frame, visibleContent(el, frame));
    if (!offset) continue;
    const dx = axes.x ? offset.dx : 0;
    const dy = axes.y ? offset.dy : 0;
    if (Math.abs(dx) > OFF_CENTRE_TOLERANCE_PX || Math.abs(dy) > OFF_CENTRE_TOLERANCE_PX) {
      found.push({ ...target(el), dx: Math.round(dx * 10) / 10, dy: Math.round(dy * 10) / 10 });
    }
  }
  return found;
}

/**
 * The modal layer a pointer can reach: the last visible one in document order. A lightbox mounts
 * after the dialog it opens from, so that dialog's controls are out of reach by design and do not
 * count as occluded.
 */
export function topModalLayer<T>(
  layers: readonly T[],
  isShown: (layer: T) => boolean,
): T | undefined {
  return layers.filter(isShown).at(-1);
}

/** Layout facts about the current page, read from the DOM in one pass and without side effects. */
export function measureLayout(): LayoutMeasurements {
  const root = document.documentElement;

  const clippedControls: LayoutMeasurements['clippedControls'] = [];
  for (const el of document.querySelectorAll<HTMLElement>(CONTROL_QUERY)) {
    if (!shown(el) || el.clientWidth === 0) continue;
    const lines = el.dataset.qSlot === 'ribbon-label' ? lineCount(el) : 1;
    // A label cut inside the control (an ellipsis on its value) is the control's content cut too.
    const cut = el.scrollWidth > el.clientWidth + 1 && !el.matches(USER_TEXT_QUERY) ? el : truncatedPart(el);
    const reason = cut ? 'content' : lines > 2 ? 'wrap' : cutByViewport(el) ? 'viewport' : null;
    if (reason) {
      clippedControls.push({
        ...target(el),
        reason,
        scrollWidth: (cut ?? el).scrollWidth,
        clientWidth: (cut ?? el).clientWidth,
        lines,
      });
    }
  }

  const horizontalOverflows: LayoutMeasurements['horizontalOverflows'] = [];
  for (const el of [root, ...document.querySelectorAll<HTMLElement>(SCROLLER_QUERY)]) {
    if (el !== root && !shown(el)) continue;
    if (el.scrollWidth > el.clientWidth + 1 && !scrollsByDesign(el.dataset.qSlot)) {
      horizontalOverflows.push({
        ...(el === root ? { testId: 'document', tag: 'html', text: '' } : target(el)),
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
      });
    }
  }

  const layers = [...document.querySelectorAll<HTMLElement>(MODAL_LAYER_QUERY)].filter(shown);
  const topLayer = topModalLayer(layers, (el) => !el.closest('[inert]'));
  // Measure the formatted number in its own font. Even 1px can hide part of a digit.
  // Editors can scroll while typing. Only check plain prose directly inside the dialog body.
  const numbers = '[data-q-slot="number-input"] input:not(:focus, [type="hidden"])';
  const scope = topLayer ? numbers + ', [data-q-dialog-body] > p' : numbers;
  for (const el of (topLayer ?? document).querySelectorAll<HTMLElement>(scope)) {
    const { scrollWidth, clientWidth } = el;
    if (!clientWidth || scrollWidth <= clientWidth || !shown(el)) continue;
    if (el.closest('[inert], [aria-hidden="true"], ' + USER_TEXT_QUERY)) continue;
    const box = visibleBox(el);
    if (!box || !intersection(box, { left: 0, top: 0, right: innerWidth, bottom: innerHeight })) continue;
    if (el instanceof HTMLInputElement) {
      clippedControls.push({ ...target(el), reason: 'content', lines: 1, scrollWidth, clientWidth });
    } else {
      if (el.childElementCount || el.isContentEditable || scrollWidth <= clientWidth + 1) continue;
      const style = getComputedStyle(el);
      if (isScrollableOverflow(style.overflowX) || style.textOverflow === 'ellipsis') continue;
      horizontalOverflows.push({ ...target(el), scrollWidth, clientWidth });
    }
  }

  const dialogs = layers.filter((el) => el.matches(MODAL_QUERY));
  const modalSet = new Set<Element>(dialogs);
  const panels = [...document.querySelectorAll<HTMLElement>(PANEL_QUERY)].filter(
    (el) => shown(el) && !modalSet.has(el) && !dialogs.some((d) => d.contains(el)),
  );
  const openDialogs = [
    ...dialogs.map((el) => ['modal', el] as const),
    ...panels.map((el) => ['panel', el] as const),
  ].map(([kind, dialog]) => {
    const body = dialog.querySelector<HTMLElement>('[data-q-dialog-body]') ?? dialog;
    const scroller = [body, ...dialog.querySelectorAll<HTMLElement>('*')].find((el) => scrollsY(el) && shown(el));
    const footer = dialog.querySelector<HTMLElement>('[data-q-dialog-footer]');
    return {
      testId: dialog.dataset.testid ?? null,
      kind,
      scrollable: scroller !== undefined,
      bottomPaddingPx: Number.parseFloat(getComputedStyle(scroller ?? body).paddingBottom),
      footerVisible: footer ? shown(footer) && inViewport(footer.getBoundingClientRect()) : null,
    };
  });

  const disabledParityIssues: LayoutMeasurements['disabledParityIssues'] = [];
  for (const el of document.querySelectorAll<HTMLElement>(DISABLED_QUERY)) {
    // Busy buttons stay at full opacity with cursor: progress so the active spinner stays legible.
    if (!shown(el) || !isDisabledParityTarget(el) || el.getAttribute('aria-busy') === 'true') continue;
    const opacity = effectiveOpacity(el);
    const cursor = getComputedStyle(el).cursor;
    if (opacity >= 0.99 && cursor !== 'not-allowed') {
      disabledParityIssues.push({ ...target(el), opacity, cursor });
    }
  }

  const overlayOverlaps: LayoutMeasurements['overlayOverlaps'] = [];
  const overlays = [...document.querySelectorAll<HTMLElement>(OVERLAY_QUERY)].filter(shown);
  if (topLayer) {
    const targets = [
      ['footer', topLayer.querySelector('[data-q-dialog-footer]')],
      ['dismiss', topLayer.querySelector('[data-q-dialog-dismiss]')],
      ...[...topLayer.querySelectorAll('[data-agent-watch]')].map((el) => ['watch', el] as const),
    ] as const;
    for (const [kind, el] of targets) {
      if (!el || !shown(el)) continue;
      const rect = el.getBoundingClientRect();
      // A toast over empty footer space blocks nothing, so it counts only over a footer control.
      const footerControls =
        kind === 'footer'
          ? [...el.querySelectorAll(FOOTER_CONTROL_QUERY)].filter(shown).map((c) => c.getBoundingClientRect())
          : [rect];
      for (const overlay of overlays) {
        const box = overlay.getBoundingClientRect();
        const hit = overlay.matches(TOAST_QUERY) ? footerControls.some((r) => overlaps(box, r)) : overlaps(box, rect);
        if (hit) {
          overlayOverlaps.push({
            overlay:
              overlay.dataset.testid ?? overlay.closest<HTMLElement>('[data-testid]')?.dataset.testid ?? null,
            dialog: topLayer.dataset.testid ?? null,
            target: kind,
          });
        }
      }
    }
  }

  const occludedControls: LayoutMeasurements['occludedControls'] = [];
  for (const el of (topLayer ?? document).querySelectorAll<HTMLElement>(OCCLUSION_QUERY)) {
    if (!shown(el) || el.matches(DISABLED_QUERY) || el.closest('[inert]')) continue;
    const r = el.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    if (cx < 0 || cy < 0 || cx >= innerWidth || cy >= innerHeight || scrolledAway(el, cx, cy)) continue;
    const clipper = nonScrollableClipper(el, cx, cy);
    if (clipper) {
      occludedControls.push({ ...target(el), coveredBy: target(clipper) });
      continue;
    }
    const hit = document.elementFromPoint(cx, cy);
    if (hit && hit !== el && !el.contains(hit) && !hit.contains(el)) {
      occludedControls.push({ ...target(el), coveredBy: target(hit) });
    }
  }

  return {
    viewport: { width: innerWidth, height: innerHeight, devicePixelRatio },
    theme: root.dataset.theme ?? null,
    locale: root.lang || null,
    clippedControls,
    horizontalOverflows,
    openDialogs,
    belowFoldControls: belowFoldControls(topLayer ? [topLayer] : panels),
    contrastIssues: contrastIssues(topLayer),
    disabledParityIssues,
    overlayOverlaps,
    overlappingControls: overlappingControls(),
    occludedControls,
    offCentreControls: offCentreControls(),
  };
}
