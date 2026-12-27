import { readFileSync } from 'node:fs';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';
import { createTranslator, type MessageKey } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { formatSmartTypographyToast } from '@/state/store/editorSlice';
import {
  countReportWarnings,
  fitMarginsPatch,
  formatBookChanges,
  openedBookToast,
  formatByteLimit,
  formatByteSize,
  formatStructuredWarning,
  formatStructuredWarningAtPage,
  humanizeError,
  humanizeMarkupError,
  isInformationalWarning,
  toStructuredList,
} from './humanizeError';
import {
  parseErrorDetail,
  QuireError,
  type ClipSide,
  type ErrorReason,
  type ImpositionShiftField,
  type MarkupErrorDetail,
  type RangeViolation,
  type RoomShortfall,
  type StructuredWarning,
  type WarningDetail,
} from './types';

const en = createTranslator('en', null);
const pt = createTranslator('pt-BR', ptBrMessages);
const es = createTranslator('es', esMessages);
const fr = createTranslator('fr', frMessages);
const de = createTranslator('de', deMessages);

const NON_ENGLISH = [
  { code: 'pt-BR', tr: pt },
  { code: 'es', tr: es },
  { code: 'fr', tr: fr },
  { code: 'de', tr: de },
] as const;

const FORBIDDEN_SNIPPETS = [
  'Duplicate node_id',
  'duplicate node_id',
  'Unknown node_id',
  'unknown node_id',
  'DELETE /mcp',
  'MCP',
  'Trim width',
  'trim_width_mm',
  'block(s)',
  'title(s)',
  'central directory',
  'roxmltree',
  'unexpected token',
  'MediaBox',
  'unrecognized rust detail',
];

function expectCleanTranslated(locale: string, text: string) {
  for (const forbidden of FORBIDDEN_SNIPPETS) {
    expect(text, `${locale} text leaked "${forbidden}": ${text}`).not.toContain(forbidden);
  }
}

const ALL = [{ code: 'en', tr: en }, ...NON_ENGLISH] as const;

/** Asserts `err` reads as `expected(t)` in every locale and differs from English elsewhere. */
function expectLocalized(err: QuireError, expected: (t: typeof en.t) => string) {
  const enMessage = humanizeError(err, en.t).message;
  for (const { code, tr } of ALL) {
    const res = humanizeError(err, tr.t);
    expect(res.localized, `${code}:${err.code}`).toBe(true);
    expect(res.raw, `${code}:${err.code}`).toBe(err.message);
    expect(res.message, `${code}:${err.code}`).toBe(expected(tr.t));
    if (code !== 'en') {
      expect(res.message, `${code}:${err.code}`).not.toBe(enMessage);
      expectCleanTranslated(code, res.message);
    }
  }
}

const MIB = 1024 * 1024;

