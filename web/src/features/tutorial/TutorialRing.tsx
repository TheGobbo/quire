import { type RefObject, useContext, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { useStudioSelector } from '@/state/studioStore';
import {
  boxAround,
  dialogExitButton,
  isDialogPlaceholder,
  scrollElementIntoContainer,
  type TrackedBox,
  useTopLayer,
  useTrackedRect,
  useTrackedRects,
} from '@/ui';
import { ChangeCuesContext } from './ChangeMarks';
import { prefersReducedMotion } from './confetti';
import { canvasCoveredByOverlay, topModalDialog } from './dialogPresence';
import { fitRing, RING_REPEAT_MS, reachable, useRingRepeat } from './ringFit';
import { type ChangeCue, RING_EXIT, type RingEnv, type TutorialRow, type TutorialSlice } from './steps';
import { useTutorial } from './TutorialRuntime';
import { RingFrame } from './tutorialView';
import styles from './Tutorial.module.css';

function isShown(el: Element): el is HTMLElement {
  if (!(el instanceof HTMLElement)) return false;
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return false;
  return typeof el.checkVisibility !== 'function' || el.checkVisibility({ visibilityProperty: true });
}

/** The open modal as the ring sees it. */
export interface RingModal<E> {
  contains: (el: E) => boolean;
  /** A confirmation (`data-q-confirm`) or an alert dialog. */
  confirmation: boolean;
  /** Only a placeholder so far: its controls are on their way. */
  loading: boolean;
  /** The control that leaves the modal. */
  exit: () => E | null;
}

/**
 * Where the ring goes. A target behind an open modal cannot be touched, so the modal's own exit
 * takes the ring until it closes; a confirmation the row did not ask for gets no ring at all,
 * since its primary button is the destructive or replacing choice. A modal still loading gets none
 * either: what the row asks for may be about to appear in it.
 */
export function chooseRing<E>(target: E | null, modal: RingModal<E> | null): E | null {
  if (!modal || (target !== null && modal.contains(target))) return target;
  return modal.confirmation || modal.loading ? null : modal.exit();
}

/** The elements a target id names: by `data-tutorial-target`, else by `data-testid`. */
function named(id: string): NodeListOf<Element> {
  const marked = document.querySelectorAll(`[data-tutorial-target="${CSS.escape(id)}"]`);
  return marked.length ? marked : document.querySelectorAll(`[data-testid="${CSS.escape(id)}"]`);
}

/**
 * In a search field's list, Enter runs the highlighted option. Keep guiding the learner to the
 * field until the requested option is the one Enter would run. A select's own list has no field.
 */
function waitsForTyping(el: Element): boolean {
  const list = el.matches('[role="option"]') ? el.closest('[role="listbox"]') : null;
  const field = list?.id ? document.querySelector(`input[aria-controls="${CSS.escape(list.id)}"]`) : null;
  return !!field && field.getAttribute('aria-activedescendant') !== el.id;
}

/** A control's name as the learner reads it: its first line of text, else its accessible name. */
export function visibleLabel(el: Element): string {
  const text = el instanceof HTMLElement ? el.innerText : el.textContent ?? '';
  const line = text.split('\n').map((part) => part.trim()).find(Boolean);
  return line ?? el.getAttribute('aria-label')?.trim() ?? '';
}

/** The id a found control answers to among `ids`, or `RING_EXIT` for a dialog's exit. */
function foundId(el: Element, ids: readonly string[]): string {
  return ids.find((id) => el.getAttribute('data-tutorial-target') === id || el.getAttribute('data-testid') === id)
    ?? RING_EXIT;
}

/** A control on screen. One that is not `ready` is disabled, usually by the work it started. */
interface ShownTarget {
  el: HTMLElement;
  ready: boolean;
}

/**
 * The best target on screen. Later targets reveal an earlier one that is absent (its tab, its
 * pane), so a shown but disabled control ends the search: revealing it again leads nowhere.
 */
function firstShown(targets: readonly string[], reachable: (el: HTMLElement) => boolean): ShownTarget | null {
  for (const id of targets) {
    let waiting: HTMLElement | null = null;
    for (const el of named(id)) {
      if (waitsForTyping(el) || !isShown(el) || !reachable(el)) continue;
      if (!el.matches(':disabled, [aria-disabled="true"]')) return { el, ready: true };
      waiting ??= el;
    }
    if (waiting) return { el: waiting, ready: false };
  }
  return null;
}

/**
 * The control to ring among `targets`, placed by `chooseRing`. Null while the learner has nothing
 * to touch: no target is on screen, or the one to touch waits for work to finish. `running` says
 * that work started from a control no longer on screen (see `commandRunning`). A modal in front
 * of a waiting control still offers its exit. A target that is not `reachable` passes the ring
 * on to the next one.
 */
export function resolveRingTarget(
  targets: readonly string[],
  running = false,
  reachable: (el: HTMLElement) => boolean = () => true,
): HTMLElement | null {
  const shown = firstShown(targets, reachable);
  const target = shown?.el ?? null;
  // The phone ribbon leaves the header interactive, but its scrim intercepts
  // the canvas. The navigation drawer likewise covers a page turn.
  const dialog = topModalDialog() ??
    document.querySelector<HTMLElement>('[data-testid="left-pane-drawer"]') ??
    (target?.closest('[data-testid="top-bar"]') ? null : document.getElementById('phone-ribbon-sheet'));
  const confirmation = dialog?.matches('[role="alertdialog"], [data-q-confirm="true"]') ?? false;
  const chosen = chooseRing(target, dialog && {
    // The guide stays accessible beside a dialog, but never takes precedence over confirmation.
    contains: (el) => dialog.contains(el) ||
      (!confirmation && !!el.closest('[data-tutorial-guide][data-q-persistent-overlay]')),
    confirmation,
    loading: isDialogPlaceholder(
      dialog.querySelector('[data-q-dialog-body]'), dialog.querySelector('[data-q-dialog-footer]'),
    ),
    exit: () => dialogExitButton(dialog) ?? dialog.querySelector<HTMLElement>('[data-testid="left-pane-close"]'),
  });
  return chosen === target && (running || !shown?.ready) ? null : chosen;
}

/** Ribbon commands that stay disabled while a book compiles or its sheets are imposed. */
const OUTPUT_COMMANDS: ReadonlySet<string> = new Set([
  'ribbon-compile-book',
  'ribbon-impose-view',
]);

/**
 * The row's command is already running out of sight. A phone closes the ribbon sheet on a press,
 * which leaves only the tab on screen: pressing it would reopen the sheet on a disabled command.
 */
export function commandRunning(row: Pick<TutorialRow, 'cues'>, slice: TutorialSlice, env: RingEnv): boolean {
  if (!slice.printPreparations && slice.compileState !== 'compiling' && slice.compileState !== 'imposing') return false;
  // Search closes before the print request is ready to show export notes.
  if (row.cues(slice, env)[0]?.target === 'btn-command-palette') return !slice.activeModal;
  if (!env.phone || slice.ribbonSheetOpen) return false;
  const command = row.cues({ ...slice, ribbonSheetOpen: true }, env)[0]?.target;
  return !!command && OUTPUT_COMMANDS.has(command);
}

const GLIDE_MS = 320;
/** A ring that left its target longer ago than this starts fresh at the next one. */
const GLIDE_WINDOW_MS = 2000;

interface Glide {
  from: TrackedBox;
  animation: Animation;
}

/**
 * Where a ring resting at `box` is drawn right now: part of the way there while it glides. The
 * browser eases from `from` to the live resting box, so the same mix gives the painted frame.
 */
function drawnBox(box: TrackedBox, glide: Glide | null): TrackedBox {
  const progress = glide?.animation.effect?.getComputedTiming().progress;
  if (!glide || progress === null || progress === undefined) return box;
  const mix = (side: keyof TrackedBox) => glide.from[side] + (box[side] - glide.from[side]) * progress;
  return { top: mix('top'), left: mix('left'), width: mix('width'), height: mix('height') };
}

/**
 * Moves a ring that changed target from where it is drawn to the new target's box, so the eye
 * follows it instead of losing it, and holds its landing ping until it arrives. Only a change of
 * target glides; a target that scrolls or resizes keeps its ring in step, also mid-glide. A
 * target that changes again mid-glide turns the ring from where it is. Reduced motion jumps.
 */
export function useRingGlide(
  ringRef: RefObject<HTMLElement | null>,
  box: TrackedBox | null,
  rowKey: string | null,
  targetRef: RefObject<Element | null>,
) {
  const last = useRef<{ rowKey: string; target: Element | null; box: TrackedBox; leftAt: number | null } | null>(null);
  const glide = useRef<Glide | null>(null);
  useLayoutEffect(() => {
    const el = ringRef.current;
    const prev = last.current;
    if (!box || rowKey === null || !el) {
      if (prev && prev.leftAt === null) {
        last.current = { ...prev, box: drawnBox(prev.box, glide.current), leftAt: performance.now() };
        glide.current = null;
      }
      return;
    }
    // A row can move the guide from a section tab to a field or from search to its result.
    const target = targetRef.current;
    last.current = { rowKey, target, box, leftAt: null };
    if (!prev || (prev.rowKey === rowKey && prev.target === target)) return;
    const from = drawnBox(prev.box, glide.current);
    glide.current?.animation.cancel();
    glide.current = null;
    if (prev.leftAt !== null && performance.now() - prev.leftAt > GLIDE_WINDOW_MS) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    el.style.setProperty('--ring-ping-delay', `${GLIDE_MS}ms`);
    // No last frame: the glide ends on the ring's own style, which follows a target still moving.
    const start = {
      offset: 0,
      top: `${from.top}px`,
      left: `${from.left}px`,
      width: `${from.width}px`,
      height: `${from.height}px`,
    };
    const animation = el.animate([start], { duration: GLIDE_MS, easing: 'cubic-bezier(0.2, 0.8, 0.2, 1)' });
    glide.current = { from, animation };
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

/**
 * How long a dim holds the page, for "Show me where" and the timed dims alike. A request stays
 * with its instruction, including when the learner repeats it before it fades.
 */
export const DIM_MS = 4000;
/** The last part of `DIM_MS`, in which the dim fades out. Until then it holds at full dark. */
const DIM_FADE_MS = 320;

function useLocate(locate: number, key: string | null) {
  const [request, setRequest] = useState({ locate, key: null as string | null });
  if (request.locate !== locate) setRequest({ locate, key });
  else if (request.key && request.key !== key) setRequest({ locate, key: null });

  useEffect(() => {
    if (!request.key) return;
    const timer = window.setTimeout(() => setRequest({ locate: request.locate, key: null }), DIM_MS);
    return () => window.clearTimeout(timer);
  }, [request]);
  return request.key !== null;
}

/** Three ring reminders went by without input (one each `RING_REPEAT_MS`), so the page dims. */
export const DIM_IDLE_MS = 3 * RING_REPEAT_MS;
const DIM_END_EVENTS = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;

/** Holds an active dim for `DIM_MS` and ends it early on any learner input. */
function useTimedDimEnd(active: boolean, token: number, onEnd: () => void) {
  const endRef = useRef(onEnd);
  useLayoutEffect(() => { endRef.current = onEnd; });
  useEffect(() => {
    if (!active) return;
    const end = () => endRef.current();
    const timer = window.setTimeout(end, DIM_MS);
    for (const type of DIM_END_EVENTS) window.addEventListener(type, end, { capture: true, passive: true });
    return () => {
      window.clearTimeout(timer);
      for (const type of DIM_END_EVENTS) window.removeEventListener(type, end, { capture: true });
    };
  }, [active, token]);
}

/**
 * Dims the page around a task's ring on its own: as a step begins, and again after `DIM_IDLE_MS`
 * without input. Back or a jump to an earlier step never dims, nor a finished step (`task` is
 * false), nor reduced motion. Any input ends a dim the learner did not ask for. Returns how many
 * dims have played and whether one shows.
 */
export function useStepDim(arrivalKey: string, index: number, task: boolean) {
  const [dim, setDim] = useState({ count: 0, on: false });
  const arrival = useRef<{ key: string; index: number } | null>(null);
  const due = useRef(false);
  useEffect(() => {
    const prev = arrival.current;
    if (prev?.key === arrivalKey) return;
    arrival.current = { key: arrivalKey, index };
    due.current = !prev || index >= prev.index;
  }, [arrivalKey, index]);
  useEffect(() => {
    if (!task || prefersReducedMotion()) return;
    const play = () => setDim((d) => ({ count: d.count + 1, on: true }));
    if (due.current) play();
    due.current = false;
    let last = performance.now();
    let armed = true;
    const input = () => {
      last = performance.now();
      armed = true;
    };
    for (const type of DIM_END_EVENTS) window.addEventListener(type, input, { capture: true, passive: true });
    const timer = window.setInterval(() => {
      if (!armed || performance.now() - last < DIM_IDLE_MS) return;
      armed = false;
      play();
    }, 250);
    return () => {
      window.clearInterval(timer);
      for (const type of DIM_END_EVENTS) window.removeEventListener(type, input, { capture: true });
    };
  }, [task, arrivalKey]);
  useTimedDimEnd(dim.on, dim.count, () => setDim((d) => ({ ...d, on: false })));
  return { count: dim.count, on: dim.on && task };
}

const NO_HOLES: readonly TrackedBox[] = [];
const NO_KEYS: readonly string[] = [];
/** Fraction of a cue's note that must sit in view on arrival to warrant a spotlight dim. */
const MIN_VISIBLE_FRACTION = 0.75;

const measureCueBox = (el: Element) => boxAround(el, 0, 0);

const ignoreTutorialShade = (target: Node) => {
  const el = target instanceof Element ? target : target.parentElement;
  return Boolean(el?.closest('[data-tutorial-shade]'));
};

function visibleFraction(el: Element, clipped: TrackedBox | null): number {
  if (!clipped) return 0;
  const raw = el.getBoundingClientRect();
  const total = raw.width * raw.height;
  if (total <= 0) return 0;
  return (clipped.width * clipped.height) / total;
}

function isLaidOut(el: Element): boolean {
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

/** True when a newly arrived cue's note is mostly in view and its mark is visibly on screen. */
function cueMostlyInView(
  mark: Element,
  note: Element | null,
  markBox: TrackedBox | null,
  noteBox: TrackedBox | null,
): boolean {
  if (!markBox) return false;
  if (note && visibleFraction(note, noteBox) < MIN_VISIBLE_FRACTION) return false;
  const markRaw = mark.getBoundingClientRect();
  const markFloor = Math.min(MIN_VISIBLE_FRACTION, (window.innerHeight * 0.4) / Math.max(markRaw.height, 1));
  return visibleFraction(mark, markBox) >= markFloor;
}

function sameStrings(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

/**
 * Briefly dims around newly arrived change marks and their popups using the tutorial's shared
 * `TutorialShade`, holding for `DIM_MS` and ending early on user input or interruption. Yields
 * while a modal or sheet covers the canvas, merges cues arriving across frames without restarting
 * the fade, skips cues that arrive off-screen (marking them seen so later scrolling stays quiet),
 * and skips reduced motion.
 */
export function useChangeCueDim(arrivalKey: string, cues: readonly ChangeCue[], enabled: boolean) {
  const [dim, setDim] = useState<{
    visit: string;
    count: number;
    on: boolean;
    keys: readonly string[];
    seen: readonly string[];
  }>({ visit: arrivalKey, count: 0, on: false, keys: NO_KEYS, seen: NO_KEYS });

  const active = enabled && cues.length > 0 && !prefersReducedMotion();
  const sameVisit = dim.visit === arrivalKey;
  if (!sameVisit) {
    setDim((d) => ({ ...d, visit: arrivalKey, on: false, keys: NO_KEYS, seen: NO_KEYS }));
  } else if (!active && dim.on) {
    // An interruption without learner input ends the dim permanently instead of replaying later.
    setDim((d) => ({ ...d, on: false, keys: NO_KEYS }));
  }

  const cueKeys = cues.map((c) => c.key);
  const seenKeys = sameVisit ? dim.seen : NO_KEYS;
  const activeKeys = sameVisit && active && dim.on ? dim.keys : NO_KEYS;
  const isOn = sameVisit && active && dim.on;
  const unseen = cueKeys.filter((k) => !seenKeys.includes(k));
  const trackKey = active && (unseen.length > 0 || isOn) ? arrivalKey : null;

  const pendingRef = useRef<{
    covered: boolean;
    arrived: string[];
    spotlit: string[];
    mergedKeys: string[];
  }>({ covered: false, arrived: [], spotlit: [], mergedKeys: [] });

  const holes = useTrackedRects(
    trackKey,
    () => {
      if (canvasCoveredByOverlay()) {
        pendingRef.current = { covered: true, arrived: [], spotlit: [], mergedKeys: [] };
        return [];
      }
      const arrived: string[] = [];
      const spotlit: string[] = [];
      for (const key of unseen) {
        const mark = document.querySelector(`[data-change-cue="${CSS.escape(key)}"]`);
        if (!mark || !isLaidOut(mark)) continue;
        const note = mark.querySelector('[data-change-note]');
        if (note && !isLaidOut(note)) continue;
        arrived.push(key);
        const markBox = measureCueBox(mark);
        const noteBox = note ? measureCueBox(note) : null;
        if (cueMostlyInView(mark, note, markBox, noteBox)) spotlit.push(key);
      }
      const liveKeys = isOn ? activeKeys.filter((k) => cueKeys.includes(k)) : [];
      const mergedKeys = [...liveKeys, ...spotlit.filter((k) => !liveKeys.includes(k))];
      pendingRef.current = { covered: false, arrived, spotlit, mergedKeys };

      const elements: Element[] = [];
      for (const key of mergedKeys) {
        const mark = document.querySelector(`[data-change-cue="${CSS.escape(key)}"]`);
        if (!mark) continue;
        elements.push(mark);
        const note = mark.querySelector('[data-change-note]');
        if (note) elements.push(note);
      }
      return elements;
    },
    {
      measure: measureCueBox,
      ignore: ignoreTutorialShade,
      trackLayout: isOn,
      onMeasure: (_elements, boxes) => {
        const { covered, arrived, spotlit, mergedKeys } = pendingRef.current;
        if (covered) {
          if (isOn) setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d));
          return;
        }
        if (arrived.length > 0) {
          setDim((d) => {
            if (d.visit !== arrivalKey) return d;
            const nextSeen = [...d.seen, ...arrived.filter((k) => !d.seen.includes(k))];
            if (spotlit.length > 0 && boxes.length > 0) {
              // Merge into an already-live dim for the same visit without restarting the fade.
              return d.on
                ? { ...d, seen: nextSeen, keys: mergedKeys }
                : { ...d, seen: nextSeen, count: d.count + 1, on: true, keys: mergedKeys };
            }
            return { ...d, seen: nextSeen };
          });
          return;
        }
        if (isOn) {
          if (boxes.length === 0) {
            setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d));
          } else if (!sameStrings(activeKeys, mergedKeys)) {
            setDim((d) => (d.on && d.visit === arrivalKey ? { ...d, keys: mergedKeys } : d));
          }
        }
      },
    },
  );

  useTimedDimEnd(isOn, dim.count, () => setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d)));

  return { count: dim.count, on: isOn && holes.length > 0, holes: isOn ? holes : NO_HOLES };
}

