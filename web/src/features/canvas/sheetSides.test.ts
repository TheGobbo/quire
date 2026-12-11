import { describe, expect, it } from 'vitest';
import type { DuplexMode } from '@/client/types';
import { fitScale, STAGE_PAD, type Size } from './canvasHooks';
import {
  SHEET_SIDE_GAP,
  type SheetSidesInput,
  sheetSidePages,
  sheetSidesLayout,
  stepSheet,
} from './sheetSides';
import { decodeOutputSide } from './spreadMath';

const PORTRAIT: Size = { width: 595.28, height: 841.89 };
const LANDSCAPE: Size = { width: 841.89, height: 595.28 };
const WIDE: Size = { width: 1100, height: 700 };
const TALL: Size = { width: 700, height: 1300 };

const input = (over: Partial<SheetSidesInput>): SheetSidesInput => ({
  stage: WIDE,
  sheet: PORTRAIT,
  pad: STAGE_PAD,
  mode: 'spread',
  zoom: 1,
  phone: false,
  lowMemory: false,
  duplexMode: 'duplex',
  ...over,
});

describe('sheetSidesLayout', () => {
  it('puts a portrait sheet side by side on a wide stage and a landscape sheet stacked on a tall one', () => {
    expect(sheetSidesLayout(input({ sheet: PORTRAIT, stage: WIDE })).arrangement).toBe('row');
    expect(sheetSidesLayout(input({ sheet: LANDSCAPE, stage: TALL })).arrangement).toBe('column');
    expect(sheetSidesLayout(input({ sheet: LANDSCAPE, stage: WIDE })).arrangement).toBe('single');
    expect(sheetSidesLayout(input({ sheet: PORTRAIT, stage: TALL })).arrangement).toBe('single');
  });

  it('shows one side on a phone, in low memory, away from Fit, and for one-sided output', () => {
    const cases: Partial<SheetSidesInput>[] = [
      { phone: true },
      { lowMemory: true },
      { mode: 'width' },
      { mode: 'stepped', zoom: 0.5 },
      { duplexMode: 'fronts_only' },
      { duplexMode: 'backs_only' },
      { stage: { width: 0, height: 0 } },
    ];
    for (const c of cases) {
      expect(sheetSidesLayout(input(c)).arrangement, JSON.stringify(c)).toBe('single');
    }
    expect(sheetSidesLayout(input({ duplexMode: 'manual_duplex' })).arrangement).toBe('row');
  });

  it('never shrinks a side to show both, and both always fit the stage', () => {
    for (const sheet of [PORTRAIT, LANDSCAPE, { width: 1224, height: 792 }]) {
      for (let width = 300; width <= 2600; width += 50) {
        for (let height = 300; height <= 1800; height += 50) {
          const stage = { width, height };
          const layout = sheetSidesLayout(input({ stage, sheet }));
          expect(layout.scale).toBe(fitScale(stage, sheet, STAGE_PAD, 1, 'spread'));
          if (layout.arrangement === 'single') continue;
          const availW = width - STAGE_PAD.inline * 2;
          const availH = height - STAGE_PAD.top - STAGE_PAD.bottom;
          const row = layout.arrangement === 'row';
          const contentW = (row ? 2 : 1) * sheet.width * layout.scale + (row ? SHEET_SIDE_GAP : 0);
          const contentH = (row ? 1 : 2) * sheet.height * layout.scale + (row ? 0 : SHEET_SIDE_GAP);
          expect(contentW).toBeLessThanOrEqual(availW + 1e-9);
          expect(contentH).toBeLessThanOrEqual(availH + 1e-9);
        }
      }
    }
  });
});

describe('sheetSidePages', () => {
  const modes: { duplexMode: DuplexMode; reverse: boolean }[] = [
    { duplexMode: 'duplex', reverse: true },
    { duplexMode: 'manual_duplex', reverse: true },
    { duplexMode: 'manual_duplex', reverse: false },
  ];

  it.each(modes)(
    'pairs the true front and back of one sheet ($duplexMode, reverse $reverse)',
    ({ duplexMode, reverse }) => {
      const totalSheets = 5;
      const numPages = totalSheets * 2;
      for (let idx = 0; idx < numPages; idx++) {
        const pair = sheetSidePages(idx, totalSheets, numPages, duplexMode, reverse);
        expect(pair).not.toBeNull();
        const shown = decodeOutputSide(idx, totalSheets, duplexMode, reverse);
        expect(pair!.sheetNum).toBe(shown.sheetNum);
        expect(decodeOutputSide(pair!.front, totalSheets, duplexMode, reverse)).toEqual({
          sheetNum: shown.sheetNum,
          side: 'front',
        });
        expect(decodeOutputSide(pair!.back, totalSheets, duplexMode, reverse)).toEqual({
          sheetNum: shown.sheetNum,
          side: 'back',
        });
        // Either side of a sheet opens the same pair.
        expect(sheetSidePages(pair!.back, totalSheets, numPages, duplexMode, reverse)).toEqual(pair);
      }
    },
  );

  it('pairs manual-duplex backs from the reversed second pass', () => {
    // 3 sheets: fronts 1, 2, 3, then backs 3, 2, 1.
    expect(sheetSidePages(0, 3, 6, 'manual_duplex', true)).toEqual({ sheetNum: 1, front: 0, back: 5 });
    expect(sheetSidePages(0, 3, 6, 'manual_duplex', false)).toEqual({
      sheetNum: 1,
      front: 0,
      back: 3,
    });
    expect(sheetSidePages(2, 3, 6, 'duplex', true)).toEqual({ sheetNum: 2, front: 2, back: 3 });
  });

  it('has no pair for one-sided output or a PDF missing the other side', () => {
    expect(sheetSidePages(0, 3, 3, 'fronts_only', true)).toBeNull();
    expect(sheetSidePages(0, 3, 3, 'backs_only', true)).toBeNull();
    expect(sheetSidePages(0, 3, 4, 'manual_duplex', true)).toBeNull();
    expect(sheetSidePages(0, 3, 0, 'duplex', true)).toBeNull();
  });
});

describe('stepSheet', () => {
  it.each(['duplex', 'manual_duplex'] as const)(
    'moves one whole sheet and keeps the side shown (%s)',
    (duplexMode) => {
      const totalSheets = 4;
      const numPages = 8;
      for (let idx = 0; idx < numPages; idx++) {
        const from = decodeOutputSide(idx, totalSheets, duplexMode, true);
        for (const delta of [-1, 1] as const) {
          const next = stepSheet(idx, delta, totalSheets, numPages, duplexMode, true);
          const target = from.sheetNum + delta;
          if (target < 1 || target > totalSheets) {
            expect(next).toBeNull();
            continue;
          }
          expect(decodeOutputSide(next!, totalSheets, duplexMode, true)).toEqual({
            sheetNum: target,
            side: from.side,
          });
        }
      }
    },
  );
});