describe('humanizeError', () => {
  it('keeps the recovery filename in diagnostics and localizes the warning in every locale', () => {
    const raw = 'Restore failed. Preserve the hidden backup .Face.ttf.backup-1-2 in the same folder.';
    const error = new QuireError(raw, 'recovery_required');
    expectLocalized(error, (t) => t('errors.recoveryRequired'));
    expect(humanizeError(error, en.t).rawIsCause).toBe(true);
  });

  it('warns when a book a later release saved opens, and confirms any other book plainly', () => {
    const newer: StructuredWarning = {
      code: 'general', informational: false, message: '',
      detail: { kind: 'archive_newer_version', found: '2027.06.01', supported: '2026.12.19' },
    };
    const other: StructuredWarning = { code: 'general', informational: false, message: 'Other.' };
    expect(openedBookToast(undefined, 'Opened.', en)).toEqual({ tone: 'ok', message: 'Opened.' });
    expect(openedBookToast([other], 'Opened.', en)).toEqual({ tone: 'ok', message: 'Opened.' });
    const toast = openedBookToast([other, newer], 'Opened.', en);
    expect(toast.tone).toBe('warn');
    expect(toast.message).toMatch(/^Opened\. .*2027\.06\.01.*2026\.12\.19/);
  });

  it('names one affected book and keeps a many-book notice short without losing either print setting', () => {
    const reset = (id: number, range: boolean, schedule: boolean): StructuredWarning => ({
      code: 'general', informational: false, message: '',
      detail: { kind: 'book_print_selection_reset', volume_id: id, page_range: range, custom_signatures: schedule },
    });
    const one = reset(7, true, false);
    expect(formatBookChanges([one], en)).toBe('Book 7 · Page range reset.');
    expect(formatBookChanges([one, reset(8, true, false)], en)).toBe('2 books · Page range reset.');
    expect(formatBookChanges([one, reset(8, false, true)], en)).toBe(
      '2 books · Page range and custom signatures reset.',
    );
  });

  it('reads no English error prose: humanizeError.ts has no word-bearing regex literals', () => {
    const path = new URL('./humanizeError.ts', import.meta.url);
    const source = ts.createSourceFile('humanizeError.ts', readFileSync(path, 'utf8'), ts.ScriptTarget.Latest);
    const offenders: string[] = [];
    const visit = (node: ts.Node, fn: string | undefined) => {
      const name = ts.isFunctionDeclaration(node) ? node.name?.text : fn;
      if (ts.isRegularExpressionLiteral(node)) {
        if (/[a-z]{3,}/i.test(node.text)) offenders.push(`${name ?? '<module>'}: ${node.text}`);
      }
      ts.forEachChild(node, (child) => visit(child, name));
    };
    visit(source, undefined);
    expect(offenders).toEqual([]);
  });

  it('frames .quire archive failures with their typed cause', () => {
    const causes: Array<[ErrorReason, MessageKey]> = [
      ['invalid_structure', 'errors.archiveCauseInvalidStructure'],
      ['invalid_settings', 'errors.archiveCauseInvalidSettings'],
      ['missing_manifest', 'errors.archiveCauseMissingManifest'],
      ['corrupt_zip', 'errors.archiveCauseCorruptZip'],
      ['bad_manifest', 'errors.archiveCauseBadManifest'],
      ['unsupported_version', 'errors.archiveCauseUnsupportedVersion'],
      ['missing_asset', 'errors.archiveCauseMissingAsset'],
      ['unsafe_path', 'errors.archiveCauseUnsafePath'],
      ['pdf_invalid', 'errors.archiveCauseCorruptPdf'],
      ['pdf_encrypted', 'errors.pdfEncrypted'],
      ['pdf_empty', 'errors.pdfEmpty'],
      ['pdf_too_large', 'errors.pdfCauseTooLarge'],
    ];
    for (const [reason, cause] of causes) {
      expectLocalized(new QuireError('project archive failed: x', 'archive_failed', { reason }), (t) =>
        t('errors.archiveFailedWithCause', { cause: t(cause) }),
      );
    }
    expectLocalized(new QuireError('project archive failed: io', 'archive_failed'), (t) =>
      t('errors.archiveFailed'),
    );
    expectLocalized(new QuireError('x', 'archive_failed', { reason: 'archive_size_limit' }), (t) =>
      t('errors.archiveCauseSizeLimit'),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'archive_size_limit' }), (t) =>
      t('errors.editArchiveLimit'),
    );
    expect(
      humanizeError(
        new QuireError('x', 'archive_failed', { reason: 'missing_manifest' }),
        pt.t,
      ).message,
    ).toContain('Falta o manifesto project.json');
  });

  it('formats range violations from the field, bounds, and unit the core reports', () => {
    const range = (r: RangeViolation) =>
      new QuireError('reworded range prose', 'invalid_input', { reason: 'invalid_settings', range: r });
    expectLocalized(range({ field: 'page_range', min: 1, max: 16, unit: 'pages', got: 19 }), (t) =>
      t('impose.pageRangeError.exceeds', { page: 19, total: 16 }),
    );
    expectLocalized(
      new QuireError('wrong order', 'invalid_input', { reason: 'invalid_page_range' }),
      (t) => t('impose.pageRangeError.syntax'),
    );
    expectLocalized(
      new QuireError('too long', 'invalid_input', { reason: 'too_many_selected_pages', limit: 140 }),
      (t) => t('warn.pageRangeTooManyPages', { limit: 140 }),
    );
    expectLocalized(
      new QuireError('nothing left', 'invalid_input', { reason: 'empty_page_range' }),
      (t) => t('impose.pageRangeError.empty'),
    );
    expect(
      humanizeError(range({ field: 'trim_width_mm', min: 50, max: 500, unit: 'mm', got: 10 }), en.t)
        .message,
    ).toBe('Trim width must be between 50 and 500 mm.');
    expect(
      humanizeError(range({ field: 'trim_width_mm', min: 50, max: 500, unit: 'mm' }), pt.t).message,
    ).toBe('Largura do formato deve ficar entre 50 e 500 mm.');
    expectLocalized(range({ field: 'target_pages', min: 24, max: 1200, unit: 'pages' }), (t) =>
      t('errors.valueBetween', {
        field: t('errors.field.targetPages'),
        min: '24',
        max: `1200 ${t('errors.field.pages')}`,
      }),
    );
    expectLocalized(
      range({ field: 'volume title', min: 1, max: 300, unit: 'characters', got: 301 }),
      (t) =>
        t('errors.valueBetween', {
          field: t('pageDesign.bookTitle'),
          min: '1',
          max: `300 ${t('errors.field.characters')}`,
        }),
    );
    expectLocalized(range({ field: 'image width_percent', min: 5, max: 100, unit: 'percent' }), (t) =>
      t('errors.valueBetween', { field: t('images.widthPercent'), min: '5', max: '100%' }),
    );
    expectLocalized(range({ field: 'custom_signatures[2]', min: 1, max: 16 }), (t) =>
      t('errors.valueBetween', { field: t('impose.customSigs'), min: '1', max: '16' }),
    );
    expectLocalized(range({ field: 'max_pages', min: 1, max: 20, got: 21 }), (t) => {
      const label = t('errors.field.pages');
      return t('errors.valueBetween', {
        field: label.charAt(0).toUpperCase() + label.slice(1),
        min: '1',
        max: '20',
      });
    });
  });

  it('names each text control and gives the maximum without a redundant zero, including indexed pages', () => {
    const labels: Record<string, MessageKey> = {
      'toc.title': 'typeset.tocTitle',
      'scene_break_glyph': 'typeset.sceneBreak',
      'chapter_label_text': 'bookOpt.labelText',
      'volume subtitle': 'pageDesign.subtitle',
      'volume author_line': 'pageDesign.authorLine',
      end_page_title: 'pageDesign.endTitle',
      end_page_subtitle: 'pageDesign.endSubtitle',
      'added_pages[0].name': 'pageDesign.name',
      'added_pages[11].source': 'pageDesign.source',
      'added_pages[2].text': 'pageDesign.tabText',
      name: 'preset.exportNameLabel',
      description: 'preset.exportDescLabel',
      title: 'structure.nodeTitle',
      'split.subtitle_pattern': 'structure.subtitlePattern',
      'split.author_line': 'structure.volumeAuthor',
    };
    for (const [path, key] of Object.entries(labels)) {
      for (const field of [path, 'patch.' + path]) {
        const error = new QuireError('Technical detail', 'invalid_input', {
          range: { field, unit: 'characters', min: 0, max: 127, got: 132 },
        });
        expectLocalized(error, (t) => t('errors.maxCharacters', { field: t(key), max: 127 }));
      }
    }
  });

  it('labels every numeric layout field the core range-checks in all five locales', () => {
    const layoutRust = readFileSync(
      new URL('../../../crates/quire-core/src/model/layout.rs', import.meta.url),
      'utf8',
    );
    const validate = layoutRust.slice(layoutRust.indexOf('fn validate_with_asset_lookup'));
    const fields = [
      ...new Set([...validate.matchAll(/\.check\(\s*"([a-z_]+)"/g)].map((m) => m[1])),
    ];
    expect(fields).toContain('chapter_title_size_pt');
    expect(fields).toContain('running_head_tracking_em');
    for (const field of fields) {
      const err = new QuireError('x', 'invalid_input', {
        reason: 'invalid_settings',
        range: { field, min: 1, max: 2 },
      });
      for (const { code, tr } of ALL) {
        expect(humanizeError(err, tr.t).message, `${code}:${field}`).not.toContain(field);
      }
    }
  });

  it('labels every field a chapter break scan or split range-checks in all five locales', () => {
    const rust = ['chapter_breaks.rs', 'split.rs']
      .map((file) => readFileSync(new URL(`../../../crates/quire-core/src/structure/${file}`, import.meta.url), 'utf8'))
      .join('\n');
    const fields = new Set(
      [
        ...rust.matchAll(/out_of_range\(\s*"([a-z_]+)"/g),
        ...rust.matchAll(/check_pattern_len\(\s*"([a-z_]+)"/g),
        ...rust.matchAll(/field: "([a-z_]+)"\.into\(\)/g),
      ].map((m) => m[1]),
    );
    expect([...fields].sort()).toEqual(['levels', 'max_chars', 'pattern', 'points', 'prefix', 'scope_node_ids']);
    for (const field of fields) {
      const err = new QuireError(`${field} must be between 1 and 6`, 'invalid_input', {
        reason: 'invalid_settings',
        range: { field, min: 1, max: 6, got: 9 },
      });
      for (const { code, tr } of ALL) {
        // An unlabeled field would print its core name where the label goes.
        const unlabeled = [
          tr.t('errors.valueBetween', { field: field.charAt(0).toUpperCase() + field.slice(1), min: '1', max: '6' }),
          tr.t('errors.lengthBetween', { field, min: '1', max: '6' }),
        ];
        expect(unlabeled, `${code}:${field}`).not.toContain(humanizeError(err, tr.t).message);
      }
    }
    const prefix = new QuireError('prefix must be between 1 and 256', 'invalid_input', {
      reason: 'invalid_settings',
      range: { field: 'prefix', min: 1, max: 256, got: 0 },
    });
    expectLocalized(prefix, (t) =>
      t('errors.lengthBetween', { field: t('chapterSplit.prefixLabel'), min: '1', max: '256' }),
    );
  });

  it('reads an invalid chapter break pattern as a localized sentence that keeps only the engine cause', () => {
    const err = new QuireError('pattern is not a valid regular expression', 'invalid_input', {
      reason: 'invalid_pattern',
      causes: ['unclosed group'],
    });
    expectLocalized(err, (t) => t('errors.invalidPattern', { cause: 'unclosed group' }));
    expect(humanizeError(err, en.t).message).toBe('This pattern is not a valid regular expression (unclosed group).');
    // Without a cause the sentence stands alone: the English lead-in is never shown as one.
    const bare = new QuireError('pattern is not a valid regular expression', 'invalid_input', {
      reason: 'invalid_pattern',
    });
    expectLocalized(bare, (t) => t('errors.invalidPatternNoCause'));
    const parsed = parseErrorDetail({ reason: 'invalid_pattern', causes: ['unclosed group', 7] });
    expect(humanizeError(new QuireError('x', 'invalid_input', parsed), en.t).message).toContain('(unclosed group)');
  });

  it('reads every refused split point as a localized sentence without the core lead-in or node ids', () => {
    const refusals: Array<[ErrorReason, string, MessageKey]> = [
      ['split_not_chapter', 'split point 0 (node 4, block 0): names a part, volume, or book, not a chapter', 'errors.splitNotChapter'],
      ['split_block_out_of_range', "split point 0 (node 1, block 90): the block index is past its chapter's 12 block(s)", 'errors.splitBlockOutOfRange'],
      ['split_not_boundary', 'split point 0 (node 1, block 3): only a heading, paragraph, or scene break can start a chapter unless keep_block is true', 'errors.splitNotBoundary'],
      ['split_empty_chapter', 'split point 0 (node 1, block 4): the split would leave a chapter with no blocks', 'errors.splitEmptyChapter'],
      ['split_at_chapter_start', 'split point 0 (node 1, block 0): the block already opens its chapter', 'errors.splitAtChapterStart'],
      ['split_point_repeated', "split point 1 repeats an earlier point's block", 'errors.splitPointRepeated'],
    ];
    for (const [reason, raw, key] of refusals) {
      const err = new QuireError(raw, 'invalid_input', { reason });
      expectLocalized(err, (t) => t(key));
      for (const { code, tr } of ALL) {
        const message = humanizeError(err, tr.t).message;
        expect(message, `${code}:${reason}`).not.toMatch(/split point|node \d|block \d|keep_block/);
      }
    }
    const tooLong = new QuireError(
      'split point 0 (node 1, block 2): block text exceeds the 500-character chapter title limit',
      'invalid_input',
      { reason: 'split_title_too_long', limit: 500 },
    );
    expectLocalized(tooLong, (t) => t('errors.splitTitleTooLong', { limit: (500).toLocaleString() }));
    expect(humanizeError(tooLong, en.t).message).toBe('This block is too long for a chapter title: the limit is 500 characters.');
  });

  it('names the limit on the parts that a Word export refers to when a book needs more', () => {
    const err = new QuireError(
      'the .docx file would need 16385 package relationships for its pictures, headers, footers and other parts',
      'invalid_input',
      { reason: 'docx_relationship_limit', limit: 16_384 },
    );
    expectLocalized(err, (t) => t('errors.docxRelationshipLimit', { limit: (16_384).toLocaleString() }));
    expect(humanizeError(err, en.t).message).toBe(
      `A Word file from Quire can refer to at most ${(16_384).toLocaleString()} distinct document parts, such as pictures, headers and footers, and this book needs more. Export one volume at a time.`,
    );
  });

  it('asks for blocks that are not next to each other when two adjacent selected blocks would leave an empty chapter', () => {
    // Splitting at blocks 3 and 4 with both as titles leaves the chapter opened at block 3 empty.
    const err = new QuireError('split point 0 (node 1, block 3): the split would leave a chapter with no blocks', 'invalid_input', {
      reason: 'split_empty_chapter',
    });
    expect(humanizeError(err, en.t).message).toBe(
      'Each new chapter needs at least one block. Choose blocks that are not next to each other.',
    );
  });

  it('names the size limit of a chapter break pattern that compiles too large', () => {
    const err = new QuireError('pattern compiles past the 1048576-byte limit', 'invalid_input', {
      reason: 'pattern_too_complex',
      limit: MIB,
    });
    expectLocalized(err, (t) => t('errors.patternTooComplex', { size: formatByteLimit(MIB, t) }));
    expect(humanizeError(err, en.t).message).toBe('This pattern is too complex: it needs more than 1 MB. Simplify it.');
  });

  it('labels MCP schema range errors by the core field their argument path ends in', () => {
    const mcpRange = (r: RangeViolation) =>
      new QuireError(`${r.field} must be between ${r.min} and ${r.max}`, 'invalid_input', {
        reason: 'invalid_settings',
        range: r,
      });
    expectLocalized(mcpRange({ field: 'patch.sheet_width_mm', min: 100, max: 1000, got: 50 }), (t) =>
      t('errors.valueBetween', { field: t('impose.sheetWidth'), min: '100', max: '1000' }),
    );
    expectLocalized(mcpRange({ field: 'spec.creep_mm', min: 0, max: 15, got: 20 }), (t) =>
      t('errors.valueBetween', { field: t('impose.creep'), min: '0', max: '15' }),
    );
    expectLocalized(
      mcpRange({ field: 'patch.sewing_marks.margin_mm', min: 2, max: 60, got: 1 }),
      (t) => t('errors.valueBetween', { field: t('impose.sewingMargin'), min: '2', max: '60' }),
    );
    expectLocalized(mcpRange({ field: 'patch.custom_signatures[0]', min: 1, max: 64, got: 0 }), (t) =>
      t('errors.valueBetween', { field: t('impose.customSigs'), min: '1', max: '64' }),
    );
    // An integer wider than its schema format reports the format's own maximum.
    expectLocalized(mcpRange({ field: 'volume_id', min: 1, max: 4_294_967_295, got: 5e9 }), (t) =>
      t('errors.valueBetween', { field: 'Volume_id', min: '1', max: '4294967295' }),
    );
  });

  it('reports caption length overruns as a caption limit, not a range', () => {
    for (const field of ["caption_override on image 'author's-map.png'", 'image caption']) {
      expectLocalized(
        new QuireError('reworded', 'invalid_input', {
          reason: 'invalid_settings',
          range: { field, min: 0, max: 500, unit: 'characters', got: 600 },
        }),
        (t) => t('err.captionTooLong', { max: 500, got: 600 }),
      );
    }
    expect(
      humanizeError(
        new QuireError('x', 'invalid_input', {
          range: { field: 'caption_override', min: 0, max: 500, unit: 'characters', got: 600 },
        }),
        pt.t,
      ).message,
    ).toBe('A legenda da imagem não pode exceder 500 caracteres (600 digitados).');
  });

  it('maps structure and settings rejections without a range to their generic sentences', () => {
    expectLocalized(new QuireError('duplicate node_id 7', 'invalid_input', { reason: 'invalid_structure' }), (t) =>
      t('errors.invalidStructure'),
    );
    expectLocalized(
      new QuireError('horizontal margins exceed trim width', 'invalid_input', {
        reason: 'invalid_settings',
      }),
      (t) => t('errors.invalidSettings'),
    );
  });

  it('completes the manuscript import sentence with the typed cause whatever code carries it', () => {
    const causes: Array<[ErrorReason, MessageKey]> = [
      ['not_zip', 'errors.importCauseNotZip'],
      ['corrupt_container', 'errors.importCauseCorruptContainer'],
      ['malformed_markup', 'errors.importCauseMalformedXml'],
      ['no_content', 'errors.importCauseNoChapters'],
      ['content_limit', 'errors.importCauseContentLimit'],
      ['import_size_limit', 'errors.importCauseSizeLimit'],
      ['missing_package', 'errors.importCauseMissingPackage'],
      ['drm', 'errors.importCauseDrm'],
    ];
    for (const [reason, cause] of causes) {
      for (const code of ['import_failed', 'invalid_input'] as const) {
        expectLocalized(new QuireError('source import failed: x', code, { reason }), (t) =>
          t('errors.importFailed', { cause: t(cause) }),
        );
      }
    }
    expectLocalized(new QuireError('source import failed: unrecognized rust detail', 'import_failed'), (t) =>
      t('errors.importFailed', { cause: t('errors.importCauseUnreadable') }),
    );
  });

  it('names the cause of every import failure without pointing back to Details', () => {
    // The Diagnostics log shows this text under the toast's Details link, so it must state the
    // cause itself in every locale. Covers every reason an import error can carry, and none.
    const importReasons: Array<ErrorReason | undefined> = [
      undefined,
      'not_zip',
      'corrupt_container',
      'malformed_markup',
      'no_content',
      'content_limit',
      'import_size_limit',
      'missing_package',
      'drm',
      'empty_file',
      'unsupported_format',
      'invalid_text_encoding',
      'html_tag_soup',
      'quire_as_source',
      'docm_unsupported',
      'doc_legacy_unsupported',
      'odt_unsupported',
      'docx_not_enabled',
      'docx_is_epub',
      'invalid_docx',
      'pdf_invalid',
      'pdf_encrypted',
      'pdf_empty',
      'pdf_too_large',
    ];
    const codes = ['import_failed', 'invalid_input', 'pdf_import_failed'] as const;
    for (const code of codes) {
      for (const reason of importReasons) {
        // The sniffer's `invalid_input` rejections always carry a reason.
        if (code === 'invalid_input' && !reason) continue;
        const err = new QuireError('engine detail', code, reason ? { reason } : {});
        const enMessage = humanizeError(err, en.t).message;
        for (const { code: locale, tr } of ALL) {
          const res = humanizeError(err, tr.t);
          const label = `${locale}:${code}:${reason ?? 'none'}`;
          expect(res.localized, label).toBe(true);
          expect(res.message, label).not.toBe(tr.t('errors.unknown'));
          expect(res.message, label).not.toContain(tr.t('diagnostics.toastDetails'));
          if (locale !== 'en') expect(res.message, label).not.toBe(enMessage);
        }
      }
    }
  });

  it('names rejected source formats and combine limits from their typed reason', () => {
    const sentences: Array<[ErrorReason, MessageKey]> = [
      ['quire_as_source', 'errors.quireAsSource'],
      ['docm_unsupported', 'errors.importDocmUnsupported'],
      ['doc_legacy_unsupported', 'errors.importDocLegacyUnsupported'],
      ['odt_unsupported', 'errors.importOdtUnsupported'],
      ['docx_not_enabled', 'errors.importDocxNotEnabled'],
      ['docx_is_epub', 'errors.importDocxIsEpub'],
      ['invalid_docx', 'errors.importInvalidDocx'],
      ['invalid_text_encoding', 'errors.importInvalidTextEncoding'],
      ['html_tag_soup', 'errors.importHtmlTagSoup'],
      ['unsupported_format', 'errors.unsupportedFormat'],
      ['empty_file', 'errors.emptyFile'],
      ['combine_pdf_or_quire', 'errors.combineUnsupportedPdfOrQuire'],
      ['append_pdf_or_quire', 'errors.appendUnsupportedPdfOrQuire'],
      ['replace_pdf_or_quire', 'errors.replaceUnsupportedPdfOrQuire'],
      ['replacement_expired', 'errors.replacementExpired'],
    ];
    for (const [reason, key] of sentences) {
      for (const code of ['invalid_input', 'import_failed'] as const) {
        expectLocalized(new QuireError('reworded rejection', code, { reason }), (t) => t(key));
      }
    }
    const archive = new QuireError('x', 'invalid_input', { reason: 'quire_as_source' });
    for (const { code, tr } of ALL) {
      expect(humanizeError(archive, tr.t).message, code).toContain(tr.t('file.openFile'));
    }
    expectLocalized(
      new QuireError('reworded', 'invalid_input', { reason: 'combine_too_many_files', limit: 200 }),
      (t) => t('errors.combineTooManyFiles', { max: 200 }),
    );
    expectLocalized(
      new QuireError('reworded', 'invalid_input', { reason: 'combine_too_large', limit: 256 * MIB }),
      (t) => t('errors.combineTooLarge', { size: formatByteLimit(256 * MIB, t) }),
    );
  });

  it('localizes the font admission code even when filenames and engine messages change', () => {
    for (const [font_admission_code, key] of [
      ['invalid_filename', 'errors.fontFilename'],
      ['zip_rejected', 'errors.fontZipRejected'],
      ['invalid_container', 'errors.fontRejected'],
      ['open_type_parse_failed', 'errors.fontRejected'],
      ['future_code', 'errors.fontRejected'],
    ] as const) {
      const detail = parseErrorDetail({ font_admission_code });
      const error = new QuireError('unrecognized rust detail', 'invalid_input', detail);
      expectLocalized(error, (t) => t(key));
    }
    for (const invalid of [undefined, null, true, [], '', 42]) {
      expect(parseErrorDetail({ font_admission_code: invalid })).toEqual({});
    }
  });

  it('locates an untitled book in the pending split and labels the text constraints', () => {
    for (const id of [1, 4, 18]) {
      const error = new QuireError('unrecognized rust detail', 'invalid_input',
        parseErrorDetail({ reason: 'missing_book_title', volume_id: id }));
      expectLocalized(error, (t) => t('errors.missingBookTitle', { id }));
    }
    for (const field of ['split.title', 'split.author_line', 'split.subtitle', 'split.subtitle_pattern']) {
      const error = new QuireError('unrecognized rust detail', 'invalid_input', {
        range: { field, min: 0, max: 180, unit: 'characters', got: 200 },
      });
      for (const { tr } of ALL) {
        const result = humanizeError(error, tr.t);
        expect(result.message).not.toContain('split.');
        expect(result.message).toContain('180');
      }
    }
  });

  it('keeps the PDF operation, source page and policy limit from the wire in every locale', () => {
    const stages = {
      pdf_import_failed: 'errors.pdfImportFailed',
      archive_failed: 'errors.archiveFailedWithCause',
      impose_failed: 'errors.imposeFailed',
    } as const;
    for (const [code, stage] of Object.entries(stages)) {
      const detail = parseErrorDetail({ reason: 'pdf_page_tree_limit', limit: 83 });
      expectLocalized(new QuireError('unrecognized rust detail', code, detail), (t) =>
        t(stage, { cause: t('errors.pdfPageTreeLimit', { limit: 83 }) }),
      );
    }
    for (const [page, mib] of [[1, 7], [123, 32]]) {
      const detail = parseErrorDetail({ reason: 'pdf_page_content_limit', page, limit: mib * MIB });
      const err = new QuireError('unrecognized rust detail', 'impose_failed', detail);
      expectLocalized(err, (t) =>
        t('errors.imposeFailed', { cause: t('errors.pdfPageContentLimit', { page, mib }) }),
      );
    }
    for (const page of [0, -1, 1.5, '5', NaN]) {
      expect(parseErrorDetail({ page }).page).toBeUndefined();
    }
  });

  it('localizes PDF, typesetting, and imposition stage failures by reason', () => {
    expectLocalized(new QuireError('x', 'pdf_import_failed', { reason: 'pdf_invalid' }), (t) =>
      t('errors.pdfInvalid'),
    );
    expectLocalized(new QuireError('x', 'pdf_import_failed', { reason: 'pdf_encrypted' }), (t) =>
      t('errors.pdfEncrypted'),
    );
    expectLocalized(new QuireError('x', 'impose_failed', { reason: 'pdf_empty' }), (t) =>
      t('errors.pdfEmpty'),
    );
    expectLocalized(new QuireError('x', 'pdf_import_failed', { reason: 'pdf_too_large' }), (t) =>
      t('errors.pdfImportFailed', { cause: t('errors.pdfCauseTooLarge') }),
    );
    expectLocalized(new QuireError('x', 'typeset_failed', { reason: 'no_fonts' }), (t) =>
      t('errors.typesetFailed', { cause: t('errors.typesetCauseNoFonts') }),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'invalid_impose_option' }), (t) =>
      t('errors.imposeFailed', { cause: t('errors.imposeCauseInvalidOption') }),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'would_empty_book' }), (t) =>
      t('errors.wouldEmptyBook', { dialog: t('structure.explicitTitle') }),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'signature_index_min' }), (t) =>
      t('errors.signatureIndexMin'),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'invalid_color' }), (t) =>
      t('errors.invalidColor'),
    );
  });

  it('localizes image and illustration rejections with the typed size limit', () => {
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'invalid_image' }), (t) =>
      t('errors.invalidImage'),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'no_illustrations' }), (t) =>
      t('errors.noIllustrations'),
    );
    expectLocalized(new QuireError('x', 'invalid_input', { reason: 'missing_asset' }), (t) =>
      t('errors.assetNotFound'),
    );
    expectLocalized(
      new QuireError('x', 'invalid_input', { reason: 'image_pixel_limit', limit: 42_000_000 }),
      (t) => t('errors.imagePixelLimit', { max: 42 }),
    );
    expectLocalized(
      new QuireError('x', 'invalid_input', { reason: 'image_too_large', limit: 64 * MIB }),
      (t) => t('errors.imageTooLarge', { size: formatByteLimit(64 * MIB, t) }),
    );
  });

  it('localizes transport size limits in KB or MB without leaking the byte count', () => {
    const cases: Array<[number, string, Record<string, string>]> = [
      [262_144, '256', { en: '256 KB', fr: '256 Ko' }],
      [134_217_728, '128', { en: '128 MB', fr: '128 Mo' }],
      [1_572_864, (1.5).toLocaleString(), {}],
    ];
    for (const [limit, amount, units] of cases) {
      const err = new QuireError(`request body exceeds ${limit} byte limit`, 'payload_too_large', {
        limit,
      });
      for (const { code, tr } of ALL) {
        const res = humanizeError(err, tr.t);
        expect(res.localized, code).toBe(true);
        expect(res.message, code).toContain(amount);
        if (units[code]) {
          expect(res.message, code).toBe(tr.t('errors.requestTooLarge', { size: units[code] }));
        }
        expect(res.message, code).not.toContain(String(limit));
      }
    }
    expectLocalized(new QuireError('x', 'payload_too_large'), (t) => t('errors.payloadTooLarge'));
    expectLocalized(new QuireError('x', 'project_archive_full', { limit: 256 * MIB }), (t) =>
      t('errors.projectArchiveFull', { size: formatByteLimit(256 * MIB, t) }),
    );
  });

  it('offers the split actions for an oversize volume from its typed details', () => {
    const oversize = {
      volume_id: 2,
      words: 610_000,
      estimated_pages: 2_100,
      max_words: 450_000,
      max_pages: 1_500,
    };
    const err = new QuireError('completely reworded engine message', 'volume_too_large', { oversize });
    const resEn = humanizeError(err, en.t);
    expect(resEn.kind).toBe('oversize');
    expect(resEn.oversize).toEqual(oversize);
    expect(resEn.message).toContain('Book 2');
    expect(resEn.message).toContain('2,100');
    expect(resEn.message).toContain('1,500');
    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(err, tr.t);
      expect(res.kind).toBe('oversize');
      expect(res.message, code).not.toBe(resEn.message);
      expectCleanTranslated(code, res.message);
    }
  });

  it('names the volume a lookup failed on from the typed volume id', () => {
    expectLocalized(new QuireError('x', 'volume_not_found', { volume_id: 4 }), (t) =>
      t('errors.volumeNotFound', { id: 4 }),
    );
    expectLocalized(new QuireError('x', 'empty_volume', { volume_id: 2 }), (t) =>
      t('errors.emptyVolume', { id: 2 }),
    );
  });

  it('maps codes that need no detail even when the core prose changes completely', () => {
    const cases: Array<[string, MessageKey]> = [
      ['no_project', 'errors.noProject'],
      ['unsupported_for_pdf', 'errors.epubOnly'],
      ['nothing_to_undo', 'errors.nothingToUndo'],
      ['nothing_to_redo', 'errors.nothingToRedo'],
      ['node_not_found', 'errors.nodeNotFound'],
      ['asset_not_found', 'errors.assetNotFound'],
      ['bookshelf_changed', 'errors.bookshelfChanged'],
      ['local_asset_library_changed', 'errors.localAssetLibraryChanged'],
      ['asset_library_changed', 'errors.assetLibraryChanged'],
      ['font_library_changed', 'errors.assetLibraryChanged'],
      ['stale_preview', 'errors.stalePreview'],
      ['plain_newline_unsupported', 'errors.plainNewlineUnsupported'],
      ['forbidden', 'errors.requestBlocked'],
      ['session_expired', 'errors.sessionExpired'],
      ['session_limit', 'errors.serverBusy'],
      ['server_busy', 'errors.tooManyConnections'],
      ['request_timeout', 'errors.requestTimeout'],
      ['wasm_panic', 'errors.engineCrashed'],
      ['wasm_oom', 'errors.outOfMemory'],
      ['invalid_response', 'errors.invalidResponse'],
      ['network_error', 'errors.serverUnreachable'],
      ['io_error', 'errors.storageAccess'],
      ['file_read_failed', 'errors.fileReadFailed'],
    ];
    for (const [code, key] of cases) {
      expectLocalized(new QuireError('reworded core prose', code), (t) => t(key));
    }
    for (const code of ['pdf_import_failed', 'typeset_failed', 'impose_failed'] as const) {
      const key = ({
        pdf_import_failed: 'errors.pdfImportFailed',
        typeset_failed: 'errors.typesetFailed',
        impose_failed: 'errors.imposeFailed',
      } as const)[code];
      expectLocalized(new QuireError('reworded', code), (t) =>
        t(key, { cause: t('errors.causeInEngineMessage') }),
      );
      expect(humanizeError(new QuireError('reworded', code), en.t).rawIsCause).toBe(true);
    }
  });

  it('keeps an untyped message as a sentence and never pattern-matches its prose', () => {
    const res = humanizeError(new Error('volume 3 has no chapters to preview'), pt.t);
    expect(res.localized).toBe(false);
    expect(res.message).toBe('Volume 3 has no chapters to preview.');
    expect(humanizeError('', en.t).message).toBe(en.t('errors.unknown'));
  });


  it.each(ALL)('locates print warnings once per source page in $code', ({ tr }) => {
    const hidden: StructuredWarning = {
      code: 'creep_clips_page', message: 'raw', informational: false, page: 17,
      detail: { kind: 'creep_clips_page', hidden_signatures: [1], loss_mm: 12 },
    };
    const text = formatStructuredWarning(hidden, tr);
    expect(formatStructuredWarningAtPage(hidden, tr)).toBe(`${tr.t('canvas.pageNum', { page: 17 })} · ${text}`);
    expect(formatStructuredWarningAtPage({ ...hidden, page: null }, tr)).toBe(text);
    for (const detail of [
      { kind: 'source_pdf_form_appearance', page: 17, count: 1 },
      { kind: 'source_pdf_unflattened_annotations', page: 17, count: 1 },
      { kind: 'source_pdf_recovered_streams', page: 17, count: 1 },
      { kind: 'source_pdf_undecodable_streams', page: 17, count: 1 },
      { kind: 'source_pdf_unknown_filter', page: 17 },
    ] as const) {
      const warning: StructuredWarning = {
        code: 'general', message: 'raw', informational: false, page: 17, detail,
      };
      expect(formatStructuredWarningAtPage(warning, tr).match(/17/g)).toHaveLength(1);
    }
  });

  it.each(ALL)('keeps small fold losses visible in $code', ({ tr }) => {
    for (const loss_mm of [0.0004, 0.001, 0.11, 0.5]) {
      const text = formatStructuredWarning({
        code: 'creep_clips_page', message: '',
        detail: { kind: 'creep_clips_page', loss_mm, hidden_signatures: [] },
      }, tr);
      expect(text).toContain(tr.formatNumber(loss_mm, 4));
    }
  });

  it('keeps just-under-limit margins visibly distinct from the warning threshold', () => {
    for (const { tr } of ALL) {
      const warn = (outer_mm: number) => formatStructuredWarning({
        code: 'outer_margins_narrow', message: '',
        detail: { kind: 'outer_margins_narrow', outer_mm, top_mm: 5, bottom_mm: 8, min_mm: 5 },
      }, tr);
      expect(warn(4.96)).toContain(tr.formatNumber(4.96, 2));
      expect(warn(4.99999)).toContain('<' + tr.formatNumber(5, 1, 1));
    }
  });

  it('names the clipped side in every placement warning, in every locale', () => {
    const sides = ['front', 'back', 'both'] as const;
    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      for (const detail of [
        (side: ClipSide): WarningDetail =>
          ({ kind: 'back_page_clipped', side, horizontal: true, vertical: false, hidden_signatures: [], fields: [], ink_unknown: false }),
        (side: ClipSide): WarningDetail =>
          ({ kind: 'back_page_clipped', side, horizontal: false, vertical: true, hidden_signatures: [1], fields: [], ink_unknown: false }),
        (side: ClipSide): WarningDetail =>
          ({ kind: 'back_marks_clipped', side, fold: true, trim: false, sewing: false, spine_bounds: false, collation: false, fields: [] }),
      ]) {
        const texts = sides.map((side) => formatStructuredWarning({
          code: detail(side).kind as 'back_page_clipped' | 'back_marks_clipped', message: '', detail: detail(side),
        }, tr));
        sides.forEach((side, i) => expect(texts[i], `${code} ${side}`).toContain(tr.t(`warn.clipSide.${side}`)));
        expect(new Set(texts).size, code).toBe(3);
      }
    }
  });

  it('tells the binder to move the fields the core names toward 0, in every locale', () => {
    // Image shift ΔX 3 with Back ΔX 2 moves the back by -1 mm: only Image shift ΔX shrinks that clip.
    const fields: ImpositionShiftField[] = ['print_offset_x_mm'];
    const details: WarningDetail[] = [
      { kind: 'back_page_clipped', side: 'back', horizontal: true, vertical: false, hidden_signatures: [], fields, ink_unknown: false },
      { kind: 'back_page_clipped', side: 'back', horizontal: true, vertical: false, hidden_signatures: [1], fields, ink_unknown: false },
      {
        kind: 'back_marks_clipped', side: 'back', fold: true, trim: false, sewing: false,
        spine_bounds: false, collation: false, fields,
      },
    ];
    for (const { code, tr } of ALL) {
      for (const detail of details) {
        const text = formatStructuredWarning({ code: detail.kind as 'back_page_clipped', message: '', detail }, tr);
        expect(text, code).toContain(tr.t('impose.printOffsetX'));
        expect(text, code).not.toContain(tr.t('impose.offsetX'));
      }
    }
    const both: WarningDetail = {
      kind: 'back_page_clipped', side: 'both', horizontal: true, vertical: true, hidden_signatures: [],
      fields: ['print_offset_y_mm', 'back_offset_x_mm'], ink_unknown: false,
    };
    const text = formatStructuredWarning({ code: 'back_page_clipped', message: '', detail: both }, en);
    expect(text).toContain('Image shift ΔY');
    expect(text).toContain('Back ΔX');
  });

  it('keeps the axis advice for a shift clip report that names no fields', () => {
    // Reports from before the core named the fields carry no list at all.
    const detail = {
      kind: 'back_page_clipped', side: 'back', horizontal: true, vertical: false, hidden_signatures: [],
    } as unknown as WarningDetail;
    const text = formatStructuredWarning({ code: 'back_page_clipped', message: '', detail }, en);
    expect(text).toMatch(/Reduce .*ΔX\.$/);
  });

  it('names every kind of clipped mark, front-only ones included, in every locale', () => {
    for (const { code, tr } of ALL) {
      const text = formatStructuredWarning({
        code: 'back_marks_clipped', message: '',
        detail: {
          kind: 'back_marks_clipped', side: 'front', fold: false, trim: false, sewing: false,
          spine_bounds: true, collation: true, fields: ['print_offset_y_mm'],
        },
      }, tr);
      expect(text, code).toContain(tr.t('impose.spineTicks'));
      expect(text, code).toContain(tr.t('impose.collationMarks'));
    }
  });

  it('localizes every WarningDetail kind via formatStructuredWarning across all 5 locales', () => {
    const details: WarningDetail[] = [
      { kind: 'fallback_fonts_not_embedded' },
      { kind: 'trim_marks_suppressed' },
      { kind: 'mixed_size_marks_suppressed', trim: true, spine: true },
      { kind: 'mixed_size_marks_suppressed', trim: true, spine: false },
      { kind: 'mixed_size_marks_suppressed', trim: false, spine: true },
      { kind: 'sewing_marks_suppressed' },
      { kind: 'sewing_tape_ignored' },
      { kind: 'page_sides_swapped' },
      { kind: 'creep_limited', required_mm: 17.2, applied_mm: 15 },
      { kind: 'creep_clips_page', loss_mm: 3, hidden_signatures: [] },
      { kind: 'creep_clips_page', loss_mm: 12, hidden_signatures: [1] },
      { kind: 'back_page_clipped', side: 'back', horizontal: true, vertical: false, hidden_signatures: [1], fields: ['back_offset_x_mm'], ink_unknown: false },
      { kind: 'back_page_clipped', side: 'back', horizontal: true, vertical: true, hidden_signatures: [], fields: ['back_offset_x_mm', 'back_offset_y_mm'], ink_unknown: false },
      { kind: 'back_marks_clipped', side: 'back', fold: true, trim: false, sewing: true, spine_bounds: false, collation: false, fields: ['back_offset_y_mm'] },
      { kind: 'back_page_clipped', side: 'front', horizontal: false, vertical: true, hidden_signatures: [], fields: ['print_offset_y_mm'], ink_unknown: false },
      { kind: 'back_page_clipped', side: 'both', horizontal: true, vertical: false, hidden_signatures: [2], fields: ['print_offset_x_mm'], ink_unknown: false },
      { kind: 'back_marks_clipped', side: 'front', fold: false, trim: true, sewing: false, spine_bounds: false, collation: false, fields: ['print_offset_x_mm'] },
      { kind: 'back_marks_clipped', side: 'both', fold: true, trim: true, sewing: false, spine_bounds: false, collation: false, fields: ['print_offset_y_mm'] },
      { kind: 'spine_bounds_suppressed', head: true, tail: false },
      { kind: 'spine_bounds_suppressed', head: false, tail: true },
      { kind: 'spine_bounds_suppressed', head: true, tail: true },
      { kind: 'pages_scaled_down', page_w_mm: 210, page_h_mm: 297, cell_w_mm: 148.5, cell_h_mm: 210, format: 'folio', scale_percent: 70.7 },
      { kind: 'pages_scaled_down', page_w_mm: 210, page_h_mm: 297, cell_w_mm: 148.5, cell_h_mm: 210, format: 'quarto', scale_percent: null },
      { kind: 'printed_gutter_narrow', inner_mm: 7, spine_mm: 9, recommended_mm: 8,
        signature_margins: [{ signature: 2, page: 5, inner_mm: 7, uses_outer: false }] },
      { kind: 'inner_gutter_narrow', inner_mm: 12, spine_mm: 24, recommended_mm: 18 },
      { kind: 'outer_margins_narrow', outer_mm: 6, top_mm: 10, bottom_mm: 10, min_mm: 8 },
      { kind: 'missing_glyphs', distinct_count: 1, samples: 'U+4E2D (中)' },
      { kind: 'missing_glyphs', distinct_count: 3, samples: 'U+4E2D (中)' },
      { kind: 'missing_glyphs', distinct_count: 2, samples: '' },
      { kind: 'fallback_font_used', family: 'Noto Serif SC', sample: '真' },
      { kind: 'font_fallback', requested_font: 'EB Garamond', loaded_fonts: 'Libertinus Serif' },
      { kind: 'body_font_no_coverage', font_family: 'Custom Latin' },
      { kind: 'chapter_heading_font_fallback', requested_font: 'Cinzel' },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 1, samples: "'★' (U+2605)" },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 3, samples: "'★' (U+2605)" },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 2, samples: '' },
      { kind: 'drop_cap_font_fallback', requested_font: 'Unifraktur' },
      { kind: 'monospace_font_fallback', requested_font: 'Fira Mono' },
      { kind: 'monospace_font_missing_glyphs', font_family: 'Fira Mono', count: 1, samples: "'中' (U+4E2D)" },
      { kind: 'monospace_font_missing_glyphs', font_family: 'Fira Mono', count: 2, samples: '' },
      { kind: 'monospace_font_not_fixed_pitch', font_family: 'Georgia' },
      { kind: 'drop_cap_skipped', node_id: 2, asset_id: 'init-a' },
      { kind: 'drop_cap_cursive_skipped' },
      { kind: 'preformatted_without_monospace_font' },
      { kind: 'preformatted_lines_exceed_measure', count: 1, widest_mm: 120.5, measure_mm: 112.0 },
      { kind: 'preformatted_lines_exceed_measure', count: 4, widest_mm: 132.4, measure_mm: 112.0 },
      { kind: 'running_head_truncated', count: 1, sample: 'A Very Long Chapter Heading' },
      { kind: 'running_head_truncated', count: 3, sample: 'A Very Long Chapter Heading' },
      { kind: 'drawn_small_caps', font_family: 'Liberation Serif' },
      { kind: 'chapter_title_exceeds_sink', count: 1, sample_title: 'Long Chapter Title', title_height_mm: 24.5, sink_mm: 14.0 },
      { kind: 'chapter_title_exceeds_sink', count: 2, sample_title: 'Long Chapter Title', title_height_mm: 28.0, sink_mm: 14.0 },
      { kind: 'heading_ornament_not_faded', role: 'chapter_heading_ornament', asset_id: 'fleuron.svg' },
      { kind: 'heading_ornament_not_faded', role: 'title_page_ornament', asset_id: 'fleuron.svg' },
      { kind: 'heading_ornament_not_faded', role: 'divider_ornament', asset_id: 'fleuron.svg' },
      { kind: 'heading_ornament_not_faded', role: 'end_page_ornament', asset_id: 'fleuron.svg' },
      { kind: 'preset_unknown_enum_value', field: 'layout.chapter_heading_style', value: 'ornate_v2' },
      { kind: 'verse_paragraphs_set', count: 3 },
      { kind: 'export_markdown_preformatted_flattened', count: 2 },
      { kind: 'export_markdown_alignment_dropped', count: 214 },
      { kind: 'export_markdown_list_numbering_dropped', count: 1 },
      { kind: 'export_markdown_table_header_added', count: 2 },
      { kind: 'font_missing_style_face', font_family: 'Custom Serif', italic: false },
      { kind: 'font_missing_style_face', font_family: 'Custom Serif', italic: true },
      { kind: 'unreadable_layout_asset', role: 'title_page', asset_id: 'cover.png' },
      { kind: 'unreadable_layout_asset', role: 'chapter_heading_ornament', asset_id: 'ch-orn.png' },
      { kind: 'unreadable_layout_asset', role: 'title_page_ornament', asset_id: 'title-orn.png' },
      { kind: 'unreadable_layout_asset', role: 'divider_ornament', asset_id: 'div-orn.png' },
      { kind: 'unreadable_layout_asset', role: 'end_page_ornament', asset_id: 'end-orn.png' },
      { kind: 'unreadable_layout_asset', role: 'drop_cap', asset_id: 'init-a.png', letter: 'A' },
      { kind: 'creep_excessive', creep_mm: 4.2, margin_inner_mm: 6.0 },
      { kind: 'caliper_preview_only', caliper_mm: 0.6, min_mm: 0.04, max_mm: 0.4 },
      { kind: 'page_range_selection', selected_pages: 7, total_pages: 13, reordered: false, only_blank: false },
      { kind: 'page_range_selection', selected_pages: 13, total_pages: 13, reordered: true, only_blank: false },
      { kind: 'page_range_selection', selected_pages: 2, total_pages: 13, reordered: true, only_blank: true },
      { kind: 'page_range_duplicates', duplicate_count: 1, sample_pages: [3] },
      { kind: 'page_range_duplicates', duplicate_count: 2, sample_pages: [3, 4] },
      { kind: 'page_range_duplicates', duplicate_count: 2, sample_pages: [] },
      { kind: 'page_range_invalid', reason: 'out_of_bounds', limit: 16 },
      { kind: 'page_range_invalid', reason: 'too_many_pages', limit: 2000 },
      { kind: 'page_range_invalid', reason: 'invalid' },
      { kind: 'page_range_invalid', reason: 'empty' },
      { kind: 'custom_signatures_short', requested_sheets: 1, needed_sheets: 5 },
      { kind: 'empty_signature_pass', signature: 1, backs_only: false },
      { kind: 'empty_signature_pass', signature: 2, backs_only: true },
      { kind: 'empty_signature_pass', signature: 1, additional_signatures: [3, 5, 7, 9], backs_only: true },
      { kind: 'blank_signature_selection', signatures: [2] },
      { kind: 'blank_signature_selection', signatures: [2, 4] },
      { kind: 'uniform_signature_padding', extra_sheets: 1, extra_blank_pages: 4 },
      { kind: 'uniform_signature_padding', extra_sheets: 3, extra_blank_pages: 24 },
      { kind: 'custom_signatures_short', requested_sheets: 3, needed_sheets: 5 },
      { kind: 'custom_signatures_extra', requested_sheets: 6, extra_sheets: 1, extra_blank_pages: 4, needed_sheets: 5 },
      { kind: 'custom_signatures_extra', requested_sheets: 6, extra_sheets: 2, extra_blank_pages: 8, needed_sheets: 4 },
      { kind: 'sheet_orientation_mismatch', format: 'quarto', sheet_w_mm: 297, sheet_h_mm: 210, page_w_mm: 105, page_h_mm: 148 },
      { kind: 'spine_thick', spine_mm: 48.2, limit_mm: 45, is_pdf: false },
      { kind: 'spine_thick', spine_mm: 48.2, limit_mm: 45, is_pdf: true },
      { kind: 'printed_spine_thick', spine_mm: 48.2, limit_mm: 45, is_pdf: false },
      { kind: 'collation_marks_dense', signatures: 36, threshold: 30 },
      { kind: 'collation_marks_obscured', signatures: [6] },
      { kind: 'collation_marks_obscured', signatures: [5, 7, 12, 15, 29] },
      { kind: 'vertical_writing_fallback', right_bound: false },
      { kind: 'vertical_writing_fallback', right_bound: true },
      { kind: 'static_index_pages', node_id: 9, title: 'Index' },
      { kind: 'chapter_leading_limited', node_id: 4, requested_pt: 9.998, effective_pt: 10 },
      { kind: 'text_outside_trim', sample: 'Chapter 1', signatures: [1, 4] },
      { kind: 'chapter_folio_overlap', sample: 'Edition', signatures: [] },
      { kind: 'added_page_text_overflow', added_page_id: 'p1', page_kind: 'credits', sample: 'Printed', signatures: [2] },
      { kind: 'line_overflow', page: 12, overflow_mm: 2.3, clipped: false, side: 'right', snippet: 'superlongtoken' },
      { kind: 'line_overflow', page: 14, overflow_mm: 4.5, clipped: true, side: 'left', snippet: 'anotherlongtoken' },
      { kind: 'line_overflow_summary', additional_pages: 1 },
      { kind: 'line_overflow_summary', additional_pages: 4 },
      { kind: 'source_pdf_damaged' },
      { kind: 'source_pdf_damaged', missing_pages: 1 },
      { kind: 'source_pdf_damaged', missing_pages: 2 },
      { kind: 'source_pdf_damaged', page: 5 },
      { kind: 'source_pdf_form_appearance', page: 3, count: 1 },
      { kind: 'source_pdf_form_appearance', page: 3, count: 2 },
      { kind: 'source_pdf_unflattened_annotations', page: 3, count: 1 },
      { kind: 'source_pdf_unflattened_annotations', page: 3, count: 2 },
      { kind: 'source_pdf_unknown_filter', page: 4 },
      { kind: 'source_pdf_recovered_streams', page: 4, count: 2 },
      { kind: 'source_pdf_undecodable_streams', page: 4, count: 1 },
      { kind: 'source_pdf_undecodable_streams', page: 4, count: 3 },
      { kind: 'mixed_page_sizes', min_w_mm: 140, max_w_mm: 210, min_h_mm: 200, max_h_mm: 297 },
      { kind: 'dropped_content', detail: 'nested table' },
      { kind: 'epub_drm_detected' },
      { kind: 'archive_duplicate_entry', entry: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_legacy_encoding', path: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_duplicate_spine_item', idref: 'ch1' },
      { kind: 'epub_missing_spine_file', path: 'OEBPS/missing.xhtml' },
      { kind: 'epub_unknown_spine_idref', idref: 'ghost-cover' },
      { kind: 'epub_language_mismatch', opf_lang: 'en', xhtml_lang: 'fr' },
      { kind: 'epub_rtl_direction_conflict' },
      { kind: 'epub_structure_policy_ignored' },
      { kind: 'epub_structure_policy_without_toc' },
      { kind: 'html_structure_policy_ignored' },
      { kind: 'epub_navigation_lists_skipped' },
      { kind: 'epub_title_truncated', original_len: 1200, max_len: 500 },
      { kind: 'epub_unrecognized_direction', value: 'btt' },
      { kind: 'epub_unrecognized_writing_mode', value: 'sideways-lr' },
      { kind: 'epub_malformed_data_image', path: 'OEBPS/ch1.xhtml' },
      { kind: 'import_text_hidden_by_unclosed_tag', path: 'OEBPS/ch1.xhtml', element: 'script', words: 1 },
      { kind: 'import_text_hidden_by_unclosed_tag', path: 'OEBPS/ch1.xhtml', element: 'style', words: 2400 },
      { kind: 'import_remote_image_omitted', path: 'OEBPS/ch1.xhtml', url: 'https://example.test/a.png' },
      { kind: 'import_missing_image', path: 'OEBPS/ch1.xhtml', image_path: 'images/fig1.png' },
      { kind: 'markdown_local_image_omitted', path: './images/plate.png' },
      { kind: 'markdown_links_stripped', count: 1 },
      { kind: 'markdown_links_stripped', count: 4 },
      { kind: 'markdown_nested_lists_flattened', count: 1 },
      { kind: 'markdown_nested_lists_flattened', count: 3 },
      { kind: 'markdown_code_blocks_flattened', count: 1 },
      { kind: 'markdown_code_blocks_flattened', count: 2 },
      { kind: 'import_inline_images_moved', count: 1 },
      { kind: 'import_inline_images_moved', count: 2 },
      { kind: 'import_notes_inferred', count: 1 },
      { kind: 'import_notes_inferred', count: 2 },
      { kind: 'import_emptied_notes_removed', count: 1 },
      { kind: 'import_emptied_notes_removed', count: 2 },
      { kind: 'import_rich_notes_kept', count: 1 },
      { kind: 'import_rich_notes_kept', count: 2 },
      { kind: 'import_preformatted_blocks_flattened', count: 1 },
      { kind: 'import_preformatted_blocks_flattened', count: 2 },
      { kind: 'markdown_strikethrough_flattened', count: 1 },
      { kind: 'markdown_strikethrough_flattened', count: 5 },
      { kind: 'markdown_unresolved_footnote', label: 'note-1' },
      { kind: 'docx_unresolved_note', endnote: false, id: '7' },
      { kind: 'docx_unresolved_note', endnote: false },
      { kind: 'docx_unresolved_note', endnote: true, id: '7' },
      { kind: 'docx_unresolved_note', endnote: true },
      { kind: 'markdown_malformed_frontmatter' },
      { kind: 'import_no_headings_single_chapter', format: 'plain_text' },
      { kind: 'import_policy_levels_missing', format: 'markdown', policy: 'h2_chapters', present_levels: [1] },
      { kind: 'import_policy_levels_missing', format: 'plain_text', policy: 'h1_parts_h2_chapters', present_levels: [1, 3] },
      { kind: 'import_policy_levels_missing', format: 'epub', policy: 'h2_chapters', present_levels: [1] },
      { kind: 'import_policy_levels_missing', format: 'epub', policy: 'h1_parts_h2_chapters', present_levels: [2, 3] },
      { kind: 'import_no_headings_single_chapter', format: 'markdown' },
      {
        kind: 'import_structure_summary',
        format: 'markdown',
        split_rule: 'markdown_parts_and_chapters',
        part_count: 2,
        chapter_count: 5,
      },
      {
        kind: 'import_structure_summary',
        format: 'markdown',
        split_rule: 'markdown_h1_chapters',
        part_count: 0,
        chapter_count: 3,
      },
      {
        kind: 'import_structure_summary',
        format: 'markdown',
        split_rule: 'markdown_h2_chapters',
        part_count: 0,
        chapter_count: 1,
      },
      {
        kind: 'import_structure_summary',
        format: 'plain_text',
        split_rule: 'plain_text_hash_headings',
        part_count: 0,
        chapter_count: 2,
      },
      {
        kind: 'import_structure_summary',
        format: 'plain_text',
        split_rule: 'single_chapter',
        part_count: 0,
        chapter_count: 1,
      },
      {
        kind: 'import_structure_summary',
        format: 'html',
        split_rule: 'html_headings',
        part_count: 0,
        chapter_count: 4,
      },
      {
        kind: 'import_structure_summary',
        format: 'epub',
        split_rule: 'epub_toc_parts_and_chapters',
        part_count: 2,
        chapter_count: 30,
      },
      {
        kind: 'import_structure_summary',
        format: 'epub',
        split_rule: 'epub_toc_chapters',
        part_count: 0,
        chapter_count: 24,
      },
      {
        kind: 'import_structure_summary',
        format: 'epub',
        split_rule: 'epub_spine_files',
        part_count: 0,
        chapter_count: 3,
      },
      { kind: 'import_untitled_headings', untitled_chapters: 1, untitled_parts: 0 },
      { kind: 'import_untitled_headings', untitled_chapters: 4, untitled_parts: 0 },
      { kind: 'import_untitled_headings', untitled_chapters: 0, untitled_parts: 1 },
      { kind: 'import_untitled_headings', untitled_chapters: 0, untitled_parts: 2 },
      { kind: 'import_untitled_headings', untitled_chapters: 3, untitled_parts: 1 },
      { kind: 'import_title_paragraph_removed', title: 'Because I could not stop for Death' },
      { kind: 'archive_newer_version', found: '2027.06.01', supported: '2026.12.19' },
      { kind: 'epub_remote_spine_item_omitted', idref: 'remote1', url: 'https://example.test/ch.xhtml' },
      { kind: 'epub_complex_css_budget_reached', path: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_css_rule_limit_reached', path: 'OEBPS/style.css' },
      { kind: 'epub_warnings_omitted', count: 1 },
      { kind: 'epub_warnings_omitted', count: 12 },
      { kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 1 },
      { kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 1, text_rtl: true, page_rtl: false },
      { kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 1, text_rtl: false, page_rtl: true },
      { kind: 'book_rtl_text_direction_mismatch', lang: 'ar' },
      { kind: 'body_script_direction_mismatch', rtl_text: true, rtl_letters: 400, ltr_letters: 12 },
      { kind: 'body_script_direction_mismatch', rtl_text: false, rtl_letters: 10, ltr_letters: 500 },
      { kind: 'text_page_direction_mismatch', rtl_text: true },
      { kind: 'text_page_direction_mismatch', rtl_text: false },
      { kind: 'book_cjk_default_ltr', lang: 'ja' },
      { kind: 'plate_caption_long', asset_id: 'fig1.png' },
      { kind: 'unreadable_image', asset_id: 'fig2.png', chapter_title: 'Chapter 1' },
      { kind: 'svg_ignores_raster_settings', asset_id: 'map.svg' },
      { kind: 'unassigned_chapters', count: 1 },
      { kind: 'unassigned_chapters', count: 2 },
      { kind: 'nudge_same_page_skipped', before_count: 1, after_count: 1 },
      { kind: 'nudge_same_page_skipped', before_count: 3, after_count: 3 },
      {
        kind: 'split_container_exceeded',
        container_title: 'Part I',
        estimated_pages: 480,
        target_pages: 300,
        volume_count: 2,
      },
      { kind: 'split_added_pages_changed', removed: 1, added: 0 },
      { kind: 'split_added_pages_changed', removed: 0, added: 1 },
      { kind: 'split_added_pages_changed', removed: 3, added: 2 },
      { kind: 'book_print_selection_reset', volume_id: 1, page_range: true, custom_signatures: false },
      { kind: 'book_print_selection_reset', volume_id: 2, page_range: false, custom_signatures: true },
      { kind: 'book_print_selection_reset', volume_id: 3, page_range: true, custom_signatures: true },
      { kind: 'page_number_start_reset', volume_id: 1, chapter_title: 'Chapter II' },
      { kind: 'page_number_anchor_removed', volume_id: 1, chapter_title: 'Part II' },
      { kind: 'docx_export_page_number_parity', first: 240 },
      {
        kind: 'split_volume_overshoot',
        volume_id: 2,
        estimated_pages: 440,
        target_pages: 300,
      },
      {
        kind: 'split_compile_limit_exceeded',
        volume_id: 1,
        estimated_pages: 1800,
        words: 520000,
        max_pages: 1500,
        max_words: 450000,
      },
      { kind: 'edit_fallback_plain' },
      { kind: 'edit_lost_ruby', count: 2 },
      { kind: 'edit_lost_footnotes', count: 1 },
      { kind: 'edit_lost_formatting', count: 3 },
      { kind: 'edit_caption_masked', asset_id: "author's-map.png" },
      { kind: 'edit_caption_hidden', asset_id: "author's-map.png" },
    ];

    for (const detail of details) {
      const warn: StructuredWarning = {
        code: 'general',
        message: 'unlocalized english fallback prose',
        informational: false,
        detail,
      };
      const enText = formatStructuredWarning(warn, en);
      expect(enText, detail.kind).not.toBe(warn.message);
      expect(enText, detail.kind).not.toContain('—');
      expect(enText, detail.kind).not.toMatch(/\(s\)|\(en\)|\(n\)/);
      for (const { code, tr } of NON_ENGLISH) {
        const localized = formatStructuredWarning(warn, tr);
        expect(localized, `${code}:${detail.kind}`).not.toBe(enText);
        expect(localized, `${code}:${detail.kind}`).not.toBe(warn.message);
        expect(localized, `${code}:${detail.kind}`).not.toContain('—');
        expect(localized, `${code}:${detail.kind}`).not.toMatch(/\(s\)|\(en\)|\(n\)/);
        expectCleanTranslated(code, localized);
      }
    }

    // Locale-formatted decimals, collapsed single parenthetical, and percent spacing match Intl rules.
    const scaledWarn: StructuredWarning = {
      code: 'pages_scaled_down',
      message: 'fallback',
      informational: false,
      detail: {
        kind: 'pages_scaled_down',
        page_w_mm: 210,
        page_h_mm: 297,
        cell_w_mm: 148.5,
        cell_h_mm: 210,
        format: 'folio',
        scale_percent: 70.7,
      },
    };
    expect(formatStructuredWarning(scaledWarn, en)).toContain('Folio (2-up, 148.5×210.0 mm)');
    expect(formatStructuredWarning(scaledWarn, en)).toContain('70.7%');
    expect(formatStructuredWarning(scaledWarn, de)).toContain('70,7%');
    expect(formatStructuredWarning(scaledWarn, de)).toContain('148,5×210,0 mm');
    expect(formatStructuredWarning(scaledWarn, fr)).toContain('70,7\u00a0%');
    expect(formatStructuredWarning(scaledWarn, pt)).toContain('70,7%');
    if (scaledWarn.detail?.kind !== 'pages_scaled_down') throw new Error('Missing scale');
    const tiny = { ...scaledWarn, detail: { ...scaledWarn.detail, scale_percent: 0.00004 } };
    expect(formatStructuredWarning(tiny, en)).toContain('<0.1%');
    expect(formatStructuredWarning(tiny, de)).toContain('<0,1%');

    // Page numbers stay ungrouped (never "Page 1,234").
    expect(
      formatStructuredWarning(
        {
          code: 'line_overflow',
          message: '',
          detail: {
            kind: 'line_overflow',
            page: 1234,
            overflow_mm: 2.3,
            clipped: false,
            side: 'right',
            snippet: 'token',
          },
        },
        en,
      ),
    ).toContain('Page 1234:');

    // Transient server_busy storage/memory errors route to tooManyConnections instead of open-books cap.
    expect(
      humanizeError(
        new QuireError('server busy: temporary upload storage budget is full', 'server_busy'),
        en.t,
      ).message,
    ).toBe(en.t('errors.tooManyConnections'));

    // Singular vs plural differentiation on key counted warnings.
    expect(
      formatStructuredWarning(
        { code: 'missing_glyphs', message: '', detail: { kind: 'missing_glyphs', distinct_count: 1, samples: 'U+4E2D' } },
        en,
      ),
    ).toContain('1 distinct character');
    expect(
      formatStructuredWarning(
        { code: 'missing_glyphs', message: '', detail: { kind: 'missing_glyphs', distinct_count: 3, samples: 'U+4E2D' } },
        en,
      ),
    ).toContain('3 distinct characters');
  });

  it('identifies private-use fallback samples even when the UI font cannot draw them', () => {
    const family = 'Fallback';
    for (const [sample, display] of [
      ['真 ب 𝄞', '真 ب 𝄞'],
      ['\uE000', 'U+E000'],
      ['\uF8FF\u{F0000}\u{10FFFD}', 'U+F8FF U+F0000 U+10FFFD'],
      ['真 \u{FFFFD} 𝄞', '真 U+FFFFD 𝄞'],
    ]) {
      for (const { tr } of ALL) {
        const detail: WarningDetail = { kind: 'fallback_font_used', family, sample };
        expect(formatStructuredWarning({ code: 'general', message: '', detail }, tr))
          .toBe(tr.t('warn.fallbackFontUsed', { font: family, sample: display }));
      }
    }
  });

  it('takes informational from the core flag, never from the detail kind', () => {
    const summary: WarningDetail = {
      kind: 'import_structure_summary',
      format: 'epub',
      split_rule: 'epub_toc_chapters',
      part_count: 0,
      chapter_count: 3,
    };
    for (const informational of [true, false]) {
      for (const detail of [summary, { kind: 'epub_drm_detected' } as const, null]) {
        const warn: StructuredWarning = { code: 'general', message: 'm', informational, detail };
        expect(isInformationalWarning(warn)).toBe(informational);
      }
    }
    // Plain strings without a typed list stand for warnings the core did not classify.
    expect(toStructuredList(undefined, ['a', 'b']).map(isInformationalWarning)).toEqual([
      false,
      false,
    ]);
  });

  it('counts a report\'s warnings without its informational notes', () => {
    const w = (informational: boolean) => ({ informational });
    for (const notes of [0, 1, 3]) {
      for (const warnings of [0, 1, 3]) {
        const structured = [
          ...Array.from({ length: notes }, () => w(true)),
          ...Array.from({ length: warnings }, () => w(false)),
        ];
        const plain = structured.map(() => 'message');
        expect(countReportWarnings({ warnings: plain, structured_warnings: structured })).toBe(
          warnings,
        );
      }
    }
    // A report with only plain messages counts each one.
    expect(countReportWarnings({ warnings: ['a', 'b'], structured_warnings: [] })).toBe(2);
  });

  it('names untitled chapters, parts, or both with plural counts and no raw engine prose', () => {
    const untitled = (chapters: number, parts: number) =>
      formatStructuredWarning(
        {
          code: 'general',
          message: 'kept untitled (numbered at display and typeset time)',
          detail: {
            kind: 'import_untitled_headings',
            untitled_chapters: chapters,
            untitled_parts: parts,
          },
        },
        en,
      );
    expect(untitled(1, 0)).toBe(
      '1 chapter had an empty heading and shows a numbered label until you rename it.',
    );
    expect(untitled(3, 0)).toMatch(/^3 chapters had empty headings/);
    expect(untitled(0, 1)).toMatch(/^1 part had an empty heading/);
    expect(untitled(0, 2)).toMatch(/^2 parts had empty headings/);
    expect(untitled(5, 1)).toBe(
      '1 part and 5 chapters had empty headings and show numbered labels until you rename them.',
    );
    for (const { code, tr } of NON_ENGLISH) {
      const both = formatStructuredWarning(
        {
          code: 'general',
          message: '',
          detail: { kind: 'import_untitled_headings', untitled_chapters: 2, untitled_parts: 2 },
        },
        tr,
      );
      expect(both, code).toContain(tr.tp('warn.importPartsCount', 2, { count: '2' }));
      expect(both, code).toContain(tr.tp('warn.importChaptersCount', 2, { count: '2' }));
    }
  });
});

