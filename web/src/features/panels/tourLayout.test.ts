import { describe, expect, it } from 'vitest';
import {
  arrowEdge,
  centerLayout,
  clampLayout,
  computeLayout,
  dockToDialog,
  needsDialogRightLane,
  prefersBannerTour,
  TOUR_CARD_WIDTH,
  TOUR_DOCKED_WIDTH,
  TOUR_GAP,
  TOUR_MARGIN,
  TOUR_MOBILE_BANNER_MAX_HEIGHT,
  TOUR_MOBILE_BANNER_MAX_WIDTH,
  TOUR_RIGHT_LANE,
  TOUR_SHEET_MAX_HEIGHT,
  TOUR_SHEET_MAX_WIDTH,
  tourCardWidth,
  type RectLike,
  type TourLayout,
  type ViewportSize,
} from './tourLayout';

function rect(left: number, top: number, width: number, height: number): RectLike {
  return { left, top, width, height, right: left + width, bottom: top + height };
}

/** Where the arrow tip of a facing card sits, or null for placements without an arrow. */
function arrowTip(layout: TourLayout, cardW: number, cardH: number): { x: number; y: number } | null {
  const { top, left } = layout.card;
  switch (arrowEdge(layout.placement)) {
    case 'top':
      return { x: left + layout.arrow, y: top };
    case 'bottom':
      return { x: left + layout.arrow, y: top + cardH };
    case 'left':
      return { x: left, y: top + layout.arrow };
    case 'right':
      return { x: left + cardW, y: top + layout.arrow };
    default:
      return null;
  }
}

/** The card faces its ring: the arrow sits on the edge toward it and lines up with the ring. */
function expectFacesRing(layout: TourLayout, cardW: number, cardH: number, context = '') {
  const tip = arrowTip(layout, cardW, cardH);
  expect(tip, `${context}: arrow edge`).not.toBeNull();
  const ring = layout.ring!;
  const edge = arrowEdge(layout.placement);
  if (edge === 'top' || edge === 'bottom') {
    expect(tip!.x, `${context}: arrow x on the ring`).toBeGreaterThanOrEqual(ring.left);
    expect(tip!.x, `${context}: arrow x on the ring`).toBeLessThanOrEqual(ring.left + ring.width);
    if (edge === 'top') expect(tip!.y).toBeGreaterThanOrEqual(ring.top + ring.height);
    else expect(tip!.y).toBeLessThanOrEqual(ring.top);
  } else {
    expect(tip!.y, `${context}: arrow y on the ring`).toBeGreaterThanOrEqual(ring.top);
    expect(tip!.y, `${context}: arrow y on the ring`).toBeLessThanOrEqual(ring.top + ring.height);
    if (edge === 'left') expect(tip!.x).toBeGreaterThanOrEqual(ring.left + ring.width);
    else expect(tip!.x).toBeLessThanOrEqual(ring.left);
  }
}

const VIEWPORT = { width: 1366, height: 860 };

