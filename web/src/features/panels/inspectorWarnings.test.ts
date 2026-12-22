import { describe, expect, it } from 'vitest';
import { ADDED_KIND_LABEL_KEYS, toStructuredList } from '@/client/humanizeError';
import type {
  ImageDiagnostic,
  ImpositionShiftField,
  StructureDecision,
  WarningCode,
  WarningDetail,
} from '@/client/types';
import { createTranslator, defaultTranslator } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { testCatalogs } from '@/i18n/testCatalogs';
import { makeTestImageDiagnostic } from '@/state/store/testFixtures';
import { makeEpubReport } from '@/state/store/testHarness';
import {
  type GuidedWarningAction,
  activeImageWarnings,
  activeTypesetWarnings,
  isOversizedImage,
  buildImportReport,
  collectEngineWarnings,
  dpiSeverityLabel,
  exportPreflightEngineWarnings,
  groupInspectorWarnings,
  imageRoleLabel,
  imageWarningHint,
  overrideWarningNode,
  selectedExclusionWarning,
  structureDecisionRows,
  structureDecisionSummary,
  structurePolicyOptions,
  warningActionsFor,
} from './inspectorWarnings';

const enI18n = defaultTranslator;
const ptI18n = createTranslator('pt-BR', ptBrMessages);
const esI18n = createTranslator('es', esMessages);
const frI18n = createTranslator('fr', frMessages);
const deI18n = createTranslator('de', deMessages);
const t = enI18n.t;
const pt = ptI18n.t;
const es = esI18n.t;
const fr = frI18n.t;
const de = deI18n.t;

