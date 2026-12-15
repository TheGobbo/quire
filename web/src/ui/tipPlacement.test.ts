import { describe, expect, it } from 'vitest';
import { placeTip, type TipAnchor } from './tipPlacement';

function box(left: number, top: number, width: number, height: number) {
  return { left, top, right: left + width, bottom: top + height };
}

function anchor(overrides: Partial<TipAnchor> = {}): TipAnchor {
  return {
    text: 'Hint',
    rect: box(200, 200, 40, 40),
    preferAbove: false,
    fromTouch: false,
    actions: [],
    previews: [],
    ...overrides,
  };
}

describe('tip placement', () => {
  it('honors the preferred side, reverses it for a protected region and leaves room for a finger', () => {
    for (const preferAbove of [true, false]) {
      const free = anchor({ preferAbove });
      const normal = placeTip(free, 140, 60, 440, 440);
      const touch = placeTip({ ...free, fromTouch: true }, 140, 60, 440, 440);
      expect(preferAbove ? normal.top + 60 < 200 : normal.top > 240).toBe(true);
      expect(preferAbove ? touch.top < normal.top : touch.top > normal.top).toBe(true);

      const blocked = box(100, normal.top, 240, 60);
      for (const region of [{ actions: [blocked] }, { previews: [blocked] }]) {
        const other = placeTip({ ...free, ...region }, 140, 60, 440, 440);
        expect(preferAbove ? other.top > 240 : other.top + 60 < 200).toBe(true);
      }
    }
  });

  it('keeps edge and pointer tips clear of a footer whenever there is room above the target', () => {
    for (const width of [320, 390, 768, 1024]) {
      for (const left of [1, width / 2, width - 32]) {
        for (const height of [27, 57, 131]) {
          for (const rect of [box(left, 320, 30, 30), box(left, 330, 0, 20)]) {
            const footer = box(0, 365, width, 90);
            const tip = placeTip(anchor({ rect, actions: [footer] }), 224, height, width, 455);
            expect(tip.top + height).toBeLessThan(rect.top);
            expect(tip.left).toBeGreaterThan(0);
            expect(tip.left + 224).toBeLessThan(width);
          }
        }
      }
    }
  });

  it('uses a side if both vertical slots are blocked and favors actions over a watched preview', () => {
    const protectedSpace = anchor({ actions: [box(0, 245, 440, 195)], previews: [box(0, 0, 440, 195)] });
    const side = placeTip(protectedSpace, 140, 30, 440, 440);
    expect(side.left > 240 || side.left + 140 < 200).toBe(true);
    const wide = placeTip(protectedSpace, 300, 30, 440, 440);
    expect(wide.top + 30).toBeLessThan(200);
  });

  it('leaves a watched row’s readout and adjacent actions visible above a footer', () => {
    for (const width of [140, 160]) {
      const siblings = [box(195, 410, 95, 36), box(16, 356, 358, 46)];
      const row = anchor({
        rect: box(296, 410, 67, 36),
        previews: siblings,
        actions: [box(0, 450, 390, 60)],
      });
      const tip = placeTip(row, width, 27, 390, 510);
      expect(tip.left + width).toBeLessThan(siblings[0].left);
      expect(tip.top).toBeGreaterThan(siblings[1].bottom);
      expect(tip.top + 27).toBeLessThan(450);
    }
  });

  it('lifts a bottom-bar hint past the pager and notices only where their columns intersect', () => {
    const footer = box(0, 760, 1024, 40);
    const pager = box(322, 704, 380, 48);
    const notice = box(312, 636, 400, 60);
    for (const height of [27, 42, 72]) {
      for (const actions of [[pager, notice, footer], [footer, notice, pager], [footer, pager]]) {
        const bar = anchor({ rect: box(498, 760, 28, 40), actions, bottomBar: true });
        const center = placeTip(bar, 224, height, 1024, 800);
        const first = actions.includes(notice) ? notice : pager;
        expect(center.top + height).toBeLessThan(first.top);
        const edge = placeTip({ ...bar, rect: box(16, 760, 40, 40) }, 224, height, 1024, 800);
        expect(edge.top + height).toBeLessThan(footer.top);
        expect(edge.top + height).toBeGreaterThan(pager.top);
      }
    }
  });

  it('clears both rows of a compact tool group but stays next to a tool on a tall rail', () => {
    for (const group of [box(12, 210, 82, 104), box(12, 12, 82, 960)]) {
      for (const y of [236, 274]) {
        const rect = box(16, y, 36, 36);
        const tip = placeTip(anchor({ rect, previews: [group] }), 80, 27, 390, 980);
        expect(tip.top + 27 <= group.top || tip.top >= group.bottom || tip.left >= group.right).toBe(true);
        if (tip.left >= group.right) {
          expect(tip.top).toBeGreaterThanOrEqual(rect.top);
          expect(tip.top + 27).toBeLessThanOrEqual(rect.bottom);
        }
      }
    }
  });

  it('keeps the dismiss and footer reachable when a tall tip cannot clear its trigger', () => {
    const squeezed = anchor({
      rect: box(190, 115, 130, 22),
      actions: [box(340, 4, 40, 40), box(0, 239, 390, 61)],
    });
    const tip = placeTip(squeezed, 224, 135, 390, 300);
    expect(tip.left + 224 < 340 || tip.top > 44).toBe(true);
    expect(tip.top + 135).toBeLessThan(239);
  });

  it('yields edge padding when only the measured hint fits the viewport', () => {
    const tip = placeTip(anchor(), 224, 130, 229, 134);
    expect(tip.left).toBeGreaterThanOrEqual(0);
    expect(tip.top).toBeGreaterThanOrEqual(0);
    expect(tip.left + 224).toBeLessThanOrEqual(229);
    expect(tip.top + 130).toBeLessThanOrEqual(134);
  });

  it('stays deterministic and fully inside a short viewport even when no adjacent slot fits', () => {
    const squeezed = anchor({ rect: box(100, 95, 140, 40), actions: [box(0, 180, 340, 60)] });
    for (const height of [110, 140, 170]) {
      const tip = placeTip(squeezed, 224, height, 340, 240);
      expect(tip.top).toBeGreaterThan(0);
      expect(tip.top + height).toBeLessThanOrEqual(180);
      expect(placeTip(squeezed, 224, height, 340, 240)).toEqual(tip);
    }
  });
});
