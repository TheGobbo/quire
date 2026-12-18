// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { createElement, Fragment } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import type {
  ImpositionFormat,
  ImpositionPreviewQuery,
  ImpositionPreviewResult,
  ImpositionSpec,
  SheetMarksGeometry,
} from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { normalizeLinkParts, walkSectionFields } from '@/ui';
import { initSync, WasmQuireSession } from '@/wasm-pkg/quire_wasm.js';
import { buildImposeOptionsSections, type ImposeOptionsField } from './imposeOptions.options';
import {
  buildDefaultSewing,
  faceForImposeLink,
  type ImposeOptionsFormValues,
  type ImposePreviewLink,
  type ImposeSheetFace,
  sheetFaceQuery,
} from './imposeOptionsModel';
import { renderImposeOptionsPreview } from './ImposePreview';
import styles from './ImposeOptions.module.css';

const WEB_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const bounds = TEST_CONTRACT_BOUNDS.imposition;
const FORMATS: ImpositionFormat[] = ['folio', 'quarto', 'octavo', 'sextodecimo'];
const FACES: ImposeSheetFace[] = [
  { inner: false, side: 'front' },
  { inner: false, side: 'back' },
  { inner: true, side: 'front' },
  { inner: true, side: 'back' },
];
const noopText = { draft: null, error: null, setDraft: () => {}, commit: async () => {}, cancel: () => {} };

const marksSection = buildImposeOptionsSections({
  bounds,
  summary: null,
  minimumSheets: 8,
  previewFresh: true,
  uprightSource: true,
  customSheetForced: false,
  stackSheets: 500,
  stackMm: 52.5,
  stackNote: null,
  customSigsField: noopText,
  pageRangeField: noopText,
  t: (key) => key,
  formatNumber: (n) => String(n),
  onSelectPreset: () => {},
  onSelectSheetPreset: () => {},
  onSelectOrientation: () => {},
  onEditStack: () => {},
  onCaliperChange: () => {},
  onCustomSigsDraftChange: () => {},
  onOpenSignaturesMap: () => {},
  outputHeld: false,
  onDownloadCalibrationSheet: () => {},
  onPrinterTrue: () => {},
}).filter((section) => section.id === 'marks');

let session: WasmQuireSession;

beforeAll(() => {
  initSync({ module: readFileSync(path.join(WEB_ROOT, 'src/wasm-pkg/quire_wasm_bg.wasm')) });
  session = new WasmQuireSession();
});

afterAll(() => {
  session.free();
});

function corePreview(spec: ImpositionSpec, query: ImpositionPreviewQuery): ImpositionPreviewResult {
  return JSON.parse(
    session.execute_command(
      JSON.stringify({
        preview_imposition: {
          spec,
          query: { logical_pages: 128, source_page_w_mm: 105, source_page_h_mm: 148, ...query },
        },
      }),
    ),
  ) as ImpositionPreviewResult;
}

/** The ink the core prints for one linked part of the Sheet layout figure. */
function inkOf(marks: SheetMarksGeometry, part: ImposePreviewLink): number {
  switch (part) {
    case 'foldMarks':
      return marks.fold.length;
    case 'trimMarks':
      return marks.trim.length;
    case 'spineTicks':
      return marks.spine_bounds.length;
    case 'collation':
      return marks.collation.length;
    case 'sewing':
      return marks.sewing_lines.length + marks.sewing_dots.length;
    default:
      return 0;
  }
}

/** A book with every printed mark off, so each setting is judged on its own ink. */
function bareSpec(format: ImpositionFormat, sheets: number): ImposeOptionsFormValues {
  return {
    ...makeTestVolumeSettings().imposition,
    format,
    sheets_per_signature: sheets,
    custom_signatures: null,
    fold_marks: false,
    trim_marks: false,
    collation_marks: false,
    spine_bounds_marks: false,
    sewing_marks: { ...buildDefaultSewing(bounds), mode: 'none' },
    paper_caliper_mm: bounds.paper_caliper_mm.default,
  };
}