describe('refusals that name the setting short of room', () => {
  const MARGINS: RoomShortfall = {
    kind: 'margins', fields: ['margin_inner_mm', 'margin_outer_mm', 'trim_width_mm'], axis: 'horizontal',
    margins_mm: [37, 37], trim_mm: 90, min_trim_mm: 94, fit_margins_mm: [35, 35],
  };
  const SHEET_MARGIN: RoomShortfall = {
    kind: 'sheet_margin', fields: ['sheet_margin_mm'], value_mm: 120, max_mm: 104.5,
    sheet_width_mm: 210, sheet_height_mm: 297,
  };
  const FIT_PAGE: RoomShortfall = {
    kind: 'fit_page', fields: ['format'], room_width_mm: 52.5, room_height_mm: 74.25, floor_mm: 94,
    format: 'sextodecimo', sheet_width_mm: 210, sheet_height_mm: 297,
  };
  /** The core's typed refusal, as the client parses it off the wire. */
  const refused = (room: RoomShortfall) =>
    new QuireError('raw core text', 'invalid_input', parseErrorDetail({ reason: 'invalid_settings', room }));

  it('keeps the room through the wire parser and drops a shape it does not know', () => {
    for (const room of [MARGINS, SHEET_MARGIN, FIT_PAGE]) {
      expect(parseErrorDetail({ room }).room).toEqual(room);
    }
    expect(parseErrorDetail({ room: { kind: 'margins', margins_mm: [1] } }).room).toBeUndefined();
    expect(parseErrorDetail({ room: { kind: 'tea' } }).room).toBeUndefined();
  });

  it('names the margins and the page they leave no text on', () => {
    expect(humanizeError(refused(MARGINS), en.t).message).toBe(
      'Margins (37 + 37 mm) leave no room for text on a 90 mm page.',
    );
    expectLocalized(refused(MARGINS), (t) => t('errors.roomMargins', { a: '37', b: '37', trim: '90' }));
  });

  it('names the outer sheet margin and the most that fits', () => {
    expect(humanizeError(refused(SHEET_MARGIN), en.t).message).toBe(
      'Outer sheet margin 120 mm leaves no room for pages. Up to 104.5 mm fits.',
    );
    expectLocalized(refused(SHEET_MARGIN), (t) => t('errors.roomSheetMargin', { value: '120', max: '104.5' }));
  });

  it('names the fold, the paper and the pages they give', () => {
    const en16 = humanizeError(refused(FIT_PAGE), en.t).message;
    expect(en16).toContain(' on A4 gives pages 52.5 × 74.25 mm. Pages need at least 94 mm');
    for (const { code, tr } of ALL) {
      const text = humanizeError(refused(FIT_PAGE), tr.t).message;
      expect(text, code).not.toMatch(/[{}]/);
      expect(text, code).toContain('52.5');
      expect(text, code).toContain('94');
      if (code !== 'en') expect(text, code).not.toBe(en16);
    }
  });

  it('offers only the margins that fit, on the refused axis', () => {
    expect(fitMarginsPatch(refused(MARGINS).detail)).toEqual({ margin_inner_mm: 35, margin_outer_mm: 35 });
    expect(fitMarginsPatch(refused({ ...MARGINS, axis: 'vertical', fit_margins_mm: [30, 32] }).detail))
      .toEqual({ margin_top_mm: 30, margin_bottom_mm: 32 });
    expect(fitMarginsPatch(refused(SHEET_MARGIN).detail)).toBeNull();
    expect(fitMarginsPatch(refused(FIT_PAGE).detail)).toBeNull();
  });
});