describe('tourLayout', () => {
  it('clears the open ribbon panel vertically when highlighting a ribbon tab', () => {
    // Top bar tab sits at y = 6..36; open ribbon panel extends down to y = 128.
    const fileTab = rect(340, 6, 56, 30);
    const openRibbonBottom = 128;

    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, openRibbonBottom);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBeGreaterThanOrEqual(openRibbonBottom + TOUR_GAP);
    // Ring still tightly wraps the tab itself.
    expect(layout.ring?.top).toBe(2);
    expect(layout.ring?.left).toBe(336);
  });

  it('anchors directly under the tab when the ribbon is collapsed', () => {
    const fileTab = rect(340, 6, 56, 30);
    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, null);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBe(fileTab.bottom + TOUR_GAP);
  });

  it('places the card to the left of an open right tool panel when targeting controls inside it', () => {
    const rightPanel = rect(960, 128, 406, 700);
    const applyBtn = rect(1200, 200, 120, 32);
    const layout = computeLayout(applyBtn, 344, 160, null, rightPanel, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(rightPanel.left - TOUR_GAP);
  });

  it('places the card to the right of a center-left review column so diff cards stay unobstructed', () => {
    const reviewCol = rect(240, 128, 472, 700);
    const applyBtn = rect(560, 780, 136, 32);
    const layout = computeLayout(applyBtn, 344, 160, null, reviewCol, VIEWPORT, 128);
    expect(layout.placement).toBe('right');
    expect(layout.card.left).toBeGreaterThanOrEqual(reviewCol.right + TOUR_GAP);
  });

  it('docks beside an open dialog and rings its exit button without overlapping the dialog', () => {
    const dialogRect = rect(383, 180, 600, 480);
    const saveBtn = rect(880, 610, 80, 32);
    const layout = dockToDialog(
      { rect: dialogRect, anchor: saveBtn },
      312,
      160,
      VIEWPORT,
    );
    expect(layout.docked).toBe(true);
    expect(layout.placement).toBe('right');
    expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
    expect(layout.ring).not.toBeNull();
  });

  it('places wide manuscript blocks in the left margin clear of the editor', () => {
    const blockCard = rect(420, 180, 680, 220);
    const layout = computeLayout(blockCard, 344, 160, null, null, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(blockCard.left - TOUR_GAP);
  });

  describe('keep-clear regions', () => {
    const CARD_H = 236;
    const RIBBON_BOTTOM = 128;
    const STATUS_TOP = 740;
    const PANE_W = 260;
    const HANDLE_W = 4;
    const COLUMN_MAX = 760;
    const PANEL_W = 348;
    const STATUS_H = 28;
    /** Shared area of two boxes, in square pixels. */
    const overlap = (card: RectLike, r: RectLike) =>
      Math.max(0, Math.min(card.right, r.right) - Math.max(card.left, r.left)) *
      Math.max(0, Math.min(card.bottom, r.bottom) - Math.max(card.top, r.top));
    const boxOf = (box: { top: number; left: number; width: number; height: number }) =>
      rect(box.left, box.top, box.width, box.height);

    /**
     * The Studio shell at a desktop size: the docked navigation pane, the centred manuscript
     * column (narrowed by the Smart Typography panel when open), the canvas pill of the Spread
     * view, and the paragraph Step 2 asks to fix, open in its editor under the sticky header.
     */
    function shell(vp: ViewportSize, paneOpen = true, panelOpen = false) {
      const statusTop = vp.height - STATUS_H;
      const canvasLeft = paneOpen ? PANE_W + HANDLE_W : 0;
      const canvasRight = panelOpen ? vp.width - PANEL_W : vp.width;
      const columnW = Math.min(COLUMN_MAX, canvasRight - canvasLeft - 24);
      const columnLeft = canvasLeft + (canvasRight - canvasLeft - columnW) / 2;
      const column = rect(columnLeft, RIBBON_BOTTOM + 16, columnW, statusTop - RIBBON_BOTTOM - 16);
      const pane = rect(0, RIBBON_BOTTOM, PANE_W, statusTop - RIBBON_BOTTOM);
      const block = rect(column.left + 11, column.top + 56, column.width - 22, 200);
      return {
        statusTop,
        column,
        pane: paneOpen ? [pane] : [],
        block,
        keepClear: paneOpen ? [pane, block] : [block],
        panel: rect(canvasRight, RIBBON_BOTTOM, vp.width - canvasRight, statusTop - RIBBON_BOTTOM),
        pill: rect((canvasLeft + canvasRight) / 2 - 210, statusTop - 42, 420, 32),
      };
    }

    /** Targets in the ribbon or the header above it, which keep the card right under the ribbon. */
    const RIBBON_TARGETS = new Set([
      'Text view switch',
      'Edit tab',
      'Smart Typography',
      'step 2, Smart Typography',
      'step 5, Images',
      'step 5, Edit tab',
      'step 7, Text view',
      'step 9, Save',
      'step 9, File tab',
      'step 10, Quick Find',
    ]);

    /**
     * The card sits `TOUR_GAP` under the ribbon, clear of the pane by the same gap, with its
     * arrow on the top edge as close to the target's centre as that edge allows.
     */
    function expectUnderRibbon(
      layout: TourLayout,
      target: RectLike,
      pane: RectLike | null,
      context: string,
    ) {
      expect(layout.placement, `${context}: placement`).toBe('below');
      expect(arrowEdge(layout.placement)).toBe('top');
      expect(layout.card.top, `${context}: right under the ribbon`).toBe(RIBBON_BOTTOM + TOUR_GAP);
      if (pane) expect(layout.card.left, `${context}: clear of the pane`).toBeGreaterThanOrEqual(pane.right + TOUR_GAP);
      const cx = target.left + target.width / 2;
      expect(layout.arrow, `${context}: arrow toward the target`).toBe(
        Math.round(Math.min(Math.max(20, cx - layout.card.left), TOUR_CARD_WIDTH - 20)),
      );
    }

    /**
     * Each Step 2 state (see tourSteps.ts): the ring target, the regions kept clear, and the
     * regions that yield to a card beside its target. Once saved, the paragraph keeps focus until
     * the user clicks elsewhere.
     */
    function step2States(vp: ViewportSize, paneOpen: boolean) {
      const s = shell(vp, paneOpen);
      const saved = rect(s.block.left, s.block.top, s.block.width, 130);
      const withPanel = shell(vp, paneOpen, true);
      return [
        { name: 'Text view switch', target: rect(vp.width - 420, 6, 64, 28), keepClear: [...s.pane, s.pill], yieldClear: [], panel: null },
        { name: 'paragraph to fix', target: s.block, keepClear: [...s.pane, s.block], yieldClear: [], panel: null },
        {
          name: 'its Save button',
          target: rect(s.block.right - 180, s.block.bottom - 34, 64, 26),
          keepClear: [...s.pane, s.block],
          yieldClear: [],
          panel: null,
        },
        { name: 'Edit tab', target: rect(280, 6, 56, 30), keepClear: s.pane, yieldClear: [saved], panel: null },
        { name: 'Smart Typography', target: rect(96, 52, 88, 64), keepClear: s.pane, yieldClear: [saved], panel: null },
        {
          name: 'Apply in the panel',
          target: rect(withPanel.panel.left + 200, 420, 120, 32),
          keepClear: withPanel.pane,
          yieldClear: [],
          panel: withPanel.panel,
        },
      ].map((state) => ({ ...state, pane: state.panel ? (withPanel.pane[0] ?? null) : (s.pane[0] ?? null) }));
    }

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1440, height: 900 },
      { width: 1024, height: 768 },
    ]) {
      for (const paneOpen of [true, false]) {
        const where = `${vp.width}x${vp.height}, pane ${paneOpen ? 'open' : 'closed'}`;

        it(`floats every Step 2 card beside its target or right under the ribbon, never over the pane, at ${where}`, () => {
          const statusTop = vp.height - STATUS_H;
          const chrome = [rect(0, 0, vp.width, RIBBON_BOTTOM), rect(0, statusTop, vp.width, STATUS_H)];
          for (const { name, target, keepClear, yieldClear, panel, pane } of step2States(vp, paneOpen)) {
            const context = `${name} at ${where}`;
            const free = computeLayout(target, TOUR_CARD_WIDTH, CARD_H, null, panel, vp, RIBBON_BOTTOM);
            const layout = computeLayout(
              target,
              TOUR_CARD_WIDTH,
              CARD_H,
              null,
              panel,
              vp,
              RIBBON_BOTTOM,
              keepClear,
              yieldClear,
            );
            expect(layout.placement, context).not.toBe('banner');
            expect(layout.docked).toBe(false);
            expect(layout.ring).toEqual(free.ring);
            if (RIBBON_TARGETS.has(name)) expectUnderRibbon(layout, target, pane, context);
            else expectFacesRing(layout, TOUR_CARD_WIDTH, CARD_H, context);
            const card = rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, CARD_H);
            const regions = [boxOf(layout.ring!), ...keepClear, ...chrome, ...(panel ? [panel] : [])];
            for (const region of regions) expect(overlap(card, region), context).toBe(0);
            expect(card.left).toBeGreaterThanOrEqual(TOUR_MARGIN);
            expect(card.right).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
          }
        });
      }
    }

    it('slides just past a region with fractional edges, keeping the full gap', () => {
      const vp = { width: 1024, height: 768 };
      const pill = rect(434.25, STATUS_TOP - 42.5, 420, 32);
      const toggle = rect(vp.width - 160, STATUS_TOP + 3, 140, 20);
      const above = computeLayout(toggle, TOUR_CARD_WIDTH, 224, null, null, vp, RIBBON_BOTTOM, [pill]);
      expect(above.placement).toBe('above');
      expect(above.card.top).toBe(Math.floor(pill.top - TOUR_GAP - 224));
      // Under the ribbon, right of a pane measured at a fractional width.
      const pane = rect(0, 126.5, 260.25, 615.5);
      const under = computeLayout(rect(8, 52, 60, 62), TOUR_CARD_WIDTH, 151, null, null, vp, 126.5, [pane]);
      expect(under.card).toEqual({ top: Math.ceil(126.5 + TOUR_GAP), left: Math.ceil(pane.right + TOUR_GAP) });
    });

    it('keeps the Step 2 card right under the ribbon after the save, over the canvas and off the pane', () => {
      // The owner's Studio: the pane widened to 413px, the saved paragraph right of it, still
      // holding focus. Before, the card slid down past the paragraph, 245px off its target.
      const vp = { width: 1270, height: 640 };
      const smartBtn = rect(105, 43, 120, 69);
      const pane = rect(0, 127, 413, 470);
      const paragraph = rect(680, 200, 560, 140);
      const ribbonBottom = 126;
      const layout = computeLayout(smartBtn, TOUR_CARD_WIDTH, 215, null, null, vp, ribbonBottom, [pane], [
        paragraph,
      ]);
      expect(layout.placement).toBe('below');
      expect(arrowEdge(layout.placement)).toBe('top');
      expect(layout.card).toEqual({ top: ribbonBottom + TOUR_GAP, left: pane.right + TOUR_GAP });
      // The arrow stays as close to the button as the card's top edge allows.
      expect(layout.arrow).toBe(20);
      expect(overlap(rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, 215), pane)).toBe(0);
    });

    it('re-places the card when the Step 2 target moves from the paragraph to the ribbon', () => {
      const vp = { width: 1366, height: 768 };
      const s = shell(vp);
      const [pane] = s.pane;
      const save = rect(s.block.right - 180, s.block.bottom - 34, 64, 26);
      const smartBtn = rect(96, 52, 88, 64);
      const before = computeLayout(save, TOUR_CARD_WIDTH, CARD_H, null, null, vp, RIBBON_BOTTOM, [pane, s.block]);
      const after = computeLayout(smartBtn, TOUR_CARD_WIDTH, CARD_H, null, null, vp, RIBBON_BOTTOM, [pane], [s.block]);
      expect(after.ring).not.toEqual(before.ring);
      expect(after.card).not.toEqual(before.card);
      expectUnderRibbon(after, smartBtn, pane, 'Smart Typography after the save');
    });

    it('puts the arrow on the card edge that faces a sidebar row, level with its centre', () => {
      const vp = { width: 1366, height: 768 };
      const pane = rect(0, RIBBON_BOTTOM, PANE_W, STATUS_TOP - RIBBON_BOTTOM);
      const row = rect(8, 360, 244, 30);
      const layout = computeLayout(row, TOUR_CARD_WIDTH, 151, null, null, vp, RIBBON_BOTTOM, [pane]);
      expect(layout.placement).toBe('right');
      expect(arrowEdge(layout.placement)).toBe('left');
      expect(layout.card.left).toBeGreaterThanOrEqual(PANE_W + TOUR_GAP);
      expect(layout.card.left - row.right).toBeLessThanOrEqual(2 * TOUR_GAP);
      expect(layout.card.top + layout.arrow).toBe(row.top + row.height / 2);
      expect(overlap(rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, 151), pane)).toBe(0);
    });

    it('never leaves a shifted card diagonal to its target', () => {
      // Below the row is the pane; sliding right of it would put the card below and beside the
      // row at once, with an arrow on its top edge pointing at nothing.
      const vp = { width: 1366, height: 768 };
      const pane = rect(0, RIBBON_BOTTOM, PANE_W, STATUS_TOP - RIBBON_BOTTOM);
      for (let top = RIBBON_BOTTOM + 20; top < STATUS_TOP - 60; top += 37) {
        const row = rect(8, top, 244, 30);
        const layout = computeLayout(row, TOUR_CARD_WIDTH, 151, null, null, vp, RIBBON_BOTTOM, [pane]);
        expect(arrowEdge(layout.placement), `row at ${top}`).toBe('left');
        expectFacesRing(layout, TOUR_CARD_WIDTH, 151, `row at ${top}`);
      }
    });

    it('turns into the banner only when the edited paragraph leaves no floating spot, and holds it once pushed', () => {
      const vp = { width: 1366, height: 768 };
      const s = shell(vp);
      const [pane] = s.pane;
      const tall = rect(s.block.left, s.block.top, s.block.width, s.statusTop - 14 - s.block.top);
      const layout = computeLayout(tall, TOUR_CARD_WIDTH, CARD_H, null, null, vp, RIBBON_BOTTOM, [pane, tall]);
      expect(layout.placement).toBe('banner');
      expect(layout.card).toEqual({ top: 0, left: 0 });
      expect(layout.docked).toBe(false);
      expect(layout.ring).toEqual(computeLayout(tall, TOUR_CARD_WIDTH, CARD_H, null, null, vp).ring);

      const push = 52;
      const down = (r: RectLike) => rect(r.left, r.top + push, r.width, r.height - push);
      const pushed = computeLayout(
        down(tall),
        TOUR_CARD_WIDTH,
        CARD_H,
        null,
        null,
        vp,
        RIBBON_BOTTOM + push,
        [down(pane), down(tall)],
      );
      expect(pushed.placement).toBe('banner');
    });

    // Steps 2, 5, 7, 8, 9 and 10 ring a control in the top bar, the ribbon, or the status bar
    // (see tourSteps.test.ts) while the user works in the pane or the manuscript.
    const stepTargets = (vp: ViewportSize, inspectorTop: number): Array<[string, RectLike]> => [
      ['step 2, Smart Typography', rect(96, 52, 88, 64)],
      ['step 5, Images', rect(300, 52, 72, 64)],
      ['step 5, Edit tab', rect(280, 6, 56, 30)],
      ['step 7, Text view', rect(vp.width - 420, 6, 64, 28)],
      ['step 8, Craft Inspector toggle', rect(vp.width - 160, STATUS_TOP + 4, 140, 20)],
      ['step 8, Craft Inspector close', rect(vp.width - 40, inspectorTop + 6, 24, 24)],
      ['step 9, Save', rect(96, 52, 88, 64)],
      ['step 9, File tab', rect(224, 6, 48, 30)],
      ['step 10, Quick Find', rect(vp.width - 230, 6, 90, 28)],
    ];

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1024, height: 768 },
    ]) {
      for (const view of ['text', 'spread'] as const) {
        for (const inspectorOpen of [false, true]) {
          const where = `${vp.width}x${vp.height}, ${view} view, inspector ${inspectorOpen ? 'open' : 'closed'}`;

          it(`floats clear of its target, the pane, the canvas pill and the ribbon on steps 2, 5, 7, 8, 9, 10 at ${where}`, () => {
            // An open Craft Inspector takes the lower part of the shell from the pane and the canvas.
            const shellBottom = inspectorOpen ? 480 : STATUS_TOP;
            const s = shell(vp);
            const pane = rect(0, RIBBON_BOTTOM, PANE_W, shellBottom - RIBBON_BOTTOM);
            const pill = rect(s.pill.left, shellBottom - 42, s.pill.width, s.pill.height);
            const paneControls = [
              rect(8, RIBBON_BOTTOM + 8, 120, 28), // left-tab-literary
              rect(132, RIBBON_BOTTOM + 8, 120, 28), // left-tab-physical
              rect(228, 300, 24, 24), // toggle-exclude-*
              rect(228, shellBottom - 40, 24, 24),
            ];
            const keepClear = view === 'text' ? [pane] : [pane, pill];

            for (const [name, target] of stepTargets(vp, shellBottom)) {
              const layout = computeLayout(
                target,
                TOUR_CARD_WIDTH,
                CARD_H,
                null,
                null,
                vp,
                RIBBON_BOTTOM,
                keepClear,
              );
              expect(layout.placement, `${name} at ${where}`).not.toBe('banner');
              if (RIBBON_TARGETS.has(name)) expectUnderRibbon(layout, target, pane, `${name} at ${where}`);
              else expectFacesRing(layout, TOUR_CARD_WIDTH, CARD_H, `${name} at ${where}`);
              const guarded = [rect(0, 0, vp.width, RIBBON_BOTTOM), ...paneControls, ...keepClear];
              const card = rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, CARD_H);
              const covered = [...guarded, boxOf(layout.ring!)].filter(
                (r) =>
                  card.left < r.right && card.right > r.left && card.top < r.bottom && card.bottom > r.top,
              );
              expect(covered, `${name} at ${where}`).toEqual([]);
            }
          });
        }
      }
    }

    describe('canvas pill under a status bar step', () => {
      const vp = { width: 1024, height: 768 };
      const CARD = 224;
      const pane = rect(0, RIBBON_BOTTOM, PANE_W, STATUS_TOP - RIBBON_BOTTOM);
      const ribbon = rect(0, 0, vp.width, RIBBON_BOTTOM);
      // The pill is centered in the canvas, 10px above the status bar.
      const pill = rect(434, STATUS_TOP - 42, 420, 32);
      const toggle = rect(vp.width - 160, STATUS_TOP + 3, 140, 20);

      it('sits above the pill on Step 8 at 1024x768 and covers no pill, pane or ribbon area', () => {
        const free = computeLayout(toggle, TOUR_CARD_WIDTH, CARD, null, null, vp, RIBBON_BOTTOM, [pane]);
        expect(free.placement).toBe('above');
        expect(overlap(rect(free.card.left, free.card.top, TOUR_CARD_WIDTH, CARD), pill)).toBeGreaterThan(0);

        const layout = computeLayout(
          toggle,
          TOUR_CARD_WIDTH,
          CARD,
          null,
          null,
          vp,
          RIBBON_BOTTOM,
          [pane, pill],
        );
        expect(layout.placement).toBe('above');
        expect(layout.ring).toEqual(free.ring);
        expect(layout.arrow).toBe(free.arrow);
        expect(layout.card.left).toBe(free.card.left);
        expect(layout.card.top).toBe(pill.top - TOUR_GAP - CARD);
        const card = rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, CARD);
        for (const region of [pill, pane, ribbon]) expect(overlap(card, region)).toBe(0);
      });

      it('becomes the banner when no room is left between the ribbon and the pill', () => {
        const tall = pill.top - TOUR_GAP - RIBBON_BOTTOM - TOUR_GAP + 1;
        const layout = computeLayout(
          toggle,
          TOUR_CARD_WIDTH,
          tall,
          null,
          null,
          vp,
          RIBBON_BOTTOM,
          [pane, pill],
        );
        expect(layout.placement).toBe('banner');
        // The banner lowers the ribbon and leaves the pill and the status bar in place.
        const pushed = computeLayout(
          toggle,
          TOUR_CARD_WIDTH,
          tall,
          null,
          null,
          vp,
          RIBBON_BOTTOM + 52,
          [rect(pane.left, pane.top + 52, pane.width, pane.height - 52), pill],
        );
        expect(pushed.placement).toBe('banner');
      });

      it('lifts a corner card with no target above the pill', () => {
        const free = computeLayout(null, TOUR_CARD_WIDTH, CARD, null, null, vp, RIBBON_BOTTOM, [pane]);
        expect(free.placement).toBe('corner');
        expect(overlap(rect(free.card.left, free.card.top, TOUR_CARD_WIDTH, CARD), pill)).toBeGreaterThan(0);
        const layout = computeLayout(null, TOUR_CARD_WIDTH, CARD, null, null, vp, RIBBON_BOTTOM, [
          pane,
          pill,
        ]);
        expect(layout.placement).toBe('corner');
        expect(layout.card).toEqual({ top: pill.top - TOUR_GAP - CARD, left: free.card.left });
      });

      it('leaves a card that already clears the pill where it is', () => {
        const narrowPill = rect(434, STATUS_TOP - 42, 200, 32);
        const layout = computeLayout(
          toggle,
          TOUR_CARD_WIDTH,
          CARD,
          null,
          null,
          vp,
          RIBBON_BOTTOM,
          [pane, narrowPill],
        );
        expect(layout.card.top).toBe(toggle.top - TOUR_GAP - CARD);
      });
    });

    describe('Impose button of an un-imposed Sheets view under Step 8', () => {
      const CARD = 224;
      // Boxes measured in the Studio with the tutorial book on Step 8, Sheets view, not imposed.
      // The Impose button is centered in the canvas and the Craft Inspector toggle ends the
      // status bar, so the card above the toggle reaches the button once the canvas narrows.
      const shells = [
        {
          vp: { width: 1366, height: 768 },
          ribbonBottom: 126,
          pane: rect(0, 127, 260, 615),
          imposeBtn: rect(738, 501, 152, 34),
          toggle: rect(1236, 743, 124, 26),
          floats: true,
        },
        {
          vp: { width: 1024, height: 768 },
          ribbonBottom: 126,
          pane: rect(0, 127, 260, 615),
          imposeBtn: rect(567, 501, 152, 34),
          toggle: rect(894, 743, 124, 26),
          floats: false,
        },
        {
          vp: { width: 900, height: 700 },
          ribbonBottom: 157,
          pane: rect(0, 158, 260, 516),
          imposeBtn: rect(505, 483, 152, 34),
          toggle: rect(770, 675, 124, 26),
          floats: false,
        },
        {
          vp: { width: 760, height: 700 },
          ribbonBottom: 157,
          pane: rect(0, 158, 260, 516),
          imposeBtn: rect(435, 483, 152, 34),
          toggle: rect(630, 675, 124, 26),
          floats: false,
        },
      ];

      for (const { vp, ribbonBottom, pane, imposeBtn, toggle, floats } of shells) {
        const where = `${vp.width}x${vp.height}`;
        const ribbon = rect(0, 0, vp.width, ribbonBottom);
        const place = (cardH: number, keepClear: RectLike[]) =>
          computeLayout(toggle, TOUR_CARD_WIDTH, cardH, null, null, vp, ribbonBottom, keepClear);

        it(`covers no Impose button, pane or ribbon area at ${where}`, () => {
          const free = place(CARD, [pane]);
          expect(free.placement).toBe('above');
          const freeCard = rect(free.card.left, free.card.top, TOUR_CARD_WIDTH, CARD);
          // Without the button in the list the card covers it at every width but the widest.
          if (floats) expect(overlap(freeCard, imposeBtn)).toBe(0);
          else expect(overlap(freeCard, imposeBtn)).toBeGreaterThan(0);

          const layout = place(CARD, [pane, imposeBtn]);
          expect(layout.placement).toBe('above');
          expect(layout.ring).toEqual(free.ring);
          expect(layout.arrow).toBe(free.arrow);
          expect(layout.card.left).toBe(free.card.left);
          expect(layout.card.top).toBe(floats ? free.card.top : imposeBtn.top - TOUR_GAP - CARD);
          const card = rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, CARD);
          for (const region of [imposeBtn, pane, ribbon]) expect(overlap(card, region)).toBe(0);
          expect(card.top).toBeGreaterThanOrEqual(ribbonBottom + TOUR_GAP);
          expect(card.right).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
        });

        it(`is the banner or clear of the Impose button, pane and ribbon at any card height at ${where}`, () => {
          for (let cardH = 120; cardH <= 480; cardH += 12) {
            const layout = place(cardH, [pane, imposeBtn]);
            if (layout.placement === 'banner') {
              expect(layout.card).toEqual({ top: 0, left: 0 });
              continue;
            }
            const card = rect(layout.card.left, layout.card.top, TOUR_CARD_WIDTH, cardH);
            for (const region of [imposeBtn, pane, ribbon]) {
              expect(overlap(card, region), `card height ${cardH}`).toBe(0);
            }
          }
        });

        if (floats) continue;

        it(`becomes the banner when no room is left between the ribbon and the Impose button at ${where}`, () => {
          const tall = imposeBtn.top - TOUR_GAP - ribbonBottom - TOUR_GAP + 1;
          expect(place(tall - 1, [pane, imposeBtn]).placement).toBe('above');
          expect(place(tall, [pane, imposeBtn]).placement).toBe('banner');
          // The banner lowers the ribbon by its height and the centered button by half of it,
          // so the room between them only shrinks and the banner holds.
          const push = 52;
          const pushed = computeLayout(
            toggle,
            TOUR_CARD_WIDTH,
            tall,
            null,
            null,
            vp,
            ribbonBottom + push,
            [
              rect(pane.left, pane.top + push, pane.width, pane.height - push),
              rect(imposeBtn.left, imposeBtn.top + push / 2, imposeBtn.width, imposeBtn.height),
            ],
          );
          expect(pushed.placement).toBe('banner');
        });
      }
    });

    it('still floats over the Spread canvas when the card clears the navigation pane', () => {
      const vp = { width: 1366, height: 768 };
      const pane = rect(0, RIBBON_BOTTOM, PANE_W, STATUS_TOP - RIBBON_BOTTOM);
      const quickFind = rect(vp.width - 230, 6, 90, 28);
      const layout = computeLayout(quickFind, TOUR_CARD_WIDTH, CARD_H, null, null, vp, RIBBON_BOTTOM, [pane]);
      expect(layout.placement).toBe('below');
      expect(layout.card.left).toBeGreaterThanOrEqual(PANE_W);
      expect(layout.card.top).toBeGreaterThanOrEqual(RIBBON_BOTTOM + TOUR_GAP);
    });

    it('keeps the floating card in the canvas margin when it clears the pane and the paragraph', () => {
      const vp = { width: 1920, height: 1080 };
      const s = shell(vp);
      const layout = computeLayout(
        s.block,
        TOUR_CARD_WIDTH,
        CARD_H,
        null,
        null,
        vp,
        RIBBON_BOTTOM,
        s.keepClear,
      );
      expect(layout.placement).toBe('left');
      expect(layout.card.left).toBeGreaterThanOrEqual(PANE_W);
      expect(layout.card.left + TOUR_CARD_WIDTH).toBeLessThanOrEqual(s.column.left);
    });

    it('ignores keep-clear regions while docked to a dialog', () => {
      const vp = { width: 1366, height: 768 };
      const s = shell(vp);
      const dialogRect = rect(383, 180, 600, 400);
      const layout = computeLayout(
        null,
        TOUR_DOCKED_WIDTH,
        CARD_H,
        { rect: dialogRect, anchor: rect(880, 530, 80, 32) },
        null,
        vp,
        RIBBON_BOTTOM,
        s.keepClear,
      );
      expect(layout.docked).toBe(true);
      expect(layout.placement).toBe('right');
    });
  });

  describe('docking to large dialogs', () => {
    const CARD_H = 190;
    // Mirrors `.dialogContent` and its size classes in `ui.module.css`, with an optional lane.
    const centered = (vp: ViewportSize, maxW: number, h: number, lane = 0) => {
      const w = Math.min(maxW, vp.width - 32 - lane);
      return rect((vp.width - lane - w) / 2, (vp.height - h) / 2, w, h);
    };
    const sheet = (vp: ViewportSize) => rect(0, 0, vp.width, vp.height);
    const closeOf = (r: RectLike) => rect(r.right - 44, r.top + 10, 28, 28);
    const lane = (r: RectLike, vp: ViewportSize) =>
      needsDialogRightLane({ rect: r, anchor: null }, vp);

    it('matches the full-screen sheet breakpoint', () => {
      expect(TOUR_SHEET_MAX_WIDTH).toBe(1120);
      expect(TOUR_SHEET_MAX_HEIGHT).toBe(700);
      expect(TOUR_RIGHT_LANE).toBe(326);
    });

    it('needs no right lane for dialogs that already fit beside the card', () => {
      const hd = { width: 1920, height: 1080 };
      expect(lane(centered(hd, 1240, 840), hd)).toBe(false);
      const laptop = { width: 1366, height: 768 };
      expect(lane(centered(laptop, 460, 220), laptop)).toBe(false);
      expect(lane(centered(laptop, 640, 520), laptop)).toBe(false);
      const small = { width: 1280, height: 800 };
      expect(lane(centered(small, 460, 220), small)).toBe(false);
    });

    it('keeps the right lane on once the dialog narrows into it', () => {
      const laptop = { width: 1366, height: 768 };
      for (const maxW of [960, 1240]) {
        expect(lane(centered(laptop, maxW, 600), laptop)).toBe(true);
        expect(lane(centered(laptop, maxW, 600, TOUR_RIGHT_LANE), laptop)).toBe(true);
      }
      expect(centered(laptop, 1240, 600, TOUR_RIGHT_LANE).width).toBe(1008);
      const small = { width: 1280, height: 800 };
      expect(lane(centered(small, 640, 520), small)).toBe(true);
      expect(centered(small, 1240, 600, TOUR_RIGHT_LANE).width).toBe(922);
      expect(lane(centered(small, 1240, 600, TOUR_RIGHT_LANE), small)).toBe(true);
    });

    it('leaves full-screen sheets to the banner', () => {
      for (const vp of [
        { width: 1024, height: 768 },
        { width: 760, height: 700 },
      ]) {
        expect(lane(sheet(vp), vp)).toBe(false);
      }
    });

    for (const vp of [
      { width: 1366, height: 768 },
      { width: 1280, height: 800 },
    ]) {
      it(`docks the floating card right of a laned dialog at ${vp.width}x${vp.height}`, () => {
        for (const maxW of [640, 960, 1240]) {
          const unlaned = centered(vp, maxW, Math.min(vp.height * 0.88, 820));
          const dialogRect = lane(unlaned, vp)
            ? centered(vp, maxW, unlaned.height, TOUR_RIGHT_LANE)
            : unlaned;
          const layout = dockToDialog(
            { rect: dialogRect, anchor: closeOf(dialogRect) },
            TOUR_DOCKED_WIDTH,
            CARD_H,
            vp,
          );
          expect(layout.placement).toBe('right');
          expect(layout.docked).toBe(true);
          expect(layout.ring).not.toBeNull();
          expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
          expect(layout.card.left + TOUR_DOCKED_WIDTH).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
        }
      });
    }

    for (const vp of [
      { width: 1024, height: 768 },
      { width: 760, height: 700 },
    ]) {
      it(`becomes a banner over full-screen sheets at ${vp.width}x${vp.height}`, () => {
        const layout = dockToDialog(
          { rect: sheet(vp), anchor: closeOf(sheet(vp)) },
          TOUR_DOCKED_WIDTH,
          CARD_H,
          vp,
        );
        expect(layout.placement).toBe('banner');
        expect(layout.docked).toBe(true);
        expect(layout.card).toEqual({ top: 0, left: 0 });
        expect(layout.ring).not.toBeNull();

        // Stays a banner after the sheet moves down under it.
        const shifted = rect(0, 56, vp.width, vp.height - 56);
        expect(
          dockToDialog({ rect: shifted, anchor: null }, TOUR_DOCKED_WIDTH, CARD_H, vp).placement,
        ).toBe('banner');
      });
    }

    it('docks below a short dialog with no side room', () => {
      const vp = { width: 760, height: 700 };
      const dialogRect = rect(150, 240, 460, 220);
      const save = rect(510, 416, 80, 32);
      const layout = dockToDialog({ rect: dialogRect, anchor: save }, TOUR_DOCKED_WIDTH, CARD_H, vp);
      expect(layout.placement).toBe('below');
      expect(layout.card.top).toBe(dialogRect.bottom + TOUR_GAP);
    });
  });

  describe('viewport bounds and re-clamping invariants', () => {
    it('returns deterministic floating and docked card widths matching CSS bounds', () => {
      expect(tourCardWidth(false, { width: 1366, height: 768 })).toBe(TOUR_CARD_WIDTH);
      expect(tourCardWidth(true, { width: 1366, height: 768 })).toBe(TOUR_DOCKED_WIDTH);
      expect(tourCardWidth(false, { width: 320, height: 600 })).toBe(296);
      expect(tourCardWidth(true, { width: 320, height: 600 })).toBe(296);
    });

    it('re-clamps a layout when card width or height grows near viewport edges', () => {
      const vp = { width: 1366, height: 768 };
      // Simulates undocking from 312px to 344px at the right edge or growing taller near the bottom.
      const dockedRight = {
        ring: null,
        card: { top: 585, left: 1040 },
        placement: 'above' as const,
        arrow: 200,
        docked: false,
      };
      const clamped = clampLayout(dockedRight, TOUR_CARD_WIDTH, 220, vp);
      expect(clamped.card.left + TOUR_CARD_WIDTH).toBeLessThanOrEqual(vp.width - TOUR_MARGIN);
      expect(clamped.card.top + 220).toBeLessThanOrEqual(vp.height - TOUR_MARGIN);
      // Arrow tracks the horizontal shift so it still aims at the same anchor x.
      expect(clamped.card.left + clamped.arrow).toBe(dockedRight.card.left + dockedRight.arrow);

      const banner = {
        ring: null,
        card: { top: 0, left: 0 },
        placement: 'banner' as const,
        arrow: 0,
        docked: true,
      };
      expect(clampLayout(banner, TOUR_CARD_WIDTH, 220, vp)).toBe(banner);
    });

    it('keeps every computed non-banner card box strictly inside the viewport', () => {
      const cases: Array<{ target: RectLike | null; vp: ViewportSize; cardH: number }> = [
        { target: null, vp: { width: 1366, height: 768 }, cardH: 220 },
        { target: null, vp: { width: 360, height: 500 }, cardH: 240 },
        { target: rect(1280, 740, 80, 24), vp: { width: 1366, height: 768 }, cardH: 235 },
        { target: rect(1280, 920, 80, 24), vp: { width: 1366, height: 768 }, cardH: 235 },
        { target: rect(20, 10, 60, 28), vp: { width: 1024, height: 600 }, cardH: 220 },
      ];
      for (const { target, vp, cardH } of cases) {
        const cardW = tourCardWidth(false, vp);
        const layout = computeLayout(target, cardW, cardH, null, null, vp, 128);
        if (layout.placement === 'banner') continue;
        expect(layout.card.left).toBeGreaterThanOrEqual(0);
        expect(layout.card.top).toBeGreaterThanOrEqual(0);
        expect(layout.card.left + cardW).toBeLessThanOrEqual(vp.width);
        expect(layout.card.top + cardH).toBeLessThanOrEqual(vp.height);
      }
    });

    it('uses the top banner on mobile widths and short landscape heights, never on desktop test sizes', () => {
      expect(TOUR_MOBILE_BANNER_MAX_WIDTH).toBe(720);
      expect(TOUR_MOBILE_BANNER_MAX_HEIGHT).toBe(500);
      for (const mobile of [
        { width: 360, height: 740 },
        { width: 390, height: 844 },
        { width: 720, height: 800 },
        { width: 844, height: 390 },
      ]) {
        expect(prefersBannerTour(mobile)).toBe(true);
        const applyBtn = rect(240, 760, 120, 32);
        const stackedPanel = rect(0, 480, mobile.width, 320);
        const layout = computeLayout(applyBtn, 344, 160, null, stackedPanel, mobile, 128);
        expect(layout.placement).toBe('banner');
        expect(layout.docked).toBe(false);
        expect(layout.card).toEqual({ top: 0, left: 0 });
        expect(layout.ring).not.toBeNull();
      }
      for (const desktop of [
        { width: 760, height: 700 },
        { width: 1000, height: 680 },
        { width: 1024, height: 768 },
        { width: 1366, height: 768 },
      ]) {
        expect(prefersBannerTour(desktop)).toBe(false);
      }
    });

    it('places the floating card above a bottom-stacked tool panel on narrow desktop viewports', () => {
      const vp = { width: 760, height: 700 };
      const stackedPanel = rect(220, 380, 540, 290);
      const applyBtn = rect(600, 620, 120, 32);
      const layout = computeLayout(applyBtn, TOUR_CARD_WIDTH, 160, null, stackedPanel, vp, 128);
      expect(layout.placement).toBe('above');
      expect(layout.card.top + 160).toBeLessThanOrEqual(applyBtn.top - TOUR_GAP);
    });
  });

  describe('last step without a target', () => {
    for (const vp of [
      { width: 1366, height: 768 },
      { width: 860, height: 640 },
      { width: 390, height: 844 },
    ]) {
      it(`centres the card with no arrow at ${vp.width}x${vp.height}`, () => {
        const cardW = tourCardWidth(false, vp);
        const layout = centerLayout(cardW, 190, vp);
        expect(layout.placement).toBe('center');
        expect(arrowEdge(layout.placement)).toBeNull();
        expect(layout.ring).toBeNull();
        expect(Math.abs(layout.card.left + cardW / 2 - vp.width / 2)).toBeLessThanOrEqual(1);
        expect(Math.abs(layout.card.top + 95 - vp.height / 2)).toBeLessThanOrEqual(1);
      });
    }

    it('slides a centred card just clear of the navigation pane when it would touch it', () => {
      const vp = { width: 860, height: 640 };
      const pane = rect(0, 208, 260, 406);
      const layout = centerLayout(344, 169, vp, [pane]);
      expect(layout.placement).toBe('center');
      expect(layout.card.left).toBe(pane.right + TOUR_GAP);
      expect(layout.card.top).toBe(centerLayout(344, 169, vp).card.top);
      // Room on neither side: it stays centred.
      expect(centerLayout(344, 169, vp, [rect(0, 0, 860, 640)]).card).toEqual(centerLayout(344, 169, vp).card);
    });

    it('keeps a tall centred card inside the viewport', () => {
      const vp = { width: 390, height: 500 };
      const layout = centerLayout(344, 600, vp);
      expect(layout.card.top).toBe(0);
    });
  });
});
