import { type RefObject, useEffect, useLayoutEffect, useRef } from 'react';
import { type StudioStore, useStudioShallow } from '@/state/studioStore';
import {
  dialogExitButton,
  scrollElementIntoContainer,
  type TrackedBox,
  useTopLayer,
  useTrackedRect,
} from '@/ui';
import { topModalDialog } from './dialogPresence';
import { fitRing, useRingRepeat } from './ringFit';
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
    inspectorNudgeState: s.inspectorNudgeState,
    imposedOutput: s.imposedOutput,
    impositionPending: s.impositionPending,
    reimposeOwed: s.reimposeOwed,
    exportPreflight: s.exportPreflight,
    exportedImposedPdfCount: s.exportedImposedPdfCount,
    spotlight: s.spotlight,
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
      // In a combobox, Enter runs the selected option. Keep guiding the learner to
      // the search field until the requested command is the one Enter would run.
      if (el.matches('[role="option"][aria-selected="false"]')) continue;
      if (shownAndEnabled(el)) return el;
    }
  }
  return null;
}

/** The first shown, enabled control among `testIds`, placed by `chooseRing`. */
export function resolveRingTarget(testIds: readonly string[]): HTMLElement | null {
  const target = firstShown(testIds);
  // The phone ribbon leaves the header interactive, but its scrim intercepts
  // the canvas. The navigation drawer likewise covers a page turn.
  const dialog = topModalDialog() ??
    document.querySelector<HTMLElement>('[data-testid="left-pane-drawer"]') ??
    (target?.closest('[data-testid="top-bar"]') ? null : document.getElementById('phone-ribbon-sheet'));
  return chooseRing(
    target,
    dialog && {
      contains: (el) => dialog.contains(el),
      confirmation: dialog.matches('[role="alertdialog"], [data-q-confirm="true"]'),
      exit: () => dialogExitButton(dialog) ?? dialog.querySelector<HTMLElement>('[data-testid="left-pane-close"]'),
    },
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
export function useRingGlide(
  ringRef: RefObject<HTMLElement | null>,
  box: TrackedBox | null,
  rowKey: string | null,
  targetRef: RefObject<Element | null>,
) {
  const last = useRef<{ key: string; box: TrackedBox; leftAt: number | null } | null>(null);
  useLayoutEffect(() => {
    const el = ringRef.current;
    if (!box || rowKey === null || !el) {
      if (last.current && last.current.leftAt === null) last.current.leftAt = performance.now();
      return;
    }
    // A row can move the guide from a section tab to a field or from search to its result.
    const key = `${rowKey}:${targetRef.current?.getAttribute('data-testid')}`;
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
  }, [ringRef, box, rowKey, targetRef]);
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
    ring.toggleAttribute(
      'data-filled',
      target.matches('[data-q-variant="primary"], [data-q-variant="ribbonPrimary"]'),
    );
    ring.style.borderRadius = ringRadius(target.getBoundingClientRect(), box, [
      cs.borderTopLeftRadius,
      cs.borderTopRightRadius,
      cs.borderBottomRightRadius,
      cs.borderBottomLeftRadius,
    ]);
    // Keep keyboard focus intact. When it already draws the frame, only play the guide's ping.
    const syncFocus = () => {
      ring.toggleAttribute('data-focus-frame', target.matches(':focus-visible') && cs.outlineStyle === 'solid');
    };
    syncFocus();
    target.addEventListener('focus', syncFocus);
    target.addEventListener('blur', syncFocus);
    return () => {
      target.removeEventListener('focus', syncFocus);
      target.removeEventListener('blur', syncFocus);
    };
  }, [ringRef, targetRef, box]);
}

/**
 * Rings the control the current row asks for. It has no content, takes no clicks, and sits in
 * the top layer, so it shows on controls inside dialogs and full-screen sheets too.
 */
export function TutorialRing() {
  const { step, state, ringOn, returnToSheet, phone, arrivalKey } = useTutorial();
  const slice = useStudioShallow(ringSlice);
  const row = ringOn && step ? (step.rows[state.latched] ?? null) : null;
  const testIds = returnToSheet ? ['phone-return-back'] : row?.ring(slice, { phone }) ?? [];
  const key = row && testIds.length > 0 ? `${arrivalKey}:${row.id}:${testIds.join(' ')}` : null;
  const ringRef = useRef<HTMLDivElement | null>(null);
  const targetRef = useRef<Element | null>(null);
  // The ring keeps its target scrolled into view inside its own scroller (a dialog that opens
  // may reset its scroll after the first measure) until the learner wheels, touches, clicks or
  // types. A single row can switch from a section tab to a field in a different
  // scroller, so manual scrolling belongs to the particular target.
  const ownedRef = useRef<Element | null>(null);
  useEffect(() => {
    ownedRef.current = null;
    if (key === null) {
      targetRef.current = null;
      return;
    }
    const own = () => {
      ownedRef.current = targetRef.current;
    };
    const events = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    for (const type of events) window.addEventListener(type, own, { capture: true, passive: true });
    return () => {
      for (const type of events) window.removeEventListener(type, own, { capture: true });
    };
  }, [key]);
  const shown = useTrackedRect(
    key,
    () => {
      const target = resolveRingTarget(testIds);
      targetRef.current = target;
      return target;
    },
    {
      ignore: ringRef,
      measure: fitRing,
      onResolve: (el) => {
        targetRef.current = el;
        if (ownedRef.current !== el) scrollElementIntoContainer(el, { block: 'nearest', inline: 'nearest' });
      },
    },
  );
  useTopLayer(ringRef, shown !== null, 1);
  useRingGlide(ringRef, shown, key, targetRef);
  useRingShape(ringRef, targetRef, shown);
  useRingRepeat(ringRef, targetRef, key, shown !== null);
  return shown ? <RingFrame ref={ringRef} box={shown} /> : null;
}