/** Every value a Printed marks switch or list can be set to, as the patch the sheet sends. */
function settingsOf(field: ImposeOptionsField, values: ImposeOptionsFormValues) {
  const choices =
    field.control === 'switch'
      ? [true]
      : field.control === 'select' && Array.isArray(field.options)
        ? (field.options as readonly { value: string }[]).map((o) => o.value)
        : [];
  return choices.map((choice) => ({
    label: `${field.id}=${String(choice)}`,
    patch: field.set ? field.set(choice, values) : ({ [field.id]: choice } as Partial<ImposeOptionsFormValues>),
  }));
}

/** The Sheet layout for `shown`, with the user pointing at `part`. */
function renderSheet(
  spec: ImposeOptionsFormValues,
  shown: ImposeSheetFace,
  part: ImposePreviewLink | null,
  query: ImpositionPreviewQuery = {},
) {
  const preview = corePreview(spec, { ...sheetFaceQuery(shown), ...query });
  return renderImposeOptionsPreview({
    ctx: {
      view: 'sheet',
      sectionId: 'marks',
      values: spec,
      box: { w: 640, h: 440 },
      phone: false,
      activePart: part,
      isLinked: (p) => part !== null && normalizeLinkParts(p).includes(part),
      onPartClick: () => {},
      partClick: () => () => {},
      linkPartProps: (p) => ({ 'data-part': p, 'data-link': p, onClick: () => {} }),
    },
    imp: spec,
    bounds,
    preview,
    previewError: null,
    onRetry: () => {},
    summary: preview.summary,
    sheetsPerSig: preview.plan.sheets_per_sig,
    caliperMm: spec.paper_caliper_mm,
    trialCaliper: null,
    side: shown.side,
    onSideChange: () => {},
    innerSheet: shown.inner,
    onInnerSheetChange: () => {},
    rotated: false,
    onToggleRotated: () => {},
    showGuides: false,
    onToggleGuides: () => {},
    creepView: 'sheet',
    onCreepViewChange: () => {},
    t: (key) => key,
    formatNumber: (n) => String(n),
  });
}

/** The Sheet layout tools for `shown`, with the user pointing at `part`. */
function sheetTools(spec: ImposeOptionsFormValues, shown: ImposeSheetFace, part: ImposePreviewLink | null) {
  const rendered = renderSheet(spec, shown, part);
  const host = document.createElement('div');
  host.innerHTML = renderToStaticMarkup(createElement(Fragment, null, rendered.tools));
  const marked = (testId: string) =>
    host.querySelector(`[data-testid="${testId}"]`)?.classList.contains(styles.offFace) ?? false;
  const caption = document.createElement('div');
  caption.innerHTML = renderToStaticMarkup(createElement(Fragment, null, rendered.caption));
  return {
    caption: caption.textContent ?? '',
    sheetToggle: host.querySelector('[data-testid="impose-preview-inner-sheet"]'),
    sheetMarked: marked('impose-preview-inner-sheet'),
    sideMarked: marked('impose-preview-side'),
  };
}