describe('fold fit warnings', () => {
  const warn = (detail: WarningDetail) =>
    ({ code: detail.kind, message: 'raw core text', detail }) as StructuredWarning;
  const NARROW = warn({ kind: 'narrow_text_column', measure_em: 9.4, min_em: 15, font_size_pt: 11, letters: 19 });
  const HELD = warn({ kind: 'margins_held_for_text', horizontal: true, vertical: false, text_mm: 20 });
  const TURNED = warn({ kind: 'calibration_sheet_turned', calibrated_portrait: false });
  const UNCHECKED = warn({ kind: 'printer_not_checked' });

  it('reads in English with the numbers the core worked out', () => {
    expect(formatStructuredWarning(NARROW, en)).toBe(
      'Narrow column: about 19 letters a line at 11 pt. Lines this short leave wide gaps between words.',
    );
    expect(formatStructuredWarning(HELD, en)).toBe('Side margins narrowed to keep 20 mm of text on this page.');
    expect(formatStructuredWarning(warn({ kind: 'margins_held_for_text', horizontal: false, vertical: true, text_mm: 20 }), en))
      .toBe('Top and bottom margins narrowed to keep 20 mm of text on this page.');
    expect(formatStructuredWarning(TURNED, en)).toMatch(/^Printer check: .*landscape.* portrait now/);
    expect(formatStructuredWarning(warn({ kind: 'calibration_sheet_turned', calibrated_portrait: true }), en))
      .toMatch(/^Printer check: .*portrait.* landscape now/);
    expect(formatStructuredWarning(UNCHECKED, en)).toMatch(/^Printer not checked: /);
  });

  it('reads in every locale with no placeholder left and no English', () => {
    for (const w of [NARROW, HELD, TURNED, UNCHECKED]) {
      const english = formatStructuredWarning(w, en);
      for (const { code, tr } of NON_ENGLISH) {
        const text = formatStructuredWarning(w, tr);
        expect(text, `${code}:${w.code}`).not.toMatch(/[{}]/);
        expect(text, `${code}:${w.code}`).not.toBe(english);
        expectCleanTranslated(code, text);
      }
    }
  });
});

