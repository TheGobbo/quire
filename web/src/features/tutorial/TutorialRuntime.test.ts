import { describe, expect, it } from 'vitest';
import { type PlacementInput, placeGuide } from './TutorialRuntime';

import { lessonResult } from './lessonResults';
import { STEPS } from './steps';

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

describe('lesson results', () => {
  it('holds every finished step and never repeats a partial result on reentry or reversal', () => {
    for (const step of STEPS) {
      const end = step.rows.length;
      for (let latched = 0; latched <= end; latched++) {
        const progress = { latched, skipped: [] };
        expect(!!lessonResult(step, progress)).toBe(latched === end);
        const checkpoint = ['edit.fixParagraph', 'inspect.showBreak', 'inspect.compileRestored']
          .includes(step.rows[latched - 1]?.id);
        const reviewed = Math.max(0, latched - 1);
        expect(!!lessonResult(step, progress, reviewed)).toBe(latched === end || checkpoint);
        if (checkpoint) {
          expect(lessonResult(step, { latched, skipped: [latched - 1] }, reviewed)).toBeNull();
        }
      }
    }
  });

  it('does not replay a saved paragraph when Smart Typography reloads its chapter', () => {
    const edit = STEPS.find((s) => s.id === 'edit')!;
    const saved = edit.rows.findIndex((row) => row.id === 'edit.fixParagraph') + 1;
    expect(lessonResult(edit, { latched: saved, skipped: [] }, 0)).toBe('tutorial.result.saved');
    for (const latched of [0, saved, saved + 1]) {
      expect(lessonResult(edit, { latched, skipped: [] }, saved)).toBeNull();
    }
  });

  it('retains a comparison when another action was already done, until acknowledged or undone', () => {
    const step = STEPS.find((s) => s.id === 'inspect')!;
    const compile = step.rows.findIndex((row) => row.id === 'inspect.compileRestored');
    const progress = { latched: compile + 2, skipped: [] };
    const result = lessonResult(step, progress, compile);
    expect(result).toBe('tutorial.result.restored');
    const next = { ...progress, latched: progress.latched + 1 };
    expect(lessonResult(step, next, compile)).toBe(result);
    expect(lessonResult(step, next, progress.latched)).toBeNull();
    expect(lessonResult(step, { ...progress, latched: compile }, compile)).toBeNull();
  });
});