describe('Sheet layout shows every face a printed mark is on', () => {
  it('offers, and while pointed at marks, the one face each single-face setting prints on', () => {
    const problems: string[] = [];
    let checked = 0;
    for (const format of FORMATS) {
      for (const sheets of [2, 4]) {
        const base = bareSpec(format, sheets);
        walkSectionFields(marksSection, ({ field }) => {
          for (const { label, patch } of settingsOf(field, base)) {
            const spec = { ...base, ...patch };
            for (const part of normalizeLinkParts(field.part)) {
              const carrying = FACES.filter((face) => inkOf(corePreview(spec, sheetFaceQuery(face)).sheet.marks, part) > 0);
              if (carrying.length !== 1) continue;
              const [face] = carrying;
              const where = `${format} x${sheets} ${label} (${part}) on ${face.inner ? 'inner' : 'outer'} ${face.side}`;
              checked += 1;

              const centerfoldIsBack = corePreview(spec, {}).summary.centerfold_is_back;
              const said = faceForImposeLink(part, spec, centerfoldIsBack);
              if (JSON.stringify(said) !== JSON.stringify(face)) {
                problems.push(`${where}: the dialog expects ${JSON.stringify(said)}`);
              }

              const otherSheet = sheetTools(spec, { ...face, inner: !face.inner }, part);
              if (!otherSheet.sheetToggle) problems.push(`${where}: no toggle offers the other sheet`);
              if (!otherSheet.sheetMarked) problems.push(`${where}: pointing at it on the other sheet leaves Inner unmarked`);

              const otherSide = sheetTools(spec, { ...face, side: face.side === 'back' ? 'front' : 'back' }, part);
              if (!otherSide.sideMarked) problems.push(`${where}: pointing at it on the other side leaves Back unmarked`);

              const onFace = sheetTools(spec, face, part);
              if (onFace.sheetMarked || onFace.sideMarked) {
                problems.push(`${where}: a face control is marked while the face shows`);
              }
            }
          }
        });
      }
    }
    expect(problems).toEqual([]);
    // Collation, spine ticks, and two sewing modes, in four formats at two sheet counts.
    expect(checked).toBe(FORMATS.length * 2 * 4);
  });

  it('offers no inner sheet toggle when a signature has one sheet', () => {
    for (const format of FORMATS) {
      const spec = { ...bareSpec(format, 1), collation_marks: true };
      const tools = sheetTools(spec, { inner: false, side: 'front' }, 'collation');
      expect(tools.sheetToggle, format).toBeNull();
      // One sheet: there is no other to tell it from.
      expect(tools.caption, format).not.toMatch(/impose\.preview\.(innerSheet|legendOuter)/);
    }
  });

  it('names the sheet it shows whenever the user can pick one', () => {
    for (const format of FORMATS) {
      for (const face of FACES) {
        const { caption } = sheetTools(bareSpec(format, 2), face, null);
        const name = face.inner ? 'impose.preview.legendInner' : 'impose.preview.legendOuter';
        expect(caption, `${format} ${face.inner ? 'inner' : 'outer'} ${face.side}`).toContain(name);
      }
    }
  });
});

/** A drawn box from its `--x-*` style variables, in drawing units. */
function boxOf(el: Element) {
  const style = (el as HTMLElement).style;
  const v = (name: string) => Number(style.getPropertyValue(`--x-${name}`));
  return { l: v('l'), t: v('t'), w: v('w'), h: v('h') };
}

describe('The page size part of Sheet layout', () => {
  it('lies on page 1, or on the lowest page a face prints when page 1 is elsewhere', () => {
    let onPageOne = 0;
    for (const format of FORMATS) {
      for (const face of FACES) {
        const where = `${format} ${face.inner ? 'inner' : 'outer'} ${face.side}`;
        const host = document.createElement('div');
        host.innerHTML = renderToStaticMarkup(
          createElement(Fragment, null, renderSheet(bareSpec(format, 2), face, 'cells').figure),
        );
        const blocks = Array.from(host.querySelectorAll('[data-testid="impose-preview-page-block"]'));
        const labelOf = (block: Element) =>
          Number(block.querySelector('[data-page-label]')?.getAttribute('data-page-label') ?? NaN);
        const labelled = blocks.filter((block) => !Number.isNaN(labelOf(block)));
        const lowest = Math.min(...labelled.map(labelOf));
        const lead = labelled.find((block) => labelOf(block) === lowest)!;
        if (lowest === 1) onPageOne += 1;

        const part = host.querySelector('[data-part="cells"]')!;
        expect(part.hasAttribute('data-linked'), where).toBe(true);
        const p = boxOf(part);
        const cx = p.l + p.w / 2;
        const cy = p.t + p.h / 2;
        const under = blocks.filter((block) => {
          const b = boxOf(block);
          return cx >= b.l && cx <= b.l + b.w && cy >= b.t && cy <= b.t + b.h;
        });
        expect(under.map(labelOf), where).toEqual([lowest]);
        expect(under[0], where).toBe(lead);
      }
    }
    // The outer sheet of the first signature prints page 1 on one of its two faces.
    expect(onPageOne).toBe(FORMATS.length);
  });
});

