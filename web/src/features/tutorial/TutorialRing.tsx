import { type RefObject, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { type StudioStore, useStudioShallow } from '@/state/studioStore';
import {
  dialogExitButton,
  scrollElementIntoContainer,
  type TrackedBox,
  useTopLayer,
  useTrackedRect,
} from '@/ui';
import { topModalDialog } from './dialogPresence';
import type { TutorialSlice } from './steps';
import { useTutorial } from './TutorialRuntime';
import { RingFrame } from './tutorialView';

function ringSlice(s: StudioStore): TutorialSlice {
  return {
    structure: s.structure,
    activeSpreadPage: s.activeSpreadPage,
    previewSpreadPage: s.previewSpreadPage,
    canvasView: s.canvasView,
    activeChapter: s.activeChapter,
    textDrafts: s.textDrafts,
    smartTypographyCount: s.smartTypographyCount,
    rightToolPanel: s.rightToolPanel,
    ribbonTab: s.ribbonTab,
    ribbonSheetOpen: s.ribbonSheetOpen,
    activeModal: s.activeModal,
    volumeSettings: s.volumeSettings,
    compileState: s.compileState,
    diagnostics: s.diagnostics,
    typographyPending: s.typographyPending,
    inspectorOpen: s.inspectorOpen,
    inspectorOpenSections: s.inspectorOpenSections,
    imposedOutput: s.imposedOutput,
    exportPreflight: s.exportPreflight,
    exportedImposedPdfCount: s.exportedImposedPdfCount,
  };
}

function shownAndEnabled(el: Element): el is HTMLElement {
  if (!(el instanceof HTMLElement) || el.matches(':disabled, [aria-disabled="true"]')) return false;
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return false;
  return typeof el.checkVisibility !== 'function' || el.checkVisibility({ visibilityProperty: true });
}

/** The open modal as the ring sees it. */
export interface RingModal<E> {
  contains: (el: E) => boolean;
  /** A confirmation (`data-q-confirm`) or an alert dialog. */
  confirmation: boolean;
  /** The control that leaves the modal. */
  exit: () => E | null;
}

/**
 * Where the ring goes. A target behind an open modal cannot be touched, so the modal's own exit
 * takes the ring until it closes; a confirmation the row did not ask for gets no ring at all,
 * since its primary button is the destructive or replacing choice.
 */
export function chooseRing<E>(target: E | null, modal: RingModal<E> | null): E | null {
  if (!modal || (target !== null && modal.contains(target))) return target;
  return modal.confirmation ? null : modal.exit();
}

function firstShown(testIds: readonly string[]): HTMLElement | null {
  for (const id of testIds) {
    for (const el of document.querySelectorAll(`[data-testid="${CSS.escape(id)}"]`)) {
      if (shownAndEnabled(el)) return el;
    }
  }
  return null;
}

/** The first shown, enabled control among `testIds`, placed by `chooseRing`. */
export function resolveRingTarget(testIds: readonly string[]): HTMLElement | null {
  const dialog = topModalDialog();
  return chooseRing(
    firstShown(testIds),
    dialog && {
      contains: (el) => dialog.contains(el),
      confirmation: dialog.matches('[role="alertdialog"], [data-q-confirm="true"]'),
      exit: () => dialogExitButton(dialog),
    },
  );
}

/** Splits a CSS box-shadow value at top-level commas (outside rgb()/color-mix() parens). */
export function splitShadowLayers(shadow: string): string[] {
  const trimmed = shadow.trim();
  if (!trimmed || trimmed === 'none') return [];
  const layers: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];
    if (ch === '(') depth += 1;
    else if (ch === ')') depth = Math.max(0, depth - 1);
    else if (ch === ',' && depth === 0) {
      layers.push(trimmed.slice(start, i).trim());
      start = i + 1;
    }
  }
  layers.push(trimmed.slice(start).trim());
  return layers.filter(Boolean);
}

