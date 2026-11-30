import { PERSISTENT_OVERLAY_QUERY } from './QOverlays';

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
    /** `content`: wider than its box; `wrap`: a ribbon label on more than one line; `viewport`: cut by the window edge. */
    reason: 'content' | 'wrap' | 'viewport';
    scrollWidth: number;
    clientWidth: number;
    lines: number;
  })[];
  horizontalOverflows: (AuditTarget & { scrollWidth: number; clientWidth: number })[];
  openDialogs: {
    testId: string | null;
    scrollable: boolean;
    bottomPaddingPx: number;
    /** `null` when the dialog has no footer. */
    footerVisible: boolean | null;
  }[];
  contrastIssues: (AuditTarget & {
    ratio: number;
    required: number;
    color: string;
    background: string;
  })[];
  disabledParityIssues: (AuditTarget & { opacity: number; cursor: string })[];
  overlayOverlaps: { overlay: string | null; dialog: string | null; target: 'footer' | 'dismiss' }[];
  /** Enabled on-screen controls whose center hit-tests to an unrelated element. Only the top dialog's controls when one is open. */
  occludedControls: (AuditTarget & { coveredBy: AuditTarget })[];
}

type Rgba = [number, number, number, number];

const CONTROL_QUERY = 'button, [role="button"], [role="tab"], label, [data-q-slot="ribbon-label"]';
const SCROLLER_QUERY = '[role="toolbar"], [data-q-slot="ribbon-toolbar"], [data-q-slot="tabs-list"]';
const CONTRAST_ROOT_QUERY =
  '[data-testid="top-bar"], [data-q-slot="ribbon-toolbar"], [data-testid="status-bar"], [data-q-slot="dialog"], ' +
  '[data-testid="left-pane"], aside, [data-testid="craft-inspector"]';
const DISABLED_QUERY = ':disabled, [aria-disabled="true"]';
const TOAST_QUERY = '[data-testid="toast-stack"] > *';
const OVERLAY_QUERY = `${PERSISTENT_OVERLAY_QUERY}, [data-testid="hover-tooltip"], ${TOAST_QUERY}`;
const OCCLUSION_QUERY = 'button, [role="button"], [role="tab"]';
const FOOTER_CONTROL_QUERY = 'button, a, input, select, [role="button"]';

/** Parses the `rgb()`/`rgba()` form `getComputedStyle` returns for sRGB colors; other spaces give `null`. */
export function parseCssColor(value: string): Rgba | null {
  const m = /^rgba?\(([^)]+)\)$/.exec(value.trim());
  if (!m) return null;
  const parts = m[1].split(/[\s,/]+/).filter(Boolean).map(Number);
  if (parts.length < 3 || parts.some((n) => !Number.isFinite(n))) return null;
  return [parts[0], parts[1], parts[2], parts[3] ?? 1];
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
  const lin = (c: number) => {
    const s = c / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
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

function overlaps(a: DOMRect, b: DOMRect): boolean {
  return Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 &&
    Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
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

/** The point is outside an ancestor that clips its overflow, so the element is scrolled out of view there. */
function scrolledAway(el: Element, x: number, y: number): boolean {
  for (let node = el.parentElement; node && node !== document.documentElement; node = node.parentElement) {
    const style = getComputedStyle(node);
    if (style.overflowX === 'visible' && style.overflowY === 'visible') continue;
    const r = node.getBoundingClientRect();
    if (x < r.left || x >= r.right || y < r.top || y >= r.bottom) return true;
  }
  return false;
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

function contrastIssues(): LayoutMeasurements['contrastIssues'] {
  const texts = new Set<HTMLElement>();
  for (const root of document.querySelectorAll(CONTRAST_ROOT_QUERY)) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node.textContent?.trim() && node.parentElement) texts.add(node.parentElement);
    }
  }
  const issues: LayoutMeasurements['contrastIssues'] = [];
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
  return issues;
}

/** Layout facts about the current page, read from the DOM in one pass and without side effects. */
export function measureLayout(): LayoutMeasurements {
  const root = document.documentElement;

  const clippedControls: LayoutMeasurements['clippedControls'] = [];
  for (const el of document.querySelectorAll<HTMLElement>(CONTROL_QUERY)) {
    if (!shown(el) || el.clientWidth === 0) continue;
    const lines = el.dataset.qSlot === 'ribbon-label' ? lineCount(el) : 1;
    const reason =
      el.scrollWidth > el.clientWidth + 1 ? 'content' : lines > 1 ? 'wrap' : cutByViewport(el) ? 'viewport' : null;
    if (reason) {
      clippedControls.push({
        ...target(el),
        reason,
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
        lines,
      });
    }
  }

  const horizontalOverflows: LayoutMeasurements['horizontalOverflows'] = [];
  for (const el of [root, ...document.querySelectorAll<HTMLElement>(SCROLLER_QUERY)]) {
    if (el !== root && !shown(el)) continue;
    if (el.scrollWidth > el.clientWidth + 1) {
      horizontalOverflows.push({
        ...(el === root ? { testId: 'document', tag: 'html', text: '' } : target(el)),
        scrollWidth: el.scrollWidth,
        clientWidth: el.clientWidth,
      });
    }
  }

  const dialogs = [...document.querySelectorAll<HTMLElement>('[data-q-slot="dialog"]')].filter(shown);
  const openDialogs = dialogs.map((dialog) => {
    const body = dialog.querySelector<HTMLElement>('[data-q-dialog-body]') ?? dialog;
    const footer = dialog.querySelector<HTMLElement>('[data-q-dialog-footer]');
    return {
      testId: dialog.dataset.testid ?? null,
      scrollable: body.scrollHeight > body.clientHeight + 1,
      bottomPaddingPx: Number.parseFloat(getComputedStyle(body).paddingBottom),
      footerVisible: footer ? shown(footer) && inViewport(footer.getBoundingClientRect()) : null,
    };
  });

  const disabledParityIssues: LayoutMeasurements['disabledParityIssues'] = [];
  for (const el of document.querySelectorAll<HTMLElement>(DISABLED_QUERY)) {
    if (!shown(el)) continue;
    const opacity = effectiveOpacity(el);
    const cursor = getComputedStyle(el).cursor;
    if (opacity >= 0.99 && cursor !== 'not-allowed') {
      disabledParityIssues.push({ ...target(el), opacity, cursor });
    }
  }

  const overlayOverlaps: LayoutMeasurements['overlayOverlaps'] = [];
  const overlays = [...document.querySelectorAll<HTMLElement>(OVERLAY_QUERY)].filter(shown);
  for (const dialog of dialogs) {
    const targets = [
      ['footer', dialog.querySelector('[data-q-dialog-footer]')],
      ['dismiss', dialog.querySelector('[data-q-dialog-dismiss]')],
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
            overlay: overlay.dataset.testid ?? null,
            dialog: dialog.dataset.testid ?? null,
            target: kind,
          });
        }
      }
    }
  }

  const occludedControls: LayoutMeasurements['occludedControls'] = [];
  const topDialog = dialogs.at(-1);
  for (const el of (topDialog ?? document).querySelectorAll<HTMLElement>(OCCLUSION_QUERY)) {
    if (!shown(el) || el.matches(DISABLED_QUERY)) continue;
    const r = el.getBoundingClientRect();
    const cx = r.left + r.width / 2;
    const cy = r.top + r.height / 2;
    if (cx < 0 || cy < 0 || cx >= innerWidth || cy >= innerHeight || scrolledAway(el, cx, cy)) continue;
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
    contrastIssues: contrastIssues(),
    disabledParityIssues,
    overlayOverlaps,
    occludedControls,
  };
}