describe('Every page slot of Sheet layout', () => {
  it('draws a blank page as an outline with no text, and every printed page with its number', () => {
    for (const format of FORMATS) {
      for (const face of FACES) {
        // Three pages of text leave most slots blank; with no book every slot is.
        for (const logical_pages of [3, null]) {
          const where = `${format} ${face.inner ? 'inner' : 'outer'} ${face.side} ${logical_pages ?? 'no book'}`;
          const spec = bareSpec(format, 2);
          const host = document.createElement('div');
          host.innerHTML = renderToStaticMarkup(
            createElement(Fragment, null, renderSheet(spec, face, null, { logical_pages }).figure),
          );
          const blocks = Array.from(host.querySelectorAll('[data-testid="impose-preview-page-block"]'));
          const cells = corePreview(spec, { ...sheetFaceQuery(face), logical_pages }).sheet.cells;
          expect(blocks.length, where).toBe(cells.length);
          blocks.forEach((block, i) => {
            const blank = cells[i]!.source_page === null;
            expect(block.hasAttribute('data-blank'), `${where} slot ${i}`).toBe(blank);
            expect(block.querySelector('[data-page-label]') === null, `${where} slot ${i}`).toBe(blank);
            if (blank) expect(block.children.length, `${where} slot ${i}`).toBe(0);
          });
          if (logical_pages === null) expect(blocks.every((b) => b.hasAttribute('data-blank')), where).toBe(true);
        }
      }
    }
  });
});

/** The Light table for `spec`, with the user pointing at `part`. */
function lightTable(spec: ImposeOptionsFormValues, part: ImposePreviewLink | null) {
  const preview = corePreview(spec, { include_light_table: true });
  const rendered = renderImposeOptionsPreview({
    ctx: {
      view: 'duplex',
      sectionId: 'duplex',
      values: spec,
      box: { w: 640, h: 440 },
      phone: false,
      activePart: part,
      isLinked: (p) => part !== null && normalizeLinkParts(p).includes(part),
      onPartClick: () => {},
      partClick: () => () => {},
      linkPartProps: (p) => ({ 'data-part': p, 'data-link': p, onClick: () => {} }),
    },
    imp: spec,
    bounds,
    preview,
    previewError: null,
    onRetry: () => {},
    summary: preview.summary,
    sheetsPerSig: preview.plan.sheets_per_sig,
    caliperMm: spec.paper_caliper_mm,
    trialCaliper: null,
    side: 'front',
    onSideChange: () => {},
    innerSheet: false,
    onInnerSheetChange: () => {},
    rotated: false,
    onToggleRotated: () => {},
    showGuides: false,
    onToggleGuides: () => {},
    creepView: 'sheet',
    onCreepViewChange: () => {},
    t: (key) => key,
    formatNumber: (n) => String(n),
  });
  const host = document.createElement('div');
  host.innerHTML = renderToStaticMarkup(createElement(Fragment, null, rendered.figure));
  const blocks = (face: 'front' | 'back') => host.querySelector(`[data-testid="impose-preview-${face}-blocks"]`);
  return {
    notToScale: rendered.notToScale,
    shiftDrawn: host.querySelector('[data-shift-drawn]')?.getAttribute('data-shift-drawn'),
    moved: (face: 'front' | 'back') => (blocks(face) as HTMLElement | null)?.style.transform ?? null,
    linked: (face: 'front' | 'back') => blocks(face)?.hasAttribute('data-linked') ?? null,
    center: host.querySelector('[data-testid="impose-preview-center"]'),
    legendTurned: renderToStaticMarkup(createElement(Fragment, null, rendered.legend)).includes(
      'impose.preview.legendTurned',
    ),
    turnedNumbers: [...host.querySelectorAll<HTMLElement>('[data-page-label]')].filter(
      (n) => n.style.transform === 'rotate(180deg)',
    ).length,
  };
}