describe('inspectorWarnings', () => {
  it('groups text checks by structured detail without renumbering warning links', () => {
    const block = { node_id: 1, block_index: 2, sample: 'word' };
    expect(groupInspectorWarnings([
      { code: 'general', message: '', detail: { kind: 'long_word', ...block } },
      { code: 'general', message: 'Other warning' },
      { code: 'general', message: '', detail: { kind: 'missing_space', ...block } },
    ])).toEqual({ layout: [1], text: [0, 2] });
  });

  it('warns about a deliberate exclusion only while that chapter is open', () => {
    const structure = makeEpubReport();
    const [excluded, printed] = structure.tree;
    const divider = { ...printed, id: 3, title: 'Part', block_count: 0, children: [excluded, printed] };
    structure.tree = [divider];
    structure.volumes[0].node_ids = [printed.id];
    for (const kind of ['reading', 'imposed'] as const) {
      const warnings = (selectedNodeId: number | null) =>
        exportPreflightEngineWarnings(kind, { selection: { structure, selectedNodeId } }, enI18n);
      expect(warnings(excluded.id)).toMatchObject([{
        uiKind: 'excluded', message: expect.stringContaining(excluded.title),
      }]);
      for (const id of [null, printed.id, divider.id]) expect(warnings(id)).toEqual([]);
    }
  });

  it('shows a single actionable entry for each oversized image, with no block when hidden', () => {
    const image = makeTestImageDiagnostic({
      asset_id: 'plate.png',
      placement: 'inline',
      severity: 'critical',
      effective_dpi: null,
      raster_overflow: { width_px: 12000, height_px: 9000, max_pixels: 61_000_000 },
    });
    expect(isOversizedImage(image)).toBe(true);
    for (const tr of [t, pt, es, fr, de]) {
      expect(imageWarningHint(image, tr)).toBe(tr('images.pixelLimitHint', {
        width: 12000, height: 9000, max: 61,
      }));
      const hidden = { ...image, placement: 'hidden' as const };
      expect(isOversizedImage(hidden)).toBe(false);
      expect(imageWarningHint(hidden, tr)).toBeNull();
    }
    const warnings = ['plate.png', 'other.png'].map((asset_id) => ({
      code: 'general' as const,
      detail: { kind: 'unreadable_image' as const, asset_id, chapter_title: 'Opening' },
      informational: false,
      message: asset_id,
    }));
    const diagnostics = { warnings: [], structured_warnings: warnings, image_warnings: [image] };
    expect(activeTypesetWarnings({ diagnostics })).toEqual([warnings[1]]);
    expect(collectEngineWarnings({ diagnostics, imposedOutput: diagnostics }, enI18n)).toEqual([warnings[1]]);
  });

  it('routes every actionable WarningCode to its target tab, selector, and dialog', () => {
    const cases: Array<{
      code: WarningCode;
      expectedTabs: string[];
      dialog?: GuidedWarningAction['dialog'];
    }> = [
      { code: 'trim_marks_suppressed', expectedTabs: ['print', 'print'], dialog: 'imposeOptions' },
      { code: 'mixed_size_marks_suppressed', expectedTabs: ['print', 'print'], dialog: 'imposeOptions' },
      { code: 'sewing_tape_ignored', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'page_sides_swapped', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'creep_limited', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'creep_clips_page', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'back_page_clipped', expectedTabs: ['print', 'print'], dialog: 'imposeOptions' },
      { code: 'back_marks_clipped', expectedTabs: ['print', 'print'], dialog: 'imposeOptions' },
      { code: 'spine_bounds_suppressed', expectedTabs: ['print'], dialog: 'pagePaper' },
      { code: 'collation_marks_dense', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'collation_marks_obscured', expectedTabs: ['print', 'print'], dialog: 'imposeOptions' },
      { code: 'sewing_marks_suppressed', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'pages_scaled_down', expectedTabs: ['design', 'print', 'print'], dialog: 'pagePaper' },
      { code: 'inner_gutter_narrow', expectedTabs: ['design'], dialog: 'pagePaper' },
      { code: 'outer_margins_narrow', expectedTabs: ['design', 'design', 'design'], dialog: 'pagePaper' },
      { code: 'mixed_page_sizes', expectedTabs: ['print'], dialog: 'pagePaper' },
      { code: 'vertical_writing_fallback', expectedTabs: ['design'], dialog: 'pagePaper' },
      { code: 'chapter_folio_overlap', expectedTabs: ['design', 'design'], dialog: 'bookOptions' },
      { code: 'missing_glyphs', expectedTabs: ['file'], dialog: 'assets' },
      { code: 'creep_excessive', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'page_range_applied', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'page_range_invalid', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'custom_signatures_mismatch', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'uniform_signature_padding', expectedTabs: ['print'], dialog: 'signatures' },
      { code: 'empty_signature_pass', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'sheet_orientation_mismatch', expectedTabs: ['print'] },
      { code: 'printer_not_checked', expectedTabs: ['print'], dialog: 'imposeOptions' },
      { code: 'general', expectedTabs: [] },
    ];

    for (const c of cases) {
      const parsed = warningActionsFor({ code: c.code, message: `msg for ${c.code}` }, enI18n);
      expect(parsed.actions.map((a) => a.tab)).toEqual(c.expectedTabs);
      if (c.dialog) expect(parsed.actions.map((a) => a.dialog)).toContain(c.dialog);
      else expect(parsed.actions.every((a) => !a.dialog)).toBe(true);
    }
  });

  it('links every affected edge using the threshold reported by the engine', () => {
    const edges = ['outer', 'top', 'bottom'];
    for (let mask = 1; mask < 8; mask++) {
      const [outer_mm, top_mm, bottom_mm] = edges.map((_, index) => mask & (1 << index) ? 6 : 7);
      const result = warningActionsFor({
        code: 'outer_margins_narrow', message: '',
        detail: { kind: 'outer_margins_narrow', outer_mm, top_mm, bottom_mm, min_mm: 7 },
      }, enI18n);
      expect(result.actions.map((action) => action.selector)).toEqual(
        edges.filter((_, index) => mask & (1 << index)).map((edge) => `[data-testid="input-margin-${edge}-dialog"]`),
      );
    }
  });

  it('links the shift fields the core names for a clip, in its order', () => {
    const [centerY, backX, backY] = ['print-offset-y', 'offset-x', 'offset-y']
      .map((id) => `[data-testid="input-${id}"]`);
    const marks = (fields?: ImpositionShiftField[]) =>
      warningActionsFor({
        code: 'back_marks_clipped',
        message: '',
        detail: fields && { kind: 'back_marks_clipped', side: 'both', fold: true, trim: false, sewing: false, spine_bounds: false, collation: false, fields },
      }, enI18n).actions.map((action) => action.selector);
    const page = (horizontal: boolean, vertical: boolean, fields: ImpositionShiftField[]) =>
      warningActionsFor({
        code: 'back_page_clipped',
        message: '',
        detail: { kind: 'back_page_clipped', side: 'back', horizontal, vertical, hidden_signatures: [], fields, ink_unknown: false },
      }, enI18n).actions.map((action) => action.label);
    // Image shift ΔX 3 with Back ΔX 2 moves the back by -1 mm: the core names Image shift ΔX alone.
    expect(page(true, false, ['print_offset_x_mm'])).toEqual(['Image shift ΔX']);
    expect(page(true, true, ['print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm']))
      .toEqual(['Image shift ΔX', 'Image shift ΔY', 'Back ΔX', 'Back ΔY']);
    expect(marks(['print_offset_y_mm', 'back_offset_x_mm'])).toEqual([centerY, backX]);
    // A report from before the core named fields described a back moved by its own offset.
    expect(page(false, true, [])).toEqual(['Back ΔY']);
    expect(marks()).toEqual([backX, backY]);
    expect(marks([])).toEqual([backX, backY]);
  });

  it('links every shift field to the duplex section', () => {
    // Every action names a field the duplex section shows.
    const duplexTestIds = ['input-print-offset-x', 'input-print-offset-y', 'input-offset-x', 'input-offset-y'];
    for (const side of ['front', 'back', 'both'] as const) {
      for (const action of warningActionsFor({
        code: 'back_page_clipped', message: '',
        detail: {
          kind: 'back_page_clipped', side, horizontal: true, vertical: true, hidden_signatures: [1],
          fields: ['print_offset_x_mm', 'print_offset_y_mm', 'back_offset_x_mm', 'back_offset_y_mm'], ink_unknown: false,
        },
      }, enI18n).actions) {
        expect(action.dialog).toBe('imposeOptions');
        expect(duplexTestIds.map((id) => `[data-testid="${id}"]`)).toContain(action.selector);
      }
    }
  });

  it('keeps text flow and binding separate and never points to another book’s controls', () => {
    const text = '[data-testid="select-text-direction"]';
    const binding = '[data-testid="select-page-direction"]';
    const target = (detail: WarningDetail) =>
      warningActionsFor({ code: 'general', message: '', detail }, enI18n, { activeVolumeId: 2 });
    const selectors = (detail: WarningDetail) => target(detail).actions.map((action) => action.selector);
    expect(selectors({ kind: 'body_script_direction_mismatch', rtl_text: false, rtl_letters: 200, ltr_letters: 0 }))
      .toEqual([text]);
    expect(selectors({ kind: 'text_page_direction_mismatch', rtl_text: true })).toEqual([text, binding]);
    expect(selectors({ kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 2 })).toEqual([text, binding]);
    expect(selectors({ kind: 'book_rtl_text_direction_mismatch', lang: 'ar' })).toEqual([text]);
    const language = ['[data-testid="select-book-language"]'];
    expect(selectors({ kind: 'epub_language_mismatch', opf_lang: 'en', xhtml_lang: 'pt' })).toEqual(language);
    expect(selectors({ kind: 'combine_language_mismatch', primary_lang: 'en', other_lang: 'pt' })).toEqual(language);
    for (const [text_rtl, page_rtl] of [[false, true], [true, false], [false, false]]) {
      const detail = { kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 2, text_rtl, page_rtl } as const;
      const expected = [text_rtl ? null : text, page_rtl ? null : binding].filter(Boolean);
      expect(selectors(detail)).toEqual(expected);
      const structured_warnings = [{ detail, message: '', code: 'general' as const, informational: false }];
      expect(collectEngineWarnings({
        structure: { import_warnings: [], warnings: [], structured_warnings },
        diagnostics: { warnings: [], structured_warnings },
      }, enI18n)).toHaveLength(1);
    }
    expect(target({ kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 1 }))
      .toMatchObject({ switchToVolume: 1, actions: [] });
  });

  it('sends a missing heading level to the heading policy of a new reading of the file', () => {
    for (const format of ['markdown', 'epub'] as const) {
      for (const policy of ['h1_parts_h2_chapters', 'h1_chapters', 'h2_chapters'] as const) {
        const detail: WarningDetail = { kind: 'import_policy_levels_missing', format, policy, present_levels: [3] };
        const parsed = warningActionsFor({ code: 'general', message: '', detail }, enI18n);
        expect(parsed.actions).toEqual([{
          label: t('import.structurePolicyLabel'),
          tab: 'file',
          selector: '[data-testid="replace-opt-structure-policy"]',
          beaconLabel: t('import.structurePolicyLabel'),
          dialog: 'replaceSource',
        }]);
        for (const i18n of [enI18n, ptI18n, esI18n, frI18n, deI18n]) {
          const text = warningActionsFor({ code: 'general', message: '', detail }, i18n).text;
          expect(text).toContain(i18n.t(`import.structurePolicy.${policy}`));
          expect(text).toContain('3');
        }
      }
    }
  });

  it('opens the settings of an added page whose text runs into the margin', () => {
    for (const kind of ['half_title', 'dedication', 'epigraph', 'credits'] as const) {
      const detail: WarningDetail = {
        kind: 'added_page_text_overflow', added_page_id: `id-${kind}`, page_kind: kind, sample: 'Line', signatures: [],
      };
      const label = t(ADDED_KIND_LABEL_KEYS[kind]);
      expect(warningActionsFor({ code: 'line_overflow', message: '', detail }, enI18n).actions).toEqual([{
        label, tab: 'design', selector: '[data-testid="page-design-added-text"]', beaconLabel: label,
        dialog: 'bookPages', bookPage: { kind: 'added_page', id: `id-${kind}` },
      }]);
      for (const i18n of [enI18n, ptI18n, esI18n, frI18n, deI18n]) {
        const text = warningActionsFor({ code: 'line_overflow', message: '', detail }, i18n).text;
        expect(text).toContain(i18n.t(ADDED_KIND_LABEL_KEYS[kind]));
      }
    }
  });

  it('names unavailable families and offers font upload for the affected role or style', () => {
    const family = 'Folio Serif';
    for (const detail of [
      { kind: 'font_fallback', requested_font: family, loaded_fonts: 'Other Serif' },
      { kind: 'chapter_heading_font_fallback', requested_font: family },
      { kind: 'drop_cap_font_fallback', requested_font: family },
      { kind: 'monospace_font_fallback', requested_font: family },
      { kind: 'font_missing_style_face', font_family: family, italic: true },
    ] as const) {
      const parsed = warningActionsFor({ code: 'general', message: '', detail }, enI18n);
      expect(parsed.text).toContain(family);
      expect(parsed.actions).toMatchObject([{ dialog: 'assets', selector: '[data-testid="assets-upload-font"]' }]);
    }
  });

  it('prefers structured warnings over raw string fallbacks', () => {
    expect(
      toStructuredList(
        [{ code: 'creep_excessive', message: 'Creep high', informational: false }],
        ['fallback'],
      ),
    ).toEqual([{ code: 'creep_excessive', message: 'Creep high', informational: false }]);

    expect(toStructuredList([], ['plain notice'])).toEqual([
      { code: 'general', message: 'plain notice', informational: false },
    ]);
  });

  it('ties binding advice to the requested file, signature and source page', () => {
    const gutter = { code: 'inner_gutter_narrow', message: '', informational: false } as const;
    const reading = {
      ...gutter,
      detail: { kind: 'inner_gutter_narrow', inner_mm: 7, spine_mm: 4, recommended_mm: 8 },
    } as const;
    const folded = {
      ...gutter,
      page: 7,
      detail: {
        kind: 'printed_gutter_narrow' as const, inner_mm: 1, spine_mm: 46, recommended_mm: 20.1,
        signature_margins: [
          { signature: 1, page: 7, inner_mm: 1, uses_outer: false },
          { signature: 3, page: 2, inner_mm: 12, uses_outer: true },
        ],
      },
    };
    const spine = { code: 'spine_thick', message: '', informational: false } as const;
    const printedSpine = {
      ...spine,
      detail: { kind: 'printed_spine_thick', spine_mm: 46, limit_mm: 40, is_pdf: false },
    } as const;
    const readingSpine = {
      ...spine,
      detail: { kind: 'spine_thick', spine_mm: 70, limit_mm: 40, is_pdf: false },
    } as const;
    const sources = {
      diagnostics: { warnings: [], structured_warnings: [reading, readingSpine, folded, printedSpine] },
      imposedOutput: { warnings: [], structured_warnings: [folded, printedSpine] },
    };
    expect(exportPreflightEngineWarnings('reading', sources, enI18n)).toEqual([reading, readingSpine]);
    expect(exportPreflightEngineWarnings('imposed', sources, enI18n)).toEqual([folded, printedSpine]);
    const reprint = (signatureIndex: number) => exportPreflightEngineWarnings(
      'imposed', sources, enI18n, { type: 'signature', signatureIndex },
    );
    expect(reprint(1)[0]).toMatchObject({ page: 7, detail: { inner_mm: 1 } });
    expect(reprint(2)).toEqual([printedSpine]);
    expect(reprint(3)[0]).toMatchObject({ page: 2, detail: { inner_mm: 12 } });
    for (const i18n of [enI18n, ptI18n, esI18n, frI18n, deI18n]) {
      expect(warningActionsFor(reprint(1)[0], i18n).actions[0].selector).toContain('input-margin-inner-dialog');
      expect(warningActionsFor(reprint(3)[0], i18n).actions[0].selector).toContain('input-margin-outer-dialog');
    }
    expect(collectEngineWarnings(sources, enI18n)).toHaveLength(4);
    const same = { ...reading, detail: { ...reading.detail, inner_mm: 1, spine_mm: 46, recommended_mm: 20.1 } };
    expect(collectEngineWarnings({
      diagnostics: { warnings: [], structured_warnings: [same, folded] },
    }, enI18n)).toEqual([folded]);
  });

  it('keeps skipped artwork actionable for each affected chapter, even on the same page', () => {
    const repeated = [4, 7, 4].map((node_id) => ({
      code: 'general' as const,
      message: '',
      page: 2,
      informational: false,
      detail: { kind: 'drop_cap_skipped' as const, asset_id: 'init-a', node_id },
    }));
    const warnings = collectEngineWarnings({ diagnostics: {
      structured_warnings: repeated,
      warnings: [],
    } }, enI18n);
    expect(warnings.map(overrideWarningNode)).toEqual([4, 7]);
    expect(warnings.map((w) => w.page)).toEqual([2, 2]);
  });

  it('activeImageWarnings uses compiled warnings, else illustrations plus layout artwork', () => {
    const lowFigure = makeTestImageDiagnostic({ severity: 'low', effective_dpi: 180, used_in_node_ids: [1] });
    const unused = makeTestImageDiagnostic({ asset_id: 'unused.png', severity: 'critical' });
    const hiddenFigure = makeTestImageDiagnostic({
      asset_id: 'hidden.png',
      placement: 'hidden',
      severity: 'critical',
    });
    const okFigure = makeTestImageDiagnostic({ asset_id: 'ok.png' });
    const titleArt = makeTestImageDiagnostic({
      role: 'title_page',
      asset_id: 'page-lowres',
      placement: 'full_page_plate',
      severity: 'critical',
      effective_dpi: 16.5,
    });
    const vectorCap = makeTestImageDiagnostic({
      role: 'drop_cap',
      asset_id: 'cap.svg',
      effective_dpi: null,
    });
    const images = [lowFigure, hiddenFigure, okFigure, unused, { ...unused, used_in_node_ids: [] }];
    const artwork = [titleArt, vectorCap];

    expect(activeImageWarnings(null, images, artwork, false)).toEqual([lowFigure, titleArt]);
    expect(activeImageWarnings(undefined, images, undefined, false)).toEqual([lowFigure]);

    const compiled = { image_warnings: [titleArt] };
    expect(activeImageWarnings(compiled, images, artwork, false)).toEqual([titleArt]);
    expect(activeImageWarnings({ image_warnings: [] }, images, artwork, false)).toEqual([]);

    expect(activeImageWarnings(compiled, images, artwork, true)).toEqual([]);
    expect(activeImageWarnings(null, images, artwork, true)).toEqual([]);

    // Pre-compile multi-book scoping excludes illustrations that live only in other books.
    const vol1Fig = makeTestImageDiagnostic({
      asset_id: 'vol1.png',
      severity: 'low',
      effective_dpi: 170,
      used_in_node_ids: [1, 2],
    });
    const vol2Fig = makeTestImageDiagnostic({
      asset_id: 'vol2.png',
      severity: 'critical',
      effective_dpi: 110,
      used_in_node_ids: [3],
    });
    expect(activeImageWarnings(null, [vol1Fig, vol2Fig], [], false, new Set([3]))).toEqual([
      vol2Fig,
    ]);
    expect(activeImageWarnings(null, [vol1Fig, vol2Fig], [], false, new Set([4]))).toEqual([]);
  });

  it('imageRoleLabel names layout artwork and leaves illustrations unlabeled', () => {
    expect(imageRoleLabel('illustration', t)).toBeNull();
    expect(imageRoleLabel(undefined, t)).toBeNull();
    for (const role of [
      'title_page',
      'divider_page',
      'end_page',
      'chapter_heading_ornament',
      'title_page_ornament',
      'divider_ornament',
      'end_page_ornament',
      'scene_break',
      'drop_cap',
    ] as const) {
      const label = imageRoleLabel(role, t);
      expect(label).toBeTruthy();
      expect(label).not.toMatch(/^images\./);
    }
  });

  it('tells the ornament of each page from its artwork and from the other ornaments, in every language', () => {
    for (const { locale, i18n } of testCatalogs) {
      const labels = ([
        'title_page_ornament', 'title_page', 'divider_ornament', 'divider_page', 'end_page_ornament',
        'end_page', 'chapter_heading_ornament', 'scene_break',
      ] as const).map((role) => imageRoleLabel(role, i18n.t));
      expect(new Set(labels).size, `${locale}: ${labels.join(', ')}`).toBe(labels.length);
    }
  });

  it('collectEngineWarnings deduplicates humanized text and suppresses duplicate compile scale warnings', () => {
    const scaleDiag = {
      code: 'pages_scaled_down' as const,
      message: 'Pages (148.0 x 210.0 mm) are larger than the sheet cell; scaled down to 70%.',
      informational: false,
    };
    const scaleImposed = {
      code: 'pages_scaled_down' as const,
      message: 'Pages scaled to 70% to fit A4 Quarto.',
      informational: false,
    };
    const gutter = {
      code: 'inner_gutter_narrow' as const,
      message: 'Inner gutter is narrow.',
      informational: false,
    };
    const result = collectEngineWarnings(
      {
        structure: {
          import_warnings: ['Skipped broken TOC anchor'],
          warnings: ['Skipped broken TOC anchor'],
        },
        volumeSettings: {
          warnings: [gutter.message],
          structured_warnings: [gutter],
        },
        diagnostics: {
          warnings: [scaleDiag.message, gutter.message],
          structured_warnings: [scaleDiag, gutter],
        },
        imposedOutput: {
          warnings: [scaleImposed.message],
          structured_warnings: [scaleImposed],
        },
        extra: [{ code: 'general', uiKind: 'excluded', message: 'Excluded chapter notice' }],
      },
      enI18n,
    );

    expect(result.map((w) => w.message)).toEqual([
      'Excluded chapter notice',
      'Skipped broken TOC anchor',
      gutter.message,
      scaleImposed.message,
    ]);

    // Without an imposed scale warning, the compile scale warning stays visible.
    const withoutImposed = collectEngineWarnings(
      {
        diagnostics: {
          warnings: [scaleDiag.message],
          structured_warnings: [scaleDiag],
        },
      },
      enI18n,
    );
    expect(withoutImposed).toEqual([scaleDiag]);

    // Structured structure/import warnings localize via their detail payload in non-English locales.
    const structuredImport = {
      code: 'general' as const,
      message: 'EPUB declares DRM / encryption',
      informational: false,
      detail: { kind: 'epub_drm_detected' as const },
    };
    const localized = collectEngineWarnings(
      {
        structure: {
          import_warnings: [structuredImport.message],
          structured_import_warnings: [structuredImport],
          warnings: [],
          structured_warnings: [
            {
              code: 'general',
              message: '2 chapters unassigned',
              informational: false,
              detail: { kind: 'unassigned_chapters', count: 2 },
            },
          ],
        },
      },
      deI18n,
    );
    expect(localized).toHaveLength(2);
    expect(warningActionsFor(localized[0], deI18n).text).toBe(de('warn.epubDrmDetected'));
    expect(warningActionsFor(localized[1], deI18n).text).toBe(
      deI18n.tp('warn.unassignedChapters', 2, { count: '2' }),
    );

    // Distinct static_index_pages nodes sharing the same title are not collapsed by dedupe.
    const distinctIndexes = collectEngineWarnings(
      {
        diagnostics: {
          warnings: [],
          structured_warnings: [
            {
              code: 'static_index_pages',
              message: 'Index 1',
              informational: false,
              detail: { kind: 'static_index_pages', node_id: 11, title: 'Index' },
            },
            {
              code: 'static_index_pages',
              message: 'Index 2',
              informational: false,
              detail: { kind: 'static_index_pages', node_id: 22, title: 'Index' },
            },
          ],
        },
      },
      enI18n,
    );
    expect(distinctIndexes).toHaveLength(2);
  });

  it('keeps one warning for each title whose ornament could not be faded, when all use the same picture', () => {
    const unfaded = ([
      'chapter_heading_ornament', 'title_page_ornament', 'divider_ornament', 'end_page_ornament',
    ] as const).map((role) => ({
      code: 'general' as const,
      message: 'Behind-title ornament could not be faded',
      informational: false,
      detail: { kind: 'heading_ornament_not_faded' as const, role, asset_id: 'vine.svg' },
    }));
    // The settings and the typeset book both report them.
    const reported = { warnings: [], structured_warnings: unfaded };
    for (const { locale, i18n } of testCatalogs) {
      const kept = collectEngineWarnings({ volumeSettings: reported, diagnostics: reported }, i18n);
      expect(kept, locale).toEqual(unfaded);
    }
  });

  const translators = [
    { locale: 'en', tr: t },
    { locale: 'pt-BR', tr: pt },
    { locale: 'es', tr: es },
    { locale: 'fr', tr: fr },
    { locale: 'de', tr: de },
  ] as const;
  it('offers feasible resolution advice when the paper holds a strip below the width slider minimum', () => {
    for (const { tr } of translators) {
      for (const severity of ['low', 'critical'] as const) {
        for (const effective_width_percent of [2.9, 5]) {
          const img = makeTestImageDiagnostic({
            role: 'illustration', placement: 'inline', severity, effective_width_percent,
            width_percent: 70, effective_dpi: severity === 'low' ? 155 : 139,
          });
          expect(imageWarningHint(img, tr, { widthMin: 5 }))
            .toBe(tr(severity === 'low' ? 'images.dpiHintLowFixed' : 'images.dpiHintCriticalFixed'));
          expect(imageWarningHint({ ...img, zoom: 1.2 }, tr, { widthMin: 5 }))
            .toBe(tr(severity === 'low' ? 'images.dpiHintLowZoom' : 'images.dpiHintCriticalZoom'));
        }
      }
    }
  });

  it('imageWarningHint and dpiSeverityLabel use consistent 200+ DPI thresholds across all locales', () => {
    const cases: Array<{
      name: string;
      diag: ImageDiagnostic;
      expect200: boolean;
      expectKey: (tr: typeof t) => string | null;
    }> = [
      {
        name: 'ok inline returns null',
        diag: makeTestImageDiagnostic({ severity: 'ok', effective_dpi: 240 }),
        expect200: false,
        expectKey: () => null,
      },
      {
        name: 'hidden returns null',
        diag: makeTestImageDiagnostic({
          placement: 'hidden',
          severity: 'critical',
          effective_dpi: null,
        }),
        expect200: false,
        expectKey: () => null,
      },
      {
        name: '150 DPI inline capped',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'low',
          effective_dpi: 150,
          width_percent: 85,
          effective_width_percent: 58.2,
          cap_to_natural_size: true,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintBorderlineCapped', { pct: 58.2, dpi: 150 }),
      },
      {
        name: '150 DPI inline borderline with cap on (not binding)',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'low',
          effective_dpi: 165,
          width_percent: 50,
          effective_width_percent: 50,
          cap_to_natural_size: true,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintBorderline'),
      },
      {
        name: '150 DPI inline borderline with cap off',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'low',
          effective_dpi: 170,
          width_percent: 85,
          effective_width_percent: 85,
          cap_to_natural_size: false,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintLow'),
      },
      {
        name: '< 150 DPI critical inline',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'critical',
          effective_dpi: 96,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCritical'),
      },
      {
        name: '< 150 DPI critical tiny inline image (< 60 px hitting 10 mm floor)',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'critical',
          effective_dpi: 48,
          width_px: 95,
          height_px: 24,
          rotation: 'deg90',
          cap_to_natural_size: true,
          limits: { column_width_mm: 116, held_by: 'minimum_size', min_width_mm: 10, dpi_marks: [] },
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalTiny', { min: 10 }),
      },
      {
        name: 'small inline image requested below the cap is not held by a minimum',
        diag: makeTestImageDiagnostic({
          severity: 'critical', width_px: 26, height_px: 44, effective_dpi: 113, width_percent: 5,
          limits: { column_width_mm: 116, held_by: 'none', min_width_mm: 10, dpi_marks: [] },
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCritical'),
      },
      {
        name: '< 150 DPI critical full-page plate',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'full_page_plate',
          severity: 'critical',
          effective_dpi: 80,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalFixed'),
      },
      {
        name: '150-199 DPI borderline full-page plate',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'full_page_plate',
          severity: 'low',
          effective_dpi: 175,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintLowFixed'),
      },
      {
        name: '< 150 DPI critical plate in cover fit',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'full_page_plate',
          plate_fit: 'cover',
          severity: 'critical',
          effective_dpi: 80,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalFramed'),
      },
      {
        name: '< 150 DPI critical plate zoomed in margins fit',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'full_page_plate',
          plate_fit: 'margins',
          zoom: 1.8,
          severity: 'critical',
          effective_dpi: 90,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalZoom'),
      },
      {
        name: '150-199 DPI borderline title page zoomed in contain fit',
        diag: makeTestImageDiagnostic({
          role: 'title_page',
          placement: 'full_page_plate',
          plate_fit: 'contain',
          zoom: 1.5,
          severity: 'low',
          effective_dpi: 170,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintLowZoom'),
      },
      {
        name: '< 150 DPI critical inline zoomed',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          zoom: 1.6,
          severity: 'critical',
          effective_dpi: 100,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalInlineZoom'),
      },
      {
        name: '150-199 DPI borderline inline zoomed',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          zoom: 1.4,
          severity: 'low',
          effective_dpi: 175,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintLowInlineZoom'),
      },
      {
        name: 'title page critical',
        diag: makeTestImageDiagnostic({
          role: 'title_page',
          placement: 'full_page_plate',
          severity: 'critical',
          effective_dpi: 16.5,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintCriticalFixed'),
      },
      {
        name: 'end page borderline',
        diag: makeTestImageDiagnostic({
          role: 'end_page',
          placement: 'full_page_plate',
          severity: 'low',
          effective_dpi: 160,
        }),
        expect200: true,
        expectKey: (tr) => tr('images.dpiHintLowFixed'),
      },
      {
        name: 'chapter-heading ornament',
        diag: makeTestImageDiagnostic({
          role: 'chapter_heading_ornament',
          placement: 'inline',
          severity: 'critical',
          effective_dpi: 84.2,
        }),
        expect200: true,
        expectKey: (tr) => tr('assets.ornamentDpiTip', { dpi: 84 }),
      },
      ...(['title_page_ornament', 'divider_ornament', 'end_page_ornament'] as const).map((role) => ({
        name: role,
        diag: makeTestImageDiagnostic({
          role,
          placement: 'inline',
          severity: 'low',
          effective_dpi: 171.8,
        }),
        expect200: true,
        expectKey: (tr: typeof t) => tr('assets.ornamentDpiTip', { dpi: 171 }),
      })),
      {
        name: 'scene-break ornament',
        diag: makeTestImageDiagnostic({
          role: 'scene_break',
          placement: 'inline',
          severity: 'critical',
          effective_dpi: 96.4,
        }),
        expect200: true,
        expectKey: (tr) => tr('assets.ornamentDpiTip', { dpi: 96 }),
      },
      {
        name: 'drop-cap initial',
        diag: makeTestImageDiagnostic({
          role: 'drop_cap',
          placement: 'inline',
          severity: 'low',
          effective_dpi: 152.9,
        }),
        expect200: true,
        expectKey: (tr) => tr('assets.initialDpiTip', { dpi: 152 }),
      },
      {
        name: 'unreadable critical image with null DPI',
        diag: makeTestImageDiagnostic({
          role: 'illustration',
          placement: 'inline',
          severity: 'critical',
          effective_dpi: null,
        }),
        expect200: false,
        expectKey: (tr) => tr('images.dpiHintUnreadable'),
      },
    ];

    for (const { locale, tr } of translators) {
      expect(dpiSeverityLabel('ok', tr), locale).toBe(tr('images.dpiOk'));
      expect(dpiSeverityLabel('low', tr), locale).toBe(tr('images.dpiLow'));
      expect(dpiSeverityLabel('critical', tr), locale).toBe(tr('images.dpiCritical'));

      for (const c of cases) {
        const hint = imageWarningHint(c.diag, tr);
        expect(hint, `${locale}: ${c.name}`).toBe(c.expectKey(tr));
        if (hint) {
          expect(hint, `${locale}: ${c.name} must never cite 300 DPI`).not.toContain('300 DPI');
          if (c.expect200) {
            expect(hint, `${locale}: ${c.name} must cite 200+ DPI`).toContain('200+ DPI');
          }
        }
      }
    }
  });

  it('buildImportReport formats detected format, stats, and localized import warnings across locales', () => {
    const mockStructure = {
      title: 'Field Notes',
      source_format: 'plain_text' as const,
      chapter_count: 1,
      total_words: 420,
      asset_count: 0,
      import_warnings: ['fallback raw text'],
      structured_import_warnings: [
        {
          code: 'general' as const,
          message: 'raw',
          informational: false,
          detail: {
            kind: 'import_no_headings_single_chapter' as const,
            format: 'plain_text' as const,
          },
        },
        {
          code: 'general' as const,
          message: 'raw summary',
          informational: true,
          detail: {
            kind: 'import_structure_summary' as const,
            format: 'plain_text' as const,
            split_rule: 'single_chapter' as const,
            part_count: 0,
            chapter_count: 1,
          },
        },
      ],
    };

    const enReport = buildImportReport(mockStructure, enI18n);
    expect(enReport).toContain('Field Notes');
    expect(enReport).toContain(enI18n.t('import.format.plain_text'));
    expect(enReport).toContain(enI18n.t('chapterSplit.title'));
    expect(enReport).not.toContain('—');

    for (const loc of [ptI18n, esI18n, frI18n, deI18n]) {
      const report = buildImportReport(mockStructure, loc);
      expect(report).toContain('Field Notes');
      expect(report).not.toBe(enReport);
      expect(report).not.toContain('—');
    }
  });

  it('reads out a structure decision, showing only the rows that carry information', () => {
    const decision: StructureDecision = {
      policy: 'auto',
      split_rule: 'markdown_h1_chapters',
      part_level: null,
      chapter_level: 1,
      heading_counts: [3, 0, 0, 0, 0, 0],
      part_count: 0,
      chapter_count: 3,
      untitled_chapters: 0,
      untitled_parts: 0,
      dropped_empty_subheadings: 0,
      dropped_empty_sections: 0,
      preamble: 'none',
    };
    const labels = (d: StructureDecision) => structureDecisionRows(d, enI18n).map((r) => r.label);
    expect(structureDecisionRows(decision, enI18n)).toEqual([
      { label: t('inspector.structureRule'), value: t('import.splitRule.markdown_h1_chapters') },
      { label: t('inspector.structureChapters'), value: '3' },
    ]);

    const full: StructureDecision = {
      ...decision,
      policy: 'h1_parts_h2_chapters',
      split_rule: 'markdown_parts_and_chapters',
      part_count: 2,
      chapter_count: 1200,
      untitled_chapters: 4,
      untitled_parts: 1,
      dropped_empty_subheadings: 2,
      dropped_empty_sections: 1,
      preamble: 'front_matter',
    };
    expect(labels(full)).toEqual([
      t('inspector.structureRule'),
      t('inspector.structurePolicy'),
      t('inspector.structureParts'),
      t('inspector.structureChapters'),
      t('inspector.structureUntitledParts'),
      t('inspector.structureUntitledChapters'),
      t('inspector.structureDroppedSubheadings'),
      t('inspector.structureDroppedSections'),
      t('inspector.structurePreamble'),
    ]);
    const fullRows = structureDecisionRows(full, enI18n);
    expect(fullRows[1].value).toBe(t('import.structurePolicy.h1_parts_h2_chapters'));
    expect(fullRows[7].value).toBe('1');
    expect(fullRows[8].value).toBe(t('structure.kind.front_matter'));
    expect(structureDecisionRows({ ...full, preamble: 'chapter' }, enI18n)[8].value).toBe(
      t('structure.kind.chapter'),
    );

    const epub: StructureDecision = {
      ...decision,
      split_rule: 'epub_toc_chapters',
      toc: {
        in_text_entries: 617,
        alias_entries: 0,
        dangling_entries: 2,
        nav_lists_skipped: 1,
        non_linear_items: 0,
        entries_over_limit: 4,
        lone_chapter_unwrapped: false,
        joined_spine_files: 0,
      },
    };
    expect(structureDecisionRows(epub, enI18n)).toEqual([
      { label: t('inspector.structureRule'), value: t('import.splitRule.epub_toc_chapters') },
      { label: t('inspector.structureChapters'), value: '3' },
      { label: t('inspector.structureTocInText'), value: '617' },
      { label: t('inspector.structureTocDangling'), value: '2' },
      { label: t('inspector.structureNavListsSkipped'), value: '1' },
      { label: t('inspector.structureTocOverLimit'), value: '4' },
    ]);
    const unwrappedRows = structureDecisionRows(
      { ...epub, toc: { ...epub.toc!, lone_chapter_unwrapped: true } },
      enI18n,
    );
    expect(unwrappedRows).toContainEqual({
      label: t('inspector.structureLoneChapterUnwrapped'),
      value: t('inspector.structureLoneChapterUnwrappedValue'),
    });

    expect(structureDecisionSummary(decision, enI18n)).toBe('3 chapters, using # headings');
    expect(structureDecisionSummary(full, enI18n)).toBe('2 parts and 1,200 chapters, using # parts and ## chapters');
    expect(structureDecisionSummary({ ...decision, split_rule: 'single_chapter', chapter_count: 1 }, enI18n))
      .toBe('1 chapter');

    // The decision for combined files carries the rule and preamble of one file only.
    expect(structureDecisionSummary(full, enI18n, 'combined')).toBe('2 parts · 1,200 chapters');
    expect(structureDecisionSummary(decision, enI18n, 'combined')).toBe('3 chapters');
    const combinedLabels = structureDecisionRows(full, enI18n, 'combined').map((r) => r.label);
    expect(combinedLabels).toEqual(
      labels(full).filter((l) => l !== t('inspector.structureRule') && l !== t('inspector.structurePreamble')),
    );

    const mockStructure = {
      title: 'Field Notes',
      source_format: 'markdown' as const,
      chapter_count: 1200,
      total_words: 420,
      asset_count: 0,
      structured_import_warnings: [],
      structure_decision: full,
    };
    const enReport = buildImportReport(mockStructure, enI18n);
    expect(enReport).toContain(`${t('inspector.structureDecision')}\n`);
    expect(enReport).toContain(
      `- ${t('inspector.structureRule')}: ${t('import.splitRule.markdown_parts_and_chapters')}`,
    );
    expect(enReport).toContain(`- ${t('inspector.structureUntitledChapters')}: 4`);
    expect(buildImportReport({ ...mockStructure, source_format: 'combined' }, enI18n)).not.toContain(
      t('import.splitRule.markdown_parts_and_chapters'),
    );
    expect(buildImportReport({ ...mockStructure, structure_decision: null }, enI18n)).not.toContain(
      t('inspector.structureDecision'),
    );
    for (const loc of [ptI18n, esI18n, frI18n, deI18n]) {
      const report = buildImportReport(mockStructure, loc);
      expect(report).toContain(loc.t('inspector.structureDecision'));
      expect(report).not.toContain('—');
    }
  });

  it('offers every structure policy once, Auto first, in all 5 locales', () => {
    const values = structurePolicyOptions(t).map((o) => o.value);
    expect(values).toEqual([
      'auto',
      'h1_parts_h2_chapters',
      'h1_chapters',
      'h2_chapters',
      'single_chapter',
    ]);
    for (const i18n of [enI18n, ptI18n, esI18n, frI18n, deI18n]) {
      const labels = [
        ...structurePolicyOptions(i18n.t).map((o) => o.label),
        i18n.t('import.structurePolicyLabel'),
        i18n.t('import.structurePolicyTip'),
      ];
      expect(new Set(labels).size).toBe(labels.length);
      for (const label of labels) {
        expect(label).not.toMatch(/^(import|combine)\./);
        expect(label).not.toContain('—');
      }
      expect(i18n.t('import.structurePolicyTip')).toContain('.txt');
      expect(structurePolicyOptions(i18n.t)[0].label).toBe(i18n.t('import.structurePolicyAuto'));
    }
  });
});

describe('a chapter left out of print', () => {
  // Chapter 2 sits in no book: once as plain boilerplate, once as a title page from the source.
  const report = (skip: boolean) => makeEpubReport({
    volumes: makeEpubReport().volumes.map((v) => ({ ...v, node_ids: [1], last_node: 1 })),
    boilerplate_candidates: [{
      node_id: 2, title: 'Chapter 2', kind: 'chapter', word_count: 7,
      reason: 'Title page or half title from the source (Quire can print its own title page)',
      skip_in_bulk_exclusion: skip,
    }],
  });

  it('says a title page from the source is out because Quire prints its own, in every language', () => {
    for (const i18n of [enI18n, ptI18n, esI18n, frI18n, deI18n]) {
      const titlePage = selectedExclusionWarning(report(true), 2, i18n)!.message;
      const other = selectedExclusionWarning(report(false), 2, i18n)!.message;
      expect(titlePage).toBe(i18n.t('inspector.excludedTitlePageWarn', { title: 'Chapter 2' }));
      expect(other).toBe(i18n.t('inspector.excludedWarn', { title: 'Chapter 2' }));
      expect(titlePage).not.toBe(other);
    }
  });

  it('says nothing about a chapter that is in a book', () => {
    expect(selectedExclusionWarning(report(true), 1, enI18n)).toBeNull();
  });
});
