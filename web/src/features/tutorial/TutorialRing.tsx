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
import { fitRing, useRingRepeat } from './ringFit';
import type { TutorialSlice } from './steps';
import { useTutorial } from './TutorialRuntime';
import { RingFrame } from './tutorialView';
import styles from './Tutorial.module.css';

function ringSlice(s: StudioStore): TutorialSlice {
  return {
    structure: s.structure,
    activeSpreadPage: s.activeSpreadPage,
    previewSpreadPage: s.previewSpreadPage,
    canvasView: s.canvasView,
    activeChapter: s.activeChapter,
    textDrafts: s.textDrafts,
    savingText: s.savingText,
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

function firstShown(targets: readonly string[]): HTMLElement | null {
  for (const id of targets) {
    const named = document.querySelectorAll(`[data-tutorial-target="${CSS.escape(id)}"]`);
    const candidates = named.length ? named : document.querySelectorAll(`[data-testid="${CSS.escape(id)}"]`);
    for (const el of candidates) {
      // In a combobox, Enter runs the selected option. Keep guiding the learner to
      // the search field until the requested command is the one Enter would run.
      if (el.matches('[role="option"][aria-selected="false"]')) continue;
      if (shownAndEnabled(el)) return el;
    }
  }
  return null;
}

/** The first shown, enabled control among `targets`, placed by `chooseRing`. */
export function resolveRingTarget(targets: readonly string[]): HTMLElement | null {
  const target = firstShown(targets);
  // The phone ribbon leaves the header interactive, but its scrim intercepts
  // the canvas. The navigation drawer likewise covers a page turn.
  const dialog = topModalDialog() ??
    document.querySelector<HTMLElement>('[data-testid="left-pane-drawer"]') ??
    (target?.closest('[data-testid="top-bar"]') ? null : document.getElementById('phone-ribbon-sheet'));
  if (!dialog) return target;
  const confirmation = dialog.matches('[role="alertdialog"], [data-q-confirm="true"]');
  return chooseRing(target, {
    // The guide stays accessible beside a dialog, but never takes precedence over confirmation.
    contains: (el) => dialog.contains(el) ||
      (!confirmation && !!el.closest('[data-tutorial-guide][data-q-persistent-overlay]')),
    confirmation,
    exit: () => dialogExitButton(dialog) ?? dialog.querySelector<HTMLElement>('[data-testid="left-pane-close"]'),
  });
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
  const last = useRef<{ rowKey: string; target: Element | null; box: TrackedBox; leftAt: number | null } | null>(null);
  useLayoutEffect(() => {
    const el = ringRef.current;
    if (!box || rowKey === null || !el) {
      if (last.current && last.current.leftAt === null) last.current.leftAt = performance.now();
      return;
    }
    // A row can move the guide from a section tab to a field or from search to its result.
    const target = targetRef.current;
    const prev = last.current;
    last.current = { rowKey, target, box, leftAt: null };
    if (!prev || (prev.rowKey === rowKey && prev.target === target)) return;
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
    // Let keyboard focus provide the sharp edge. Keep the halo even with motion off.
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

/** A request stays with this instruction, including when the learner repeats it before it fades. */
const LOCATE_MS = 2120;

function useLocate(locate: number, key: string | null) {
  const [request, setRequest] = useState({ locate, key: null as string | null });
  if (request.locate !== locate) setRequest({ locate, key });
  else if (request.key && request.key !== key) setRequest({ locate, key: null });

  useEffect(() => {
    if (!request.key) return;
    const timer = window.setTimeout(() => setRequest({ locate: request.locate, key: null }), LOCATE_MS);
    return () => window.clearTimeout(timer);
  }, [request]);
  return request.key !== null;
}

/** One hole for the guide itself, one for the control. No changes to the control's stacking or focus. */
function TutorialShade({ mode, target, locate }: {
  mode: 'intro' | 'map' | 'locate';
  target: TrackedBox | null;
  locate: number;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const guide = useTrackedRect('guide', () => document.querySelector('[data-tutorial-guide]'), {
    ignore: ref,
    measure: (el) => {
      const { left, top, width, height } = el.getBoundingClientRect();
      return { left, top, width, height };
    },
  });
  // Measure during the introduction so the dimmer never drops between orientation screens.
  const views = useTrackedRect(
    mode === 'locate' ? null : 'map',
    () => document.querySelector('[data-tutorial-views] [data-q-slot="segmented-control"]'),
    { ignore: ref },
  );
  const hole = mode === 'map' ? views : mode === 'locate' ? target : null;
  const visible = !!guide && (mode === 'intro' || !!hole);
  useTopLayer(ref, visible, 0.5);
  if (!visible) return null;
  return (
    <div
      ref={ref}
      className={styles.shade}
      data-mode={mode}
      data-testid="tutorial-shade"
      aria-hidden="true"
      style={{
        maskPosition: `0 0, ${guide.left}px ${guide.top}px`,
        maskSize: `100% 100%, ${guide.width}px ${guide.height}px`,
      }}
    >
      {hole && (
        <div
          key={locate}
          className={styles.window}
          data-testid="tutorial-window"
          style={{ ...hole, animationDuration: mode === 'locate' ? `${LOCATE_MS}ms` : undefined }}
        />
      )}
    </div>
  );
}

/**
 * Rings the control the current row asks for. It has no content, takes no clicks, and sits in
 * the top layer, so it shows on controls inside dialogs and full-screen sheets too.
 */
export function TutorialRing() {
  const { step, state, ringOn, returnToSheet, phone, arrivalKey, orientation, nextCue, locate } = useTutorial();
  const slice = useStudioShallow(ringSlice);
  const row = ringOn && step ? (step.rows[state.latched] ?? null) : null;
  const targets = returnToSheet ? ['phone-return-back'] : nextCue ? ['next'] : row?.ring(slice, { phone }) ?? [];
  const key = ringOn && targets.length ? `${arrivalKey}:${orientation ?? state.latched}:${targets.join(' ')}` : null;
  const locating = useLocate(locate, key);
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
  }, [key, locate]);
  const shown = useTrackedRect(
    key,
    () => {
      const target = resolveRingTarget(targets);
      targetRef.current = target;
      return target;
    },
    {
      ignore: ringRef,
      // A selected word is already visible. Ring the editor only on an explicit request.
      measure: (el) => el.matches('textarea') && !locating ? null : fitRing(el),
      onResolve: (el) => {
        targetRef.current = el;
        if (ownedRef.current !== el) scrollElementIntoContainer(el, { block: 'nearest', inline: 'nearest' });
      },
    },
  );
  useTopLayer(ringRef, shown !== null, 1);
  useRingGlide(ringRef, shown, key, targetRef);
  useRingShape(ringRef, targetRef, shown);
  useRingRepeat(ringRef, targetRef, key, shown !== null, locate);
  const mode = orientation ?? (locating ? 'locate' : null);
  return (
    <>
      {mode && <TutorialShade locate={locate} mode={mode} target={shown} />}
      {shown && <RingFrame ref={ringRef} box={shown} />}
    </>
  );
}
