import { describe, expect, it } from 'vitest';
import { type Edges, RING_REACH, ringGeometry } from './ringFit';

/** A small seeded generator, so a failure names the case that broke. */
function random(seed: number) {
  let state = seed;
  return () => {
    state = (state * 1664525 + 1013904223) % 4294967296;
    return state / 4294967296;
  };
}

const inside = (x: number, y: number, r: Edges) => x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
const overlaps = (a: Edges, b: Edges) => a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;
const contains = (outer: Edges, inner: Edges) =>
  inner.left >= outer.left && inner.right <= outer.right && inner.top >= outer.top && inner.bottom <= outer.bottom;

/**
 * A scrollport in the window, a target that may run out of it, and labels of neighbours around the
 * target. Each side of a neighbour is at least as long as a line of small text is tall, the
 * smallest thing the ring is asked to keep clear of.
 */
function scene(rand: () => number) {
  const span = (lo: number, hi: number) => lo + rand() * (hi - lo);
  const port = { left: span(0, 300), top: span(0, 200), right: 0, bottom: 0 };
  port.right = Math.min(1366, port.left + span(120, 900));
  port.bottom = Math.min(768, port.top + span(60, 500));
  const width = span(16, 320);
  const height = span(14, 64);
  const left = span(port.left - width / 2, port.right - width / 2);
  const top = span(port.top - height / 2, port.bottom - height / 2);
  const target = { left, top, right: left + width, bottom: top + height };
  const neighbours: Edges[] = [];
  for (const side of ['top', 'right', 'bottom', 'left'] as const) {
    if (rand() < 0.4) continue;
    const gap = span(0, 50);
    const thick = span(12, 40);
    const along = side === 'top' || side === 'bottom' ? width : height;
    const length = span(12, along + 2 * RING_REACH);
    const offset = span(-RING_REACH - length / 2, along + RING_REACH - length / 2);
    if (side === 'top') neighbours.push({ left: left + offset, right: left + offset + length, bottom: top - gap, top: top - gap - thick });
    if (side === 'bottom') neighbours.push({ left: left + offset, right: left + offset + length, top: target.bottom + gap, bottom: target.bottom + gap + thick });
    if (side === 'left') neighbours.push({ top: top + offset, bottom: top + offset + length, right: left - gap, left: left - gap - thick });
    if (side === 'right') neighbours.push({ top: top + offset, bottom: top + offset + length, left: target.right + gap, right: target.right + gap + thick });
  }
  const shown = {
    left: Math.max(target.left, port.left),
    top: Math.max(target.top, port.top),
    right: Math.min(target.right, port.right),
    bottom: Math.min(target.bottom, port.bottom),
  };
  const free = (x: number, y: number) => inside(x, y, port) && !neighbours.some((n) => inside(x, y, n));
  return { port, shown, neighbours, free };
}

describe('the tutorial ring', () => {
  it('keeps its line, halo and full ping inside the scrollport and off every neighbour', () => {
    const rand = random(7);
    let roomy = 0;
    for (let i = 0; i < 4000; i += 1) {
      const { port, shown, neighbours, free } = scene(rand);
      if (shown.right - shown.left < 4 || shown.bottom - shown.top < 4) continue;
      const ring = ringGeometry(shown, free);
      expect(ring, `case ${i}`).not.toBeNull();
      const box = { left: ring!.left, top: ring!.top, right: ring!.left + ring!.width, bottom: ring!.top + ring!.height };
      const ping = {
        left: box.left - ring!.reachLeft,
        top: box.top - ring!.reachTop,
        right: box.right + ring!.reachRight,
        bottom: box.bottom + ring!.reachBottom,
      };
      expect(contains(port, box), `case ${i}: line inside the scrollport`).toBe(true);
      expect(contains(port, ping), `case ${i}: ping inside the scrollport`).toBe(true);
      for (const n of neighbours) expect(overlaps(ping, n), `case ${i}: ping off a neighbour`).toBe(false);
      // The ring frames what shows of the target, give or take the rounding to whole pixels.
      expect(box.left).toBeLessThanOrEqual(shown.left + 1);
      expect(box.right).toBeGreaterThanOrEqual(shown.right - 1);
      // The whole reach, less the line and the pixel a side may round out by.
      if (Math.min(ring!.reachTop, ring!.reachRight, ring!.reachBottom, ring!.reachLeft) >= RING_REACH - 3) roomy += 1;
    }
    expect(roomy, 'some targets have the whole reach').toBeGreaterThan(0);
  });

  it('hugs a target from outside and pings at full reach where nothing is near', () => {
    const shown = { left: 400, top: 300, right: 480, bottom: 330 };
    const reach = RING_REACH - 2;
    expect(ringGeometry(shown, () => true)).toEqual({
      left: 398, top: 298, width: 84, height: 34, reachTop: reach, reachRight: reach, reachBottom: reach, reachLeft: reach,
    });
  });

  it('draws its line inside a target flush with its scrollport and spreads only where there is room', () => {
    const port = { left: 0, top: 100, right: 600, bottom: 400 };
    const shown = { left: 20, top: 100, right: 580, bottom: 156 };
    const ring = ringGeometry(shown, (x, y) => inside(x, y, port))!;
    expect(ring.top).toBe(100);
    expect(ring.height).toBe(56);
    expect([ring.reachTop, ring.reachBottom]).toEqual([0, RING_REACH]);
  });

  it('covers a target at a fractional pixel between lines of text by rounding out into the gap', () => {
    // A link in a list, with text a pixel above and below it.
    const shown = { left: 1040, top: 446.125, right: 1119, bottom: 462.125 };
    const ring = ringGeometry(shown, (_, y) => y > 445 && y < 463.5)!;
    expect(ring.top).toBe(446);
    expect(ring.top + ring.height).toBe(463);
    expect([ring.reachTop, ring.reachBottom]).toEqual([0, 0]);
  });
});
