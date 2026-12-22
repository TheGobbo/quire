import { describe, expect, it } from 'vitest';
import {
  applyOptimisticImposition,
  applyOptimisticTypography,
  deriveCapabilities,
  imposedFilenameSuffix,
  isCaliperOnlyPatch,
  mergeImpositionPatch,
  mergeTypographyPatch,
  sheetSizeSlug,
  slugFile,
  sniffDroppedFileKind,
  typographyNeedsStructureInspect,
} from './helpers';
import type { LayoutSpec, TypographyPatch } from '@/client/types';
import { ornamentPositionPatch } from '@/features/bookOptions/titleOrnament';
import { pagePaperBounds } from '@/features/pagePaper/pagePaper.options';
import { remapDeletedBlockKey } from './runtimeHelpers';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from './testFixtures';

describe('studioStore helpers', () => {
  it('slugifies filenames and formats imposed sheet suffixes', () => {
    expect(slugFile('The Little Gingerbread Man!', 'project.quire')).toBe(
      'the-little-gingerbread-man-project.quire',
    );
    expect(slugFile('   ', 'reading.pdf')).toBe('quire-reading.pdf');
    expect(slugFile('Book\u202Efdp\u2066\u2028\u200F\u061C', 'manuscript\u202E.epub')).toBe(
      'bookfdp-manuscript.epub',
    );
    expect(sheetSizeSlug({ sheet_width_mm: 297, sheet_height_mm: 210 })).toBe('a4');
    expect(sheetSizeSlug({ sheet_width_mm: 215.9, sheet_height_mm: 279.4 })).toBe('letter-portrait');
    expect(sheetSizeSlug({ sheet_width_mm: 300, sheet_height_mm: 220 })).toBe('300x220mm');

    expect(
      imposedFilenameSuffix(2, {
        sheet_width_mm: 297,
        sheet_height_mm: 210,
        format: 'sextodecimo',
        duplex_mode: 'manual_duplex',
      }),
    ).toBe('vol2-imposed-sextodecimo-manual-a4.pdf');
  });

  it('retains both ends and the export suffix at the Unicode filename limit', () => {
    expect(slugFile('Atlas des îles du golfe / édition spéciale / annexe Est', 'project.quire')).toBe(
      'atlas-des-îles-du-golfe-ion-spéciale-annexe-est-project.quire',
    );
    expect(slugFile('12345678901234567890123 // cropped // 1234567890123456789012', 'vol2-reading.pdf')).toBe(
      '12345678901234567890123-1234567890123456789012-vol2-reading.pdf',
    );
    const suffixes = [
      'project.quire', 'vol1-reading.pdf', 'illustrations.zip', 'quire-preset.json',
      imposedFilenameSuffix(1),
      imposedFilenameSuffix(1, undefined, { type: 'all_signatures_zip' }),
    ];
    for (const suffix of suffixes) {
      for (let ascii = 0; ascii <= 49; ascii++) {
        for (const wide of [1, 23, 48, 120]) {
          const title = 'A'.repeat(ascii) + '𐐀'.repeat(wide);
          const normalized = title.toLowerCase();
          const name = slugFile(title, suffix);
          if (ascii + wide <= 48) {
            expect(name).toBe(normalized + '-' + suffix);
          } else {
            expect(name.endsWith('-' + suffix)).toBe(true);
            const stem = name.slice(0, -suffix.length - 1);
            const [head, tail] = stem.split('-');
            expect([...stem]).toHaveLength(48);
            expect([...head]).toHaveLength([...tail].length + 1);
            expect(normalized.startsWith(head) && normalized.endsWith(tail)).toBe(true);
          }
        }
      }
      expect(slugFile(' .. E\u0301toile 📚 𐐀 ', suffix)).toBe('étoile-𐐨-' + suffix);
    }
  });

  it('sniffs dropped file kinds in lockstep with ImporterRegistry::sniff across all manuscript, PDF, archive, and rejected formats', () => {
    const enc = (s: string) => new TextEncoder().encode(s);
    const ole2 = new Uint8Array([0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1]);
    const utf16LeHtml = new Uint8Array([0xff, 0xfe, 0x3c, 0x00, 0x68, 0x00, 0x74, 0x00, 0x6d, 0x00, 0x6c, 0x00]);
    expect(sniffDroppedFileKind('book.quire', enc('PK\x03\x04'))).toBe('archive');
    expect(sniffDroppedFileKind('fake.quire', enc('%PDF-1.7\n'))).toBe('archive');
    expect(sniffDroppedFileKind('manuscript', enc('%PDF-1.7\n'))).toBe('pdf');
    expect(sniffDroppedFileKind('manuscript', enc('PK\x03\x04'))).toBe('manuscript');
    expect(sniffDroppedFileKind('manuscript', ole2)).toBe('manuscript');
    expect(sniffDroppedFileKind('book.epub', enc('PK\x03\x04...%PDF-1.4...'))).toBe('manuscript');
    expect(sniffDroppedFileKind('fake.epub', enc('%PDF-1.7\n'))).toBe('manuscript');
    expect(sniffDroppedFileKind('book.pdf', enc('garbage'))).toBe('pdf');
    expect(sniffDroppedFileKind('fake.pdf', enc('PK\x03\x04'))).toBe('pdf');
    for (const ext of ['md', 'markdown', 'txt', 'html', 'xhtml', 'htm', 'docx', 'doc', 'docm', 'odt']) {
      expect(sniffDroppedFileKind(`draft.${ext}`, enc('# Heading\nBody')), ext).toBe('manuscript');
      expect(sniffDroppedFileKind(`spoof.${ext}`, enc('%PDF-1.7\n')), `${ext} spoof`).toBe('manuscript');
    }
    expect(sniffDroppedFileKind('ao3-work', utf16LeHtml)).toBe('manuscript');
    expect(sniffDroppedFileKind('ao3-work', enc('<!DOCTYPE html><html><body>Hi</body></html>'))).toBe(
      'manuscript',
    );
    for (const dotted of ['Report v1.2', 'Dr. Jekyll', 'scan.bin', 'archive.tar.gz']) {
      expect(sniffDroppedFileKind(dotted, enc('%PDF-1.7\n')), dotted).toBe('pdf');
      expect(sniffDroppedFileKind(dotted, enc('PK\x03\x04')), dotted).toBe('manuscript');
      expect(sniffDroppedFileKind(dotted, ole2), `${dotted} ole2`).toBe('manuscript');
    }
  });

  it('merges queued typography patches preserving clear-then-override and null-reset semantics', () => {
    const merged = mergeTypographyPatch(
      {
        toc: { enabled: true },
        chapter_overrides: { '1': { leading_delta_pt: 0.5 }, '2': null },
      },
      {
        toc: { depth: 2 },
        chapter_overrides: { '2': { tracking_em: -0.02 } },
      },
    );
    expect(merged.toc).toEqual({ enabled: true, depth: 2 });
    expect(merged.chapter_overrides?.['2']).toEqual({
      leading_delta_pt: 0,
      tracking_em: -0.02,
      drop_cap_asset: null,
    });

    const cleared = mergeTypographyPatch(
      { chapter_overrides: { '1': { leading_delta_pt: 0.5 } } },
      { clear_chapter_overrides: true, chapter_overrides: { '3': { tracking_em: 0.01 } } },
    );
    expect(cleared.clear_chapter_overrides).toBe(true);
    expect(cleared.chapter_overrides).toEqual({ '3': { tracking_em: 0.01 } });
  });

  it('shows every chapter-craft and page ornament setting in a patch at once, merging groups field by field', () => {
    const base = makeTestVolumeSettings();
    const scalars = {
      chapter_heading_ornament_position: 'behind',
      chapter_heading_ornament_opacity: 0.3,
      chapter_title_size_pt: 24,
      chapter_title_case: 'small_caps',
      chapter_title_tracking_em: 0.1,
      accent_color: '#7A1F5C',
      chapter_label_mode: 'labeled_roman',
      chapter_label_text: 'Book',
      chapter_ornament_gap_mm: 4,
      chapter_after_space_mm: 12,
      opening_lead_in: 'words',
      opening_lead_in_words: 3,
      opening_lead_in_style: 'bold_uppercase',
      running_head_size_pt: 9,
      running_head_case: 'small_caps',
      running_head_italic: false,
      running_head_tracking_em: 0.05,
      running_head_recto: 'book',
    } as const satisfies TypographyPatch;
    for (const [key, value] of Object.entries(scalars)) {
      expect(base.layout[key as keyof LayoutSpec], key).not.toEqual(value);
    }
    const ornaments = {
      title_page_ornament: { asset: 'vine', show_rule: true },
      divider_ornament: { position: 'above', height_mm: 22 },
      end_page_ornament: { opacity: 0.6, gap_mm: 7 },
    } as const satisfies TypographyPatch;
    const next = applyOptimisticTypography(base, {
      ...scalars,
      ...ornaments,
      accent_targets: { running_head: true },
    });
    for (const page of ['title_page_ornament', 'divider_ornament', 'end_page_ornament'] as const) {
      expect(next.layout[page], page).toEqual({ ...base.layout[page], ...ornaments[page] });
    }
    for (const [key, value] of Object.entries(scalars)) {
      expect(next.layout[key as keyof LayoutSpec], key).toEqual(value);
    }
    expect(next.layout.accent_targets).toEqual({ ...base.layout.accent_targets, running_head: true });

    // Moving art behind fades it in the same frame, so the title never shows dark art over it.
    const opacity = TEST_CONTRACT_BOUNDS.page_ornament.opacity;
    const behind = (role: 'chapter_heading_ornament' | 'divider_ornament') =>
      applyOptimisticTypography(base, ornamentPositionPatch(role, 'behind', base.layout, opacity)).layout;
    const heading = behind('chapter_heading_ornament');
    expect(heading.chapter_heading_ornament_position).toBe('behind');
    expect(heading.chapter_heading_ornament_opacity).toBe(0.3);
    expect(behind('divider_ornament').divider_ornament).toMatchObject({ position: 'behind', opacity: 0.3 });

    const cleared = applyOptimisticTypography(next, { accent_color: null, chapter_label_text: '  ' });
    expect(cleared.layout.accent_color).toBeNull();
    expect(cleared.layout.chapter_label_text).toBeNull();

    // Queued partial target patches keep every field they name.
    expect(
      mergeTypographyPatch({ accent_targets: { headings: false } }, { accent_targets: { rules: false } })
        .accent_targets,
    ).toEqual({ headings: false, rules: false });
    // So do queued ornament patches, each on the page it names.
    expect(
      mergeTypographyPatch(
        { title_page_ornament: { asset: 'vine', gap_mm: 6 }, divider_ornament: { gap_mm: 3 } },
        { title_page_ornament: { gap_mm: 8 }, end_page_ornament: { show_rule: false } },
      ),
    ).toEqual({
      title_page_ornament: { asset: 'vine', gap_mm: 8 },
      divider_ornament: { gap_mm: 3 },
      end_page_ornament: { show_rule: false },
    });
  });

  it('applies optimistic typography and imposition updates synchronously', () => {
    const base = makeTestVolumeSettings();
    const typoNext = applyOptimisticTypography(base, {
      font_size_pt: 12.5,
      page_direction: 'rtl',
      include_toc: true,
    });
    expect(typoNext.layout.font_size_pt).toBe(12.5);
    expect(typoNext.layout.page_direction).toBe('rtl');
    expect(typoNext.imposition.page_direction).toBe('rtl');
    expect(typoNext.toc.enabled).toBe(true);

    const impMerged = mergeImpositionPatch(
      { sewing_marks: { mode: 'spine_outside', stations: 5 } },
      { sewing_marks: { margin_mm: 18 }, format: 'octavo' },
    );
    expect(impMerged.sewing_marks).toEqual({
      mode: 'spine_outside',
      stations: 5,
      margin_mm: 18,
    });

    const impNext = applyOptimisticImposition(base, {
      format: 'sextodecimo',
      paper_caliper_mm: 0.14,
      page_direction: 'rtl',
    });
    expect(impNext.imposition.format).toBe('sextodecimo');
    expect(impNext.paper_caliper_mm).toBe(0.14);
    expect(impNext.layout.page_direction).toBe('rtl');

    expect(isCaliperOnlyPatch({ paper_caliper_mm: 0.12 })).toBe(true);
    expect(isCaliperOnlyPatch({ paper_caliper_mm: 0.12, creep_mm: 1 })).toBe(false);
    expect(typographyNeedsStructureInspect({ trim_width_mm: 130 })).toBe(true);
    expect(typographyNeedsStructureInspect({ running_headers: false })).toBe(false);

    // Full-page artwork framing merge & optimistic clear semantics.
    const framingMerged = mergeTypographyPatch(
      {
        title_page_framing: { fit: 'cover', zoom: 1.5 },
        divider_page_framings: { '10': null },
      },
      {
        title_page_framing: { offset_x: -0.4 },
        divider_page_framings: { '10': { rotation: 'deg90' } },
      },
    );
    expect(framingMerged.title_page_framing).toEqual({ fit: 'cover', zoom: 1.5, offset_x: -0.4 });
    expect(framingMerged.divider_page_framings?.['10']).toEqual({
      fit: 'contain',
      rotation: 'deg90',
      zoom: 1,
      offset_x: 0,
      offset_y: 0,
    });

    const framed = applyOptimisticTypography(base, {
      title_page_asset: 'cover',
      title_page_framing: { fit: 'cover', rotation: 'deg90', zoom: 1.4, offset_x: 0.25 },
      divider_page_assets: { '10': 'div-art' },
      divider_page_framings: { '10': { fit: 'margins' } },
    });
    expect(framed.layout.title_page_framing).toEqual({
      fit: 'cover',
      rotation: 'deg90',
      zoom: 1.4,
      offset_x: 0.25,
      offset_y: 0,
    });
    expect(framed.layout.divider_page_framings?.['10']?.fit).toBe('margins');

    const cleared = applyOptimisticTypography(framed, {
      title_page_asset: null,
      divider_page_assets: { '10': null },
    });
    expect(cleared.layout.title_page_framing).toEqual({
      fit: 'contain',
      rotation: 'deg0',
      zoom: 1,
      offset_x: 0,
      offset_y: 0,
    });
    expect(cleared.layout.divider_page_framings?.['10']).toBeUndefined();
  });

  it('derives empty capabilities when no structure is loaded', () => {
    expect(deriveCapabilities(null)).toEqual({
      can_edit_structure: false,
      can_edit_text: false,
      can_typeset: false,
      can_impose: false,
      can_configure_images: false,
      can_split_volumes: false,
      can_preview_chapter: false,
      can_nudge_trailing_pages: false,
    });
  });

  it('remaps deleted block keys while leaving unrelated chapters untouched', () => {
    const sortedDeleted = [1, 4];
    const deletedSet = new Set(sortedDeleted);
    expect(remapDeletedBlockKey('1:0', 1, sortedDeleted, deletedSet)).toBe('1:0');
    expect(remapDeletedBlockKey('1:1', 1, sortedDeleted, deletedSet)).toBeNull();
    expect(remapDeletedBlockKey('1:2', 1, sortedDeleted, deletedSet)).toBe('1:1');
    expect(remapDeletedBlockKey('1:4', 1, sortedDeleted, deletedSet)).toBeNull();
    expect(remapDeletedBlockKey('1:6', 1, sortedDeleted, deletedSet)).toBe('1:4');
    expect(remapDeletedBlockKey('2:4', 1, sortedDeleted, deletedSet)).toBe('2:4');
    expect(remapDeletedBlockKey('10:1', 1, sortedDeleted, deletedSet)).toBe('10:1');
    expect(remapDeletedBlockKey('1:', 1, sortedDeleted, deletedSet)).toBeNull();
    expect(remapDeletedBlockKey('1:-1', 1, sortedDeleted, deletedSet)).toBeNull();
  });
  it('keeps a page size pick and a typed trim apart when their writes coalesce', () => {
    // The core refuses fit_sheet together with a trim, so the later pick must replace the earlier.
    expect(
      mergeTypographyPatch({ page_size: 'fit_sheet' }, { trim_width_mm: 148, trim_height_mm: 210 }),
    ).toEqual({ trim_width_mm: 148, trim_height_mm: 210 });
    expect(
      mergeTypographyPatch({ trim_width_mm: 148, trim_height_mm: 210, margin_top_mm: 12 }, { page_size: 'fit_sheet' }),
    ).toEqual({ margin_top_mm: 12, page_size: 'fit_sheet' });

    const base = makeTestVolumeSettings();
    const fitted = applyOptimisticTypography(base, { page_size: 'fit_sheet' });
    expect(fitted.layout.page_size).toBe('fit_sheet');
    expect(applyOptimisticTypography(fitted, { trim_width_mm: 148 }).layout.page_size).toBe('fixed');

    expect(typographyNeedsStructureInspect({ page_size: 'fit_sheet' })).toBe(true);
  });
  it('moves the page floor with the margins while a margin write is in flight', () => {
    const base = makeTestVolumeSettings();
    const saved = {
      ...base,
      layout: { ...base.layout, trim_width_mm: 94, trim_height_mm: 200, margin_inner_mm: 37, margin_outer_mm: 37 },
      page_floor_width_mm: 94,
      page_floor_height_mm: base.page_floor_height_mm,
    };
    const shown = applyOptimisticTypography(saved, { margin_inner_mm: 20 });
    expect(shown.page_floor_width_mm).toBe(77);
    expect(shown.page_floor_height_mm).toBe(saved.page_floor_height_mm);
    expect(pagePaperBounds(shown).trim_width_mm.min).toBe(77);

    const taller = applyOptimisticTypography(saved, { margin_top_mm: base.layout.margin_top_mm + 4, margin_bottom_mm: base.layout.margin_bottom_mm - 1 });
    expect(taller.page_floor_height_mm).toBe(saved.page_floor_height_mm + 3);
  });
});