describe('formatSmartTypographyToast', () => {
  it('uses natural singular/plural bookbinding prose across all locales', () => {
    expect(formatSmartTypographyToast(3, 0, en)).toBe('Smart typography updated 3 paragraphs');
    expect(formatSmartTypographyToast(1, 0, en)).toBe('Smart typography updated 1 paragraph');
    expect(formatSmartTypographyToast(0, 2, en)).toBe('Smart typography updated 2 headings');
    expect(formatSmartTypographyToast(3, 1, en)).toBe(
      'Smart typography updated 3 paragraphs and 1 heading',
    );
    expect(formatSmartTypographyToast(0, 0, en)).toBe('Smart typography found no changes');

    expect(formatSmartTypographyToast(3, 0, pt)).toBe(
      'A tipografia inteligente atualizou 3 parágrafos',
    );
    expect(formatSmartTypographyToast(1, 0, pt)).toBe(
      'A tipografia inteligente atualizou 1 parágrafo',
    );
    expect(formatSmartTypographyToast(0, 2, pt)).toBe(
      'A tipografia inteligente atualizou 2 títulos',
    );
    expect(formatSmartTypographyToast(3, 1, pt)).toBe(
      'A tipografia inteligente atualizou 3 parágrafos e 1 título',
    );
    expect(formatSmartTypographyToast(0, 0, pt)).toBe(
      'A tipografia inteligente não encontrou alterações',
    );

    expect(formatSmartTypographyToast(3, 1, es)).toBe(
      'Tipografía inteligente actualizó 3 párrafos y 1 título',
    );
    expect(formatSmartTypographyToast(3, 1, fr)).toBe(
      'Typographie fine\u00a0: 3 paragraphes et 1 titre mis à jour',
    );
    expect(formatSmartTypographyToast(3, 1, de)).toBe(
      'Feintypografie aktualisierte 3 Absätze und 1 Überschrift',
    );
  });

  it('localizes typed canonical inline markup validation errors across all 5 locales', () => {
    const samples: MarkupErrorDetail[] = [
      { kind: 'unsupported_alias', tag: '<strong>', canonical: '<b>...</b>' },
      { kind: 'unsupported_tag', tag: '<WASM>' },
      { kind: 'tag_attributes', tag: '<b class="x">' },
      { kind: 'mismatched_close', found: '</i>', expected: '</b>' },
      { kind: 'closing_br' },
      { kind: 'unexpected_close', tag: '</b>' },
      { kind: 'self_closing', tag: '<b/>' },
      { kind: 'unclosed_tag', tag: '<b>', expected: '</b>' },
      { kind: 'nested_footnote' },
      { kind: 'empty_tag', tag: '<fn>' },
      { kind: 'nested_in_plain_tag', tag: '<rt>' },
      { kind: 'rt_outside_ruby' },
      { kind: 'ruby_format' },
      { kind: 'unescaped_lt' },
      { kind: 'malformed_close', tag: '</b x>' },
      { kind: 'invalid_entity', entity: '&bogus;' },
      { kind: 'nesting_too_deep', max: 16 },
      { kind: 'too_large' },
      { kind: 'nul_byte' },
    ];
    for (const detail of samples) {
      const enText = humanizeMarkupError(detail, en.t);
      expect(enText).not.toContain('at byte');
      for (const { code, tr } of NON_ENGLISH) {
        const localized = humanizeMarkupError(detail, tr.t);
        expect(localized, `${code} must translate "${detail.kind}"`).not.toBe(enText);
        expect(localized, `${code} must not leak raw byte offset`).not.toContain('at byte');
      }
      expectLocalized(
        new QuireError('invalid markup', 'invalid_input', {
          reason: 'invalid_inline_markup',
          markup: detail,
        }),
        (t) => humanizeMarkupError(detail, t),
      );
    }
    expectLocalized(
      new QuireError('invalid markup', 'invalid_input', { reason: 'invalid_inline_markup' }),
      (t) => t('errors.markupInvalid'),
    );
    expectLocalized(
      new QuireError('too many table cells', 'volume_too_large', {
        oversize: {
          volume_id: 1,
          words: 1200,
          estimated_pages: 50,
          max_words: 450_000,
          max_pages: 1_500,
          table_cells: 42_000,
          max_table_cells: 40_000,
        },
      }),
      (t) =>
        t('errors.oversizeTables', {
          id: 1,
          cells: (42_000).toLocaleString(),
          maxCells: (40_000).toLocaleString(),
        }),
    );
    expectLocalized(
      new QuireError('signature_index out of range', 'invalid_input', {
        range: { field: 'signature_index', min: 1, max: 6, got: 9 },
      }),
      (t) =>
        t('errors.valueBetween', {
          field: t('errors.field.signatureIndex'),
          min: '1',
          max: '6',
        }),
    );
  });

  it('shows the measured code sample when present and accepts older reports without it', () => {
    const detail = {
      kind: 'preformatted_lines_exceed_measure', count: 3, widest_mm: 142.5, measure_mm: 120,
    } as const;
    const warn = { code: 'general', message: 'Wide code', detail } as const;
    const sample = 'const color = "{value}";';
    for (const { code, tr } of ALL) {
      const before = formatStructuredWarning(warn, tr);
      const current = formatStructuredWarning({ ...warn, detail: { ...detail, sample } }, tr);
      expect(current, code).toContain(before);
      expect(current, code).toContain(sample);
      expect(before, code).not.toMatch(/undefined|null|\{sample\}/);
      expect(current, code).not.toContain('will wrap');
    }
  });

  it('names the image of a masked or hidden caption edit warning', () => {
    for (const kind of ['edit_caption_masked', 'edit_caption_hidden'] as const) {
      const warn: StructuredWarning = {
        code: 'general',
        message: 'edited source caption is masked',
        informational: false,
        detail: { kind, asset_id: "author's-map.png" },
      };
      for (const { code, tr } of ALL) {
        const out = formatStructuredWarning(warn, tr);
        expect(out, code).toContain("author's-map.png");
        expect(out, code).not.toContain('caption_override');
      }
    }
  });

  it('formats system_font_not_embedded structured warnings across all 5 locales', () => {
    for (const reason of ['restricted_license', 'too_large'] as const) {
      const sw = {
        code: 'general' as const,
        message: 'fallback raw message',
        detail: {
          kind: 'system_font_not_embedded' as const,
          family: 'Proprietary Serif',
          reason,
        },
      };
      const enOut = formatStructuredWarning(sw, en);
      expect(enOut).toContain('Proprietary Serif');
      expect(enOut).not.toContain('fallback raw message');
      for (const { code, tr } of NON_ENGLISH) {
        const loc = formatStructuredWarning(sw, tr);
        expect(loc, `${code} (${reason})`).toContain('Proprietary Serif');
        expect(loc, `${code} (${reason})`).not.toBe(enOut);
        expectCleanTranslated(code, loc);
      }
    }
  });

  it('localizes structured stale_preview errors cleanly across all 5 locales', () => {
    const err = new QuireError(
      'preview is out of date (expected state version 3, current state version 5)',
      'stale_preview',
    );
    const enRes = humanizeError(err, en.t);
    expect(enRes.localized).toBe(true);
    expect(enRes.message).toBe(en.t('errors.stalePreview'));
    expect(enRes.message).not.toContain('—');
    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(err, tr.t);
      expect(res.localized, `${code} stale_preview`).toBe(true);
      expect(res.message).toBe(tr.t('errors.stalePreview'));
      expect(res.message).not.toBe(enRes.message);
      expect(res.message).not.toContain('—');
      expectCleanTranslated(code, res.message);
    }
  });

  it('localizes plain_newline_unsupported, project_archive_full, and added_page artwork warnings across all 5 locales', () => {
    const nlErr = new QuireError(
      "plain text edits cannot contain line breaks; use format 'markup' with '<br/>' for an explicit line break",
      'plain_newline_unsupported',
    );
    const nlEn = humanizeError(nlErr, en.t);
    expect(nlEn.localized).toBe(true);
    expect(nlEn.message).toBe(en.t('errors.plainNewlineUnsupported'));

    const fullErr = new QuireError(
      'adding or replacing artwork would exceed the 256 MiB maximum project size; resize or compress the image first',
      'project_archive_full',
      { limit: 256 * MIB },
    );
    const fullEn = humanizeError(fullErr, en.t);
    expect(fullEn.localized).toBe(true);
    expect(fullEn.message).toBe(en.t('errors.projectArchiveFull', { size: '256 MB' }));

    const addedWarn: StructuredWarning = {
      code: 'general',
      message: 'unreadable added page artwork',
      informational: false,
      detail: {
        kind: 'unreadable_layout_asset',
        role: 'added_page',
        asset_id: 'dedication-art',
        letter: null,
      },
    };
    const warnEn = formatStructuredWarning(addedWarn, en);
    expect(warnEn).toContain(en.t('images.roleAddedPage'));

    for (const { code, tr } of NON_ENGLISH) {
      const nlLoc = humanizeError(nlErr, tr.t);
      expect(nlLoc.localized, `${code} plain_newline_unsupported`).toBe(true);
      expect(nlLoc.message).toBe(tr.t('errors.plainNewlineUnsupported'));
      expect(nlLoc.message).not.toBe(nlEn.message);
      expect(nlLoc.message).not.toContain('—');
      expectCleanTranslated(code, nlLoc.message);

      const fullLoc = humanizeError(fullErr, tr.t);
      expect(fullLoc.localized, `${code} projectArchiveFull`).toBe(true);
      expect(fullLoc.message).toBe(
        tr.t('errors.projectArchiveFull', { size: tr.t('common.sizeMb', { size: '256' }) }),
      );
      expect(fullLoc.message).not.toBe(fullEn.message);
      expect(fullLoc.message).not.toContain('—');
      expectCleanTranslated(code, fullLoc.message);

      const warnLoc = formatStructuredWarning(addedWarn, tr);
      expect(warnLoc, `${code} added_page role`).toContain(tr.t('images.roleAddedPage'));
      expect(warnLoc).not.toBe(warnEn);
      expectCleanTranslated(code, warnLoc);
    }
  });

  it('points every headingless import to Split Chapters, never to source edits, and notes table truncation across all 5 locales', () => {
    const noHeadings = (format: 'html' | 'docx' | 'markdown' | 'plain_text') => ({
      code: 'general' as const,
      message: 'raw',
      detail: { kind: 'import_no_headings_single_chapter' as const, format },
    });
    const tableTruncated = {
      code: 'dropped_content' as const,
      message: 'raw',
      detail: {
        kind: 'markdown_complex_table_truncated' as const,
        original_columns: 1000,
        max_columns: 64,
      },
    };
    for (const { code, tr } of ALL) {
      for (const format of ['html', 'docx', 'markdown', 'plain_text'] as const) {
        const msg = formatStructuredWarning(noHeadings(format), tr);
        expect(msg, `${code}:${format}`).toContain(tr.t('chapterSplit.title'));
        expect(msg, `${code}:${format}`).not.toMatch(/#|<h\d/);
        expect(msg, `${code}:${format}`).not.toContain('—');
        if (code !== 'en') expectCleanTranslated(code, msg);
      }

      const tblMsg = formatStructuredWarning(tableTruncated, tr);
      expect(tblMsg, `${code}:table`).toContain('64');
      expect(tblMsg, `${code}:table`).not.toContain('—');
      if (code !== 'en') expectCleanTranslated(code, tblMsg);
    }
  });

  it('localizes DOCX warnings, combine source_file attribution, and undo budget notice across all 5 locales without em-dashes', () => {
    const sampleWarnings = [
      {
        code: 'dropped_content' as const,
        message: 'raw',
        source_file: '01-draft.docx',
        detail: {
          kind: 'docx_track_changes_resolved' as const,
          insertions: 3,
          deletions: 2,
        },
      },
      {
        code: 'dropped_content' as const,
        message: 'raw',
        detail: { kind: 'docx_macros_ignored' as const },
      },
      {
        code: 'dropped_content' as const,
        message: 'raw',
        detail: { kind: 'docx_unsupported_media' as const, formats: 'EMF', count: 2 },
      },
      {
        code: 'general' as const,
        message: 'raw',
        detail: {
          kind: 'combine_language_mismatch' as const,
          primary_lang: 'en',
          other_lang: 'fr',
        },
      },
      {
        code: 'general' as const,
        message: 'raw',
        detail: { kind: 'combine_direction_mismatch' as const },
      },
      {
        code: 'general' as const,
        message: 'raw',
        detail: { kind: 'undo_budget_exceeded' as const },
      },
      {
        code: 'general' as const,
        message: 'raw',
        detail: {
          kind: 'import_structure_summary' as const,
          format: 'docx' as const,
          split_rule: 'docx_parts_and_chapters' as const,
          part_count: 2,
          chapter_count: 4,
        },
      },
    ];

    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      for (const warn of sampleWarnings) {
        const msg = formatStructuredWarning(warn, tr);
        expect(msg, `${code}:${warn.detail.kind}`).not.toContain('—');
        expect(msg, `${code}:${warn.detail.kind}`).not.toContain('–');
        if (warn.source_file) {
          expect(msg, `${code}:source_file`).toContain('01-draft.docx');
        }
        if (code !== 'en') {
          expectCleanTranslated(code, msg);
        }
      }

    }
  });
});

describe('formatByteSize', () => {
  // Reads a formatted English size back into bytes at its shown precision.
  const shownBytes = (label: string) => {
    const [, value, unit] = /^([\d,.]+) (KB|MB)$/.exec(label)!;
    return Number(value!.replace(/,/g, '')) * (unit === 'MB' ? 1024 * 1024 : 1024);
  };

  it('reads zero only for no bytes and never shrinks as bytes grow', () => {
    const sizes = [0, 1, 511, 512, 1023, 1024, 1536, 600_000, 1024 * 1024 - 1, 1024 * 1024, 7_340_032, 300 * 1024 * 1024];
    let previous = -1;
    for (const bytes of sizes) {
      const label = formatByteSize(bytes, en.t, en.formatNumber);
      const shown = shownBytes(label);
      expect(shown === 0, `${bytes} B as ${label}`).toBe(bytes === 0);
      expect(shown, `${bytes} B as ${label}`).toBeGreaterThanOrEqual(previous);
      previous = shown;
    }
  });
});