/** True when a focused tutorial target itself paints a visible outward Halo focus shadow. */
export function hasOutwardFocusHalo(el: Element | null): boolean {
  if (!el || !el.isConnected) return false;
  const focusEl = el.matches(':focus-visible') ? el : el.querySelector(':focus-visible');
  if (!focusEl) return false;
  // Inspect the actual focused element's shadow; ignore plain elevation shadows with non-zero offsets.
  const shadow = getComputedStyle(focusEl).boxShadow;
  const layers = splitShadowLayers(shadow);
  return layers.some(
    (layer) =>
      !/\binset\b/i.test(layer) &&
      !/rgba\(\s*0,\s*0,\s*0,\s*0\s*\)|transparent/i.test(layer) &&
      /\b0px\s+0px\s+\d+(?:\.\d+)?px\s+[1-9]\d*(?:\.\d+)?px/.test(layer),
  );
}

const GLIDE_MS = 320;
/** A ring that left its target longer ago than this starts fresh at the next one. */
const GLIDE_WINDOW_MS = 2000;

/**
 * Moves a ring that changed target from the old target's box to the new one, so the eye follows
 * it instead of losing it, and holds its landing ping until it arrives. Only a change of `key`
 * glides; a target that scrolls or resizes keeps its ring in step. Reduced motion jumps.
 */
export function useRingGlide(ringRef: RefObject<HTMLElement | null>, box: TrackedBox | null, key: string | null) {
  const last = useRef<{ key: string; box: TrackedBox; leftAt: number | null } | null>(null);
  useLayoutEffect(() => {
    const el = ringRef.current;
    if (!box || key === null || !el) {
      if (last.current && last.current.leftAt === null) last.current.leftAt = performance.now();
      return;
    }
    const prev = last.current;
    last.current = { key, box, leftAt: null };
    if (!prev || prev.key === key) return;
    if (prev.leftAt !== null && performance.now() - prev.leftAt > GLIDE_WINDOW_MS) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const frame = (b: TrackedBox) => ({
      top: `${b.top}px`,
      left: `${b.left}px`,
      width: `${b.width}px`,
      height: `${b.height}px`,
    });
    el.style.setProperty('--ring-ping-delay', `${GLIDE_MS}ms`);
    el.animate([frame(prev.box), frame(box)], {
      duration: GLIDE_MS,
      easing: 'cubic-bezier(0.2, 0.8, 0.2, 1)',
    });
  }, [ringRef, box, key]);
}