describe('The Light table draws only the faces that print', () => {
  it('scales and moves the pages by the offsets of the printed face alone', () => {
    // A sheet margin draws the figure not to scale on its own.
    const base = { ...bareSpec('quarto', 2), sheet_margin_mm: 0 };
    // A back offset only moves backs: printing fronts alone, nothing drawn moves.
    const fronts = lightTable({ ...base, duplex_mode: 'fronts_only', back_offset_x_mm: 25 }, null);
    expect(fronts.notToScale).toBe(false);
    expect(fronts.shiftDrawn).toBe('1.00');
    expect(fronts.moved('front')).toBe('translate(0.00px, 0.00px)');
    expect(fronts.moved('back')).toBeNull();

    // Printing fronts alone, the hidden back's large offset does not squash the drawn paper
    // middle shift.
    const center = { ...base, print_offset_x_mm: 2 };
    const alone = lightTable({ ...center, duplex_mode: 'fronts_only' }, null);
    const hidden = lightTable({ ...center, duplex_mode: 'fronts_only', back_offset_x_mm: 25 }, null);
    expect(hidden.moved('front')).toBe(alone.moved('front'));
    expect(hidden.shiftDrawn).toBe(alone.shiftDrawn);

    // Printing backs alone, the hidden fronts' move does not set the scale either. Both
    // jobs move the back 2 mm (Back ΔX less Paper middle ΔX); only the second moves the front.
    const backs = lightTable({ ...base, duplex_mode: 'backs_only', back_offset_x_mm: 2 }, null);
    const backsHiddenFront = lightTable(
      { ...base, duplex_mode: 'backs_only', back_offset_x_mm: 5, print_offset_x_mm: 3 }, null,
    );
    expect(backs.moved('front')).toBeNull();
    expect(backsHiddenFront.moved('back')).toBe(backs.moved('back'));
    expect(backsHiddenFront.shiftDrawn).toBe(backs.shiftDrawn);
  });

  it('lists Turned 180° only while it draws a page number turned 180°', () => {
    for (const format of FORMATS) {
      for (const flip_edge of ['short_edge', 'long_edge'] as const) {
        for (const [sheet_width_mm, sheet_height_mm] of [[297, 210], [210, 297]]) {
          const spec = { ...bareSpec(format, 1), flip_edge, sheet_width_mm, sheet_height_mm };
          const drawn = lightTable(spec, null);
          const where = `${format} ${flip_edge} ${sheet_width_mm}x${sheet_height_mm}`;
          expect(drawn.legendTurned, where).toBe(drawn.turnedNumbers > 0);
        }
      }
    }
  });

  it('links Paper middle to the pages that print, whichever faces they are', () => {
    const base = bareSpec('quarto', 2);
    const fronts = lightTable({ ...base, duplex_mode: 'fronts_only' }, 'center');
    expect(fronts.center?.hasAttribute('data-linked')).toBe(true);
    expect(fronts.linked('front')).toBe(true);

    const backs = lightTable({ ...base, duplex_mode: 'backs_only' }, 'center');
    expect(backs.linked('back')).toBe(true);

    const both = lightTable({ ...base, duplex_mode: 'duplex' }, 'center');
    expect(both.center?.hasAttribute('data-linked')).toBe(true);
    expect([both.linked('front'), both.linked('back')]).toEqual([true, false]);
  });
});
