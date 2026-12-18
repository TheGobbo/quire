import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { boxAround, type TrackedBox, type TrackedMeasurement, useTrackedRects } from '@/ui';
import { prefersReducedMotion } from './confetti';
import { canvasCoveredByOverlay } from './dialogPresence';
import type { ChangeCue } from './steps';

/**
 * How long a dim holds the page, for "Show me where" and the timed dims alike. A request stays
 * with its instruction, including when the learner repeats it before it fades.
 */
export const DIM_MS = 4000;
export const DIM_END_EVENTS = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;

/** Holds an active dim for `DIM_MS` and ends it early on any learner input. */
export function useTimedDimEnd(active: boolean, token: number, onEnd: () => void) {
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

function cueKeyOf(el: Element): string | null {
  return el.getAttribute('data-change-cue') ?? el.closest('[data-change-cue]')?.getAttribute('data-change-cue') ?? null;
}

interface MeasuredCue {
  mark: Element;
  markBox: TrackedBox | null;
  note: Element | null;
  noteBox: TrackedBox | null;
}

function groupMeasurements(entries: readonly TrackedMeasurement[]): Map<string, MeasuredCue> {
  const byKey = new Map<string, MeasuredCue>();
  for (const { element, box } of entries) {
    const ownKey = element.getAttribute('data-change-cue');
    if (ownKey !== null) {
      const existing = byKey.get(ownKey);
      if (existing) {
        existing.mark = element;
        existing.markBox = box;
      } else {
        byKey.set(ownKey, { mark: element, markBox: box, note: null, noteBox: null });
      }
      continue;
    }
    const parentKey = element.closest('[data-change-cue]')?.getAttribute('data-change-cue') ?? null;
    if (parentKey === null) continue;
    const existing = byKey.get(parentKey);
    if (existing) {
      existing.note = element;
      existing.noteBox = box;
    }
  }
  return byKey;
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

  const measurements = useTrackedRects(
    trackKey,
    () => {
      if (canvasCoveredByOverlay()) return [];
      const liveKeys = isOn ? activeKeys.filter((k) => cueKeys.includes(k)) : [];
      const candidateKeys = [...liveKeys, ...unseen.filter((k) => !liveKeys.includes(k))];
      const elements: Element[] = [];
      for (const key of candidateKeys) {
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
      onMeasure: (entries) => {
        if (canvasCoveredByOverlay()) {
          if (isOn) setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d));
          return;
        }
        const byKey = groupMeasurements(entries);
        const arrived: string[] = [];
        const spotlit: string[] = [];
        for (const key of unseen) {
          const pair = byKey.get(key);
          if (!pair || !isLaidOut(pair.mark)) continue;
          if (pair.note && !isLaidOut(pair.note)) continue;
          arrived.push(key);
          if (cueMostlyInView(pair.mark, pair.note, pair.markBox, pair.noteBox)) spotlit.push(key);
        }
        const liveKeys = isOn ? activeKeys.filter((k) => cueKeys.includes(k)) : [];
        const mergedKeys = [...liveKeys, ...spotlit.filter((k) => !liveKeys.includes(k))];
        const hasVisibleHole = mergedKeys.some((k) => {
          const pair = byKey.get(k);
          return pair !== undefined && (pair.markBox !== null || pair.noteBox !== null);
        });

        if (arrived.length > 0) {
          setDim((d) => {
            if (d.visit !== arrivalKey) return d;
            const nextSeen = [...d.seen, ...arrived.filter((k) => !d.seen.includes(k))];
            if (spotlit.length > 0 && hasVisibleHole) {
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
          if (!hasVisibleHole) {
            setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d));
          } else if (!sameStrings(activeKeys, mergedKeys)) {
            setDim((d) => (d.on && d.visit === arrivalKey ? { ...d, keys: mergedKeys } : d));
          }
        }
      },
    },
  );

  useTimedDimEnd(isOn, dim.count, () => setDim((d) => (d.on ? { ...d, on: false, keys: NO_KEYS } : d)));

  const holes = isOn
    ? measurements
        .filter(({ element, box }) => {
          if (box === null) return false;
          const key = cueKeyOf(element);
          return key !== null && activeKeys.includes(key);
        })
        .map(({ box }) => box!)
    : NO_HOLES;

  return { count: dim.count, on: isOn && holes.length > 0, holes };
}