/** A box edge as `getBoundingClientRect` reports it. */
export interface EdgeBox {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** One corner's horizontal and vertical radius, from a computed `border-*-radius` value. */
function cornerRadius(value: string, width: number, height: number): [number, number] {
  const parts = value.trim().split(/\s+/);
  const length = (part: string | undefined, side: number) => {
    if (!part) return 0;
    const n = Number.parseFloat(part);
    if (!Number.isFinite(n) || n <= 0) return 0;
    return part.endsWith('%') ? (n / 100) * side : n;
  };
  return [length(parts[0], width), length(parts[1] ?? parts[0], height)];
}

/**
 * The ring's `border-radius`, concentric with the target's own corners: each corner keeps the
 * target's used radius (percentages resolved, oversized pill radii scaled down as CSS does) and
 * grows by the ring's inset on that side, so the outline never clips a rounded control. A square
 * corner stays square. Corners are given in CSS order: top-left, top-right, bottom-right,
 * bottom-left.
 */
export function ringRadius(
  target: EdgeBox,
  ring: TrackedBox,
  corners: readonly [string, string, string, string],
): string {
  const w = target.right - target.left;
  const h = target.bottom - target.top;
  if (w <= 0 || h <= 0) return '0px';
  const [tl, tr, br, bl] = corners.map((c) => cornerRadius(c, w, h));
  const fit = (side: number, a: number, b: number) => (a + b > side ? side / (a + b) : 1);
  const scale = Math.min(
    fit(w, tl[0], tr[0]),
    fit(w, bl[0], br[0]),
    fit(h, tl[1], bl[1]),
    fit(h, tr[1], br[1]),
  );
  const inset = {
    left: Math.max(0, target.left - ring.left),
    top: Math.max(0, target.top - ring.top),
    right: Math.max(0, ring.left + ring.width - target.right),
    bottom: Math.max(0, ring.top + ring.height - target.bottom),
  };
  const grow = ([rx, ry]: [number, number], dx: number, dy: number) => {
    const x = rx * scale;
    const y = ry * scale;
    if (x <= 0 || y <= 0) return '0px 0px';
    return `${round(x + dx)}px ${round(y + dy)}px`;
  };
  const corner = [
    grow(tl, inset.left, inset.top),
    grow(tr, inset.right, inset.top),
    grow(br, inset.right, inset.bottom),
    grow(bl, inset.left, inset.bottom),
  ].map((c) => c.split(' '));
  return `${corner.map((c) => c[0]).join(' ')} / ${corner.map((c) => c[1]).join(' ')}`;
}

function round(n: number): number {
  return Math.round(n * 100) / 100;
}

/** Gives the ring its target's corner shape whenever the ring's box changes. */
function useRingShape(
  ringRef: RefObject<HTMLElement | null>,
  targetRef: RefObject<Element | null>,
  box: TrackedBox | null,
) {
  useLayoutEffect(() => {
    const ring = ringRef.current;
    const target = targetRef.current;
    if (!ring || !target || !box) return;
    const cs = getComputedStyle(target);
    ring.style.borderRadius = ringRadius(target.getBoundingClientRect(), box, [
      cs.borderTopLeftRadius,
      cs.borderTopRightRadius,
      cs.borderBottomRightRadius,
      cs.borderBottomLeftRadius,
    ]);
  }, [ringRef, targetRef, box]);
}

/**
 * Rings the control the current row asks for. It has no content, takes no clicks, and sits in
 * the top layer, so it shows on controls inside dialogs and full-screen sheets too.
 */
export function TutorialRing() {
  const { step, state, ringOn, phone, arrivalKey } = useTutorial();
  const slice = useStudioShallow(ringSlice);
  const row = ringOn && step ? (step.rows[state.latched] ?? null) : null;
  const testIds = row ? row.ring(slice, { phone }) : [];
  const key = row && testIds.length > 0 ? `${arrivalKey}:${row.id}:${testIds.join(' ')}` : null;
  const ringRef = useRef<HTMLDivElement | null>(null);
  const targetRef = useRef<Element | null>(null);
  const [focusOutside, setFocusOutside] = useState(false);
  // The ring keeps its target scrolled into view inside its own scroller (a dialog that opens
  // may reset its scroll after the first measure) until the learner wheels, touches, clicks or
  // types; from then on the learner owns the scroll for this row.
  const ownedRef = useRef<string | null>(null);
  useEffect(() => {
    if (key === null) {
      targetRef.current = null;
      return;
    }
    const own = () => {
      ownedRef.current = key;
    };
    const syncFocus = () => {
      setFocusOutside(hasOutwardFocusHalo(targetRef.current));
    };
    const events = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    for (const type of events) window.addEventListener(type, own, { capture: true, passive: true });
    const focusEvents = ['focusin', 'focusout', 'keydown', 'pointerdown'] as const;
    for (const type of focusEvents) window.addEventListener(type, syncFocus, { capture: true, passive: true });
    return () => {
      for (const type of events) window.removeEventListener(type, own, { capture: true });
      for (const type of focusEvents) window.removeEventListener(type, syncFocus, { capture: true });
    };
  }, [key]);
  const box = useTrackedRect(
    key,
    () => {
      const target = resolveRingTarget(testIds);
      targetRef.current = target;
      return target;
    },
    {
      ignore: ringRef,
      onResolve: (el) => {
        targetRef.current = el;
        setFocusOutside(hasOutwardFocusHalo(el));
        if (ownedRef.current !== key) scrollElementIntoContainer(el, { block: 'center', inline: 'nearest' });
      },
    },
  );
  useTopLayer(ringRef, box !== null, 1);
  useRingGlide(ringRef, box, key);
  useRingShape(ringRef, targetRef, box);
  return box ? <RingFrame ref={ringRef} box={box} focusOutside={focusOutside} /> : null;
}
