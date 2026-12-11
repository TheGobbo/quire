import { describe, expect, it } from 'vitest';
import { type PlacementInput, placeGuide } from './TutorialRuntime';

const DESKTOP: PlacementInput = {
  phone: false,
  wide: true,
  beside: true,
  modal: false,
  inspectorOpen: false,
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

  it('pins above the inspector from 1280px, and folds to the strip below it or with Edit Review', () => {
    expect(placeGuide({ ...DESKTOP, inspectorOpen: true }).surface).toBe('pin');
    expect(placeGuide({ ...DESKTOP, inspectorOpen: true, modal: true }).surface).toBe('pin');
    expect(placeGuide({ ...DESKTOP, wide: false, inspectorOpen: true }).surface).toBe('strip');
    expect(placeGuide({ ...DESKTOP, editReviewOpen: true }).surface).toBe('strip');
  });

  it('uses the phone dock, the strip under a sheet, and yields the bottom slot', () => {
    const phone = { ...DESKTOP, phone: true, wide: false, beside: false };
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