/**
 * One hole for the guide itself and one for each control. No changes to the controls' stacking
 * or focus. "Show me where" feathers its holes; the orientation's hole is sharp.
 */
function TutorialShade({ mode, targets, dim }: {
  mode: 'intro' | 'map' | 'locate';
  targets: readonly TrackedBox[];
  /** Changes with each new dim, which restarts its fade. */
  dim: string;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const maskId = useId();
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
  const visible = !!guide && (mode === 'intro' || (mode === 'map' ? !!views : targets.length > 0));
  useTopLayer(ref, visible, 0.5);
  if (!visible) return null;
  return (
    <div
      ref={ref}
      className={styles.shade}
      data-mode={mode}
      data-tutorial-shade=""
      data-testid="tutorial-shade"
      aria-hidden="true"
      style={{
        maskPosition: `0 0, ${guide.left}px ${guide.top}px`,
        maskSize: `100% 100%, ${guide.width}px ${guide.height}px`,
      }}
    >
      {mode === 'map' && views && <div className={styles.window} data-testid="tutorial-window" style={views} />}
      {mode === 'locate' && (
        <svg
          key={dim}
          className={styles.holes}
          data-testid="tutorial-window"
          style={{ animationDuration: `${DIM_FADE_MS}ms`, animationDelay: `${DIM_MS - DIM_FADE_MS}ms` }}
        >
          <mask id={maskId}>
            <rect width="100%" height="100%" className={styles.keep} />
            {targets.map((box, i) => (
              <rect key={i} className={styles.hole} x={box.left} y={box.top} width={box.width} height={box.height} />
            ))}
          </mask>
          <rect width="100%" height="100%" className={styles.dim} mask={`url(#${maskId})`} />
        </svg>
      )}
    </div>
  );
}

/** A control that does exactly what the ringed one does, ringed beside it while it shows. */
function useEqualRing(key: string | null, equals: readonly string[]) {
  const ringRef = useRef<HTMLDivElement | null>(null);
  const targetRef = useRef<Element | null>(null);
  const box = useTrackedRect(
    key && equals.length ? `${key}:${equals.join(' ')}` : null,
    () => {
      const shown = firstShown(equals, reachable);
      targetRef.current = shown?.ready ? shown.el : null;
      return targetRef.current;
    },
    { ignore: ringRef, measure: fitRing },
  );
  return { ringRef, targetRef, box };
}

/**
 * Rings the control the current task asks for, and any equal of it on screen. A ring has no
 * content, takes no clicks, and sits in the top layer, so it shows on controls inside dialogs and
 * full-screen sheets too. It tells the guide which cue's control it found, so the instruction
 * names what is ringed.
 */
export function TutorialRing() {
  const {
    step, index, state, ringOn, returnToSheet, arrivalKey, orientation, nextCue, locate, cues, ringEnv, onRingFound,
  } = useTutorial();
  const row = ringOn && step ? (step.rows[state.latched] ?? null) : null;
  const targets = returnToSheet ? ['phone-return-back']
    : !nextCue ? (row ? cues.flatMap((cue) => (cue.target ? [cue.target] : [])) : [])
    : state.tuneChapter ? [`override-tune-${state.tuneChapter.node_id}`, 'next'] : ['next'];
  const key = ringOn && targets.length ? `${arrivalKey}:${orientation ?? state.latched}:${targets.join(' ')}` : null;
  const locating = useLocate(locate, key);
  const running = useStudioSelector((s) => !returnToSheet && !nextCue && row !== null && commandRunning(row, s, ringEnv));
  const ringRef = useRef<HTMLDivElement | null>(null);
  const targetRef = useRef<Element | null>(null);
  // The ring keeps its target scrolled into view inside its own scroller (a dialog that opens
  // may reset its scroll after the first measure) until the learner wheels, touches, clicks or
  // types. A single row can switch from a section tab to a field in a different
  // scroller, so manual scrolling belongs to the particular target. Once the learner has moved
  // a target out of reach, the ring passes on to the next target instead of scrolling back.
  const ownedRef = useRef(new Set<Element>());
  useEffect(() => {
    ownedRef.current = new Set();
    if (key === null) {
      targetRef.current = null;
      return;
    }
    const own = () => {
      if (targetRef.current) ownedRef.current.add(targetRef.current);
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
      const target = resolveRingTarget(targets, running, (el) => !ownedRef.current.has(el) || reachable(el));
      targetRef.current = target;
      return target;
    },
    {
      ignore: ringRef,
      // A selected word is already visible. Ring the editor only on an explicit request.
      measure: (el) => el.matches('textarea') && !locating ? null : fitRing(el),
      onResolve: (el) => {
        targetRef.current = el;
        if (!ownedRef.current.has(el)) scrollElementIntoContainer(el, { block: 'nearest', inline: 'nearest' });
      },
    },
  );
  // Only a task's own control is named to the guide; Next and Return speak for themselves.
  // While the ring is off, the guide keeps the last control it named.
  const [found, setFound] = useState('');
  const naming = !!row && !nextCue && !returnToSheet;
  useLayoutEffect(() => {
    const el = shown && naming ? targetRef.current : null;
    if (!el) return;
    const ids = cues.flatMap((cue) => (cue.target ? [cue.target, ...(cue.equals ?? [])] : []));
    const target = foundId(el, ids);
    onRingFound({ target, label: visibleLabel(el) });
    setFound(target);
  }, [shown, naming, cues, onRingFound, key]);
  // The equals of the task's own control: Next or Return has none.
  const equals = (naming && cues.find((cue) => cue.target === found)?.equals) || NO_EQUALS;
  const { ringRef: equalRingRef, targetRef: equalTargetRef, box: equalBox } = useEqualRing(key, equals);
  // An option in a list opened after the ring needs the ring lifted above the list.
  useTopLayer(ringRef, shown !== null, 1, found);
  useTopLayer(equalRingRef, equalBox !== null, 1);
  useRingGlide(ringRef, shown, key, targetRef);
  useRingShape(ringRef, targetRef, shown);
  useRingShape(equalRingRef, equalTargetRef, equalBox);
  const { cues: changeCues } = useContext(ChangeCuesContext);
  // The ring keeps its own reminders; a timed dim falls in with them and replays nothing.
  const dim = useStepDim(arrivalKey, index, !!row && !nextCue && !returnToSheet && shown !== null);
  const canCueDim = !orientation && !locating && !dim.on;
  const cueDim = useChangeCueDim(arrivalKey, changeCues, canCueDim);
  useRingRepeat(ringRef, targetRef, key, shown !== null, locate);
  useRingRepeat(equalRingRef, equalTargetRef, key, equalBox !== null, locate);
  const mode = orientation ?? (locating || dim.on || cueDim.on ? 'locate' : null);
  const ringHoles = [shown, equalBox].filter((box): box is TrackedBox => box !== null);
  const holes = cueDim.on ? [...cueDim.holes, ...ringHoles] : ringHoles;
  const dimKey = cueDim.on ? `cue:${cueDim.count}` : `${locate}:${dim.count}`;
  return (
    <>
      {mode && <TutorialShade dim={dimKey} mode={mode} targets={holes} />}
      {shown && <RingFrame ref={ringRef} box={shown} />}
      {equalBox && <RingFrame ref={equalRingRef} box={equalBox} equal />}
    </>
  );
}

const NO_EQUALS: readonly string[] = [];
