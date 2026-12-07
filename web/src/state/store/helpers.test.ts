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
import { remapDeletedBlockKey } from './runtimeHelpers';
import { makeTestVolumeSettings } from './testFixtures';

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
});
