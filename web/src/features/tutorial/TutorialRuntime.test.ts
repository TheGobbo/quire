import { describe, expect, it } from 'vitest';
import { type PlacementInput, placeGuide, shouldAdvance } from './TutorialRuntime';

const DESKTOP: PlacementInput = {
  phone: false,
  roomy: true,
  beside: true,
  modal: false,
  inspectorOpen: false,
  shortInspector: false,
  editReviewOpen: false,
  folded: false,
  bottomBusy: false,
  bottomSheet: false,
};

describe('placeGuide', () => {
  it('shows the rail beside the workspace and keeps dialogs clear of it', () => {
    expect(placeGuide(DESKTOP)).toMatchObject({ surface: 'rail', lane: true, lit: false });
    expect(placeGuide({ ...DESKTOP, modal: true })).toMatchObject({
      surface: 'rail',
      lit: true,
      lane: true,
      stripLayer: false,
    });
  });

  it('moves to the strip at a dialog foot when the dialog needs the whole window', () => {
    expect(placeGuide({ ...DESKTOP, beside: false, modal: true })).toMatchObject({
      surface: 'strip',
      stripLayer: true,
      railSlot: true,
      lit: false,
      lane: false,
    });
    expect(placeGuide({ ...DESKTOP, folded: true, modal: true })).toMatchObject({
      surface: 'strip',
      stripLayer: true,
      stripSpacer: true,
    });
  });

  it('pins above a tall inspector and keeps the rail beside Edit Review where it fits', () => {
    expect(placeGuide({ ...DESKTOP, inspectorOpen: true }).surface).toBe('pin');
    expect(placeGuide({ ...DESKTOP, inspectorOpen: true, modal: true }).surface).toBe('pin');
    expect(placeGuide({ ...DESKTOP, roomy: false, beside: false, inspectorOpen: true }).surface).toBe('pin');
    const short = { ...DESKTOP, inspectorOpen: true, shortInspector: true };
    expect(placeGuide(short).surface).toBe('strip');
    expect(placeGuide({ ...short, modal: true })).toMatchObject({ surface: 'strip', stripLayer: true });
    expect(placeGuide({ ...DESKTOP, editReviewOpen: true }).surface).toBe('rail');
    expect(placeGuide({ ...DESKTOP, roomy: false, beside: false, editReviewOpen: true }).surface).toBe('strip');
  });

  it('never folds the desktop guide to the strip by itself while a window wide enough for the rail has no dialog', () => {
    for (const inspectorOpen of [false, true]) {
      for (const editReviewOpen of [false, true]) {
        const surface = placeGuide({ ...DESKTOP, inspectorOpen, editReviewOpen }).surface;
        expect(surface, `inspector ${inspectorOpen}, review ${editReviewOpen}`).not.toBe('strip');
        expect(surface).not.toBe('none');
      }
    }
  });

  it('uses the phone dock, the strip under a sheet, and yields the bottom slot', () => {
    const phone = { ...DESKTOP, phone: true, roomy: false, beside: false };
    expect(placeGuide(phone).surface).toBe('phoneDock');
    expect(placeGuide({ ...phone, folded: true }).surface).toBe('strip');
    expect(placeGuide({ ...phone, modal: true })).toMatchObject({ surface: 'strip', stripLayer: true });
    expect(placeGuide({ ...phone, bottomBusy: true }).surface).toBe('none');
    // A sheet over the key bar brings the strip back at its foot.
    expect(placeGuide({ ...phone, bottomBusy: true, modal: true })).toMatchObject({
      surface: 'strip',
      stripLayer: true,
    });
    expect(placeGuide({ ...phone, bottomSheet: true })).toMatchObject({
      surface: 'strip',
      stripLayer: true,
    });
  });
});

describe('shouldAdvance', () => {
  it('moves on only once every row latched on a visit that began with an open row', () => {
    for (let rows = 1; rows <= 3; rows += 1) {
      for (let latched = 0; latched <= rows; latched += 1) {
        expect(shouldAdvance(rows, { latched, armed: true })).toBe(latched === rows);
        // A step already complete on arrival waits for Next, so Back never bounces forward.
        expect(shouldAdvance(rows, { latched, armed: false })).toBe(false);
      }
    }
  });
});
