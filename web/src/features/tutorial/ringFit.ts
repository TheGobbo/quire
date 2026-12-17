import { type RefObject, useEffect, useRef } from 'react';
import { isInScrollport, type TrackedBox, visibleScrollport } from '@/ui';

/** The ring's line width: `--q-border-w-strong`. */
const LINE = 2;
/** How far the ping spreads past the ring where nothing is near. */
export const RING_REACH = 38;
/** Distances from a side at which the room around a target is tried, nearest first. */
const STEPS = [1, LINE + 0.5, 4, 6, 9, 13, 18, 24, 31, RING_REACH];
/** Points tried along a side lie this far apart at most, corners included: a line of small text. */
const SPACING = 12;

type Side = 'top' | 'right' | 'bottom' | 'left';
const SIDES: readonly Side[] = ['top', 'right', 'bottom', 'left'];

/** A box by its edges, as `getBoundingClientRect` reports them. */
export interface Edges {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

/** The ring's box, and how far past each of its sides the ping may spread. */
export interface RingBox extends TrackedBox {
  reachTop: number;
  reachRight: number;
  reachBottom: number;
  reachLeft: number;
}

type Free = (x: number, y: number) => boolean;

/** Every point tried on the line `d` past `side` of `shown` grown by `room`, corners included. */
function bandFree(shown: Edges, room: Edges, side: Side, d: number, free: Free): boolean {
  const across = side === 'top' || side === 'bottom';
  const from = across ? shown.left - room.left : shown.top - room.top;
  const to = across ? shown.right + room.right : shown.bottom + room.bottom;
  const out = side === 'top' ? shown.top - d : side === 'bottom' ? shown.bottom + d
    : side === 'left' ? shown.left - d : shown.right + d;
  const count = Math.max(1, Math.ceil((to - from) / SPACING));
  for (let i = 0; i <= count; i += 1) {
    const along = from + ((to - from) * i) / count;
    if (!(across ? free(along, out) : free(out, along))) return false;
  }
  return true;
}

/**
 * How far past each side of `shown` the room around it runs, up to `RING_REACH`: the box grows a
 * step at a time on every side that stays clear, across its grown corners too. The gaps between
 * `STEPS` are smaller than `SPACING`, so nothing at least `SPACING` long on each side slips in.
 */
function roomAround(shown: Edges, free: Free): Edges {
  const room: Edges = { top: 0, right: 0, bottom: 0, left: 0 };
  const open = new Set(SIDES);
  for (const d of STEPS) {
    for (const side of SIDES) {
      if (!open.has(side)) continue;
      if (bandFree(shown, room, side, d, free)) room[side] = d;
      else open.delete(side);
    }
  }
  return room;
}

/**
 * The ring around `shown`, the part of a target its scrollports leave visible. `free` says whether
 * a point lies inside the target's scrollports and shows the target, a box that holds it, or a
 * neighbour's bare background, never a label. The line hugs the target from outside where an axis
 * has room on both sides, else both edges of that axis move inside together, which keeps the frame
 * centred on a control at the end of a row. The ping spreads into the room on each side and the
 * halo as far as the least of them, so what they draw is always a whole shape on clear ground.
 */
export function ringGeometry(shown: Edges, free: Free): RingBox | null {
  const room = roomAround(shown, free);
  const dx = room.left > LINE && room.right > LINE ? LINE : 0;
  const dy = room.top > LINE && room.bottom > LINE ? LINE : 0;
  // Whole pixels: a side rounds out where its room allows, else in, so the box never leaves it.
  const lower = (edge: number, space: number) => (edge - Math.floor(edge) <= space ? Math.floor(edge) : Math.ceil(edge));
  const upper = (edge: number, space: number) => (Math.ceil(edge) - edge <= space ? Math.ceil(edge) : Math.floor(edge));
  const left = lower(shown.left - dx, room.left - dx);
  const top = lower(shown.top - dy, room.top - dy);
  const right = upper(shown.right + dx, room.right - dx);
  const bottom = upper(shown.bottom + dy, room.bottom - dy);
  if (right <= left || bottom <= top) return null;
  const reach = (space: number, line: number) => Math.max(0, Math.floor(space - line));
  return {
    top,
    left,
    width: right - left,
    height: bottom - top,
    reachTop: reach(room.top, shown.top - top),
    reachRight: reach(room.right, right - shown.right),
    reachBottom: reach(room.bottom, bottom - shown.bottom),
    reachLeft: reach(room.left, shown.left - left),
  };
}

/** A label: text, an icon, a picture or a field, which no ring may draw over. */
function isLabel(el: Element): boolean {
  if (el.closest('svg, img, canvas, video, input, textarea, select')) return true;
  return Array.from(el.childNodes).some((node) => node.nodeType === Node.TEXT_NODE && node.textContent!.trim() !== '');
}

/** The ring around `target` as it shows on screen now. */
export function fitRing(target: Element): RingBox | null {
  const raw = target.getBoundingClientRect();
  const port = visibleScrollport(target);
  if (!port) return null;
  const shown = {
    top: Math.max(raw.top, port.top),
    right: Math.min(raw.right, port.right),
    bottom: Math.min(raw.bottom, port.bottom),
    left: Math.max(raw.left, port.left),
  };
  if (shown.right <= shown.left || shown.bottom <= shown.top) return null;
  return ringGeometry(shown, (x, y) => {
    if (x < port.left || x > port.right || y < port.top || y > port.bottom) return false;
    const hit = document.elementFromPoint(x, y);
    return !!hit && (hit === target || hit.contains(target) || target.contains(hit) || !isLabel(hit));
  });
}

/** All of `target` shows inside its scrollports and nothing covers its centre, so a press lands on it. */
export function reachable(target: Element): boolean {
  if (!isInScrollport(target)) return false;
  const r = target.getBoundingClientRect();
  const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
  return !!hit && (hit === target || target.contains(hit));
}

/** How long the ring waits for the learner, with no input, before it pings again. */
export const RING_REPEAT_MS = 3000;

/**
 * Pings the ring again every `RING_REPEAT_MS` while its row waits: wheel, touch, a press or a
 * key starts the wait over, and a press on the target ends the repeats while the ring stays on
 * that target. A row can move the ring to another target under the same `key` (search's input,
 * then the command found), which pings again. A new row is a new ring (`key`). Reduced motion
 * repeats nothing. Each repeat flips `data-ping-cycle` between 1 and 2, which restarts the ping's
 * animation.
 */
export function useRingRepeat(
  ringRef: RefObject<HTMLElement | null>,
  targetRef: RefObject<Element | null>,
  key: string | null,
  shown: boolean,
  locate = 0,
) {
  const lastRequest = useRef(locate);
  useEffect(() => {
    const el = ringRef.current;
    const replay = lastRequest.current !== locate;
    lastRequest.current = locate;
    if (!el || key === null || !shown) return;
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    let last = performance.now();
    const ping = () => {
      el.dataset.pingCycle = el.dataset.pingCycle === '1' ? '2' : '1';
      last = performance.now();
    };
    if (replay) ping();
    let pressed: Element | null = null;
    const input = (event: Event) => {
      last = performance.now();
      const target = targetRef.current;
      if (event.type === 'pointerdown' && target && event.target instanceof Node && target.contains(event.target)) {
        pressed = target;
      }
    };
    const events = ['wheel', 'touchstart', 'pointerdown', 'keydown'] as const;
    for (const type of events) window.addEventListener(type, input, { capture: true, passive: true });
    const timer = window.setInterval(() => {
      if ((pressed && pressed === targetRef.current) || performance.now() - last < RING_REPEAT_MS) return;
      ping();
    }, 250);
    return () => {
      window.clearInterval(timer);
      for (const type of events) window.removeEventListener(type, input, { capture: true });
    };
  }, [ringRef, targetRef, key, shown, locate]);
}
