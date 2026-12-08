import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { formatSmartTypographyToast } from '@/state/store/editorSlice';
import {
  formatByteLimit,
  formatStructuredWarning,
  humanizeError,
  humanizeMarkupError,
  humanizeWarningText,
  QuireError,
} from './humanizeError';
import type { StructuredWarning, WarningDetail } from './types';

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

describe('humanizeError', () => {
  const archiveCases = [
    {
      name: 'duplicate node_id (prefixed)',
      raw: 'project archive failed: invalid project data: duplicate node_id 7 in work tree',
      enCause: 'duplicate or invalid chapter or book references',
      ptCause: 'referências duplicadas ou inválidas',
    },
    {
      name: 'unknown node_id (prefixed)',
      raw: 'project archive failed: invalid project data: unknown node_id 42 in chapter_overrides',
      enCause: 'duplicate or invalid chapter or book references',
      ptCause: 'referências duplicadas ou inválidas',
    },
    {
      name: 'trim width out of range (prefixed)',
      raw: 'project archive failed: invalid project data: trim_width_mm must be between 50 and 500 mm (got 10)',
      enCause: 'page layout or imposition settings are out of range',
      ptCause: 'configurações de página ou imposição estão fora dos limites',
    },
    {
      name: 'missing project.json',
      raw: 'project archive failed: missing project.json in archive',
      enCause: 'missing its project.json manifest',
      ptCause: 'Falta o manifesto project.json',
    },
    {
      name: 'corrupt ZIP',
      raw: 'project archive failed: zip archive error: invalid Zip archive: Could not find central directory end',
      enCause: 'not a valid ZIP file',
      ptCause: 'não é um ZIP válido',
    },
    {
      name: 'unsupported version',
      raw: "project archive failed: invalid project data: unsupported or invalid project archive version '2099.01.01'",
      enCause: 'format version is not supported',
      ptCause: 'não é compatível',
    },
    {
      name: 'missing asset',
      raw: 'project archive failed: missing asset entry in archive',
      enCause: 'embedded images, fonts, or PDF files are missing',
      ptCause: 'Faltam uma ou mais imagens, fontes ou arquivos PDF',
    },
    {
      name: 'size limit exceeded',
      raw: 'project archive failed: archive exceeds decompressed size limit (268435456 bytes)',
      enCause: 'exceeds the maximum allowed size',
      ptCause: 'ultrapassa o tamanho máximo permitido',
    },
    {
      name: 'corrupt embedded source.pdf',
      raw: "project archive failed: invalid project data: invalid embedded PDF: file 'Book' is not a valid PDF document",
      enCause: 'embedded PDF is damaged or unreadable',
      ptCause: 'PDF embutido está danificado ou ilegível',
    },
  ];

  for (const tc of archiveCases) {
    it(`frames .quire archive error cleanly across all locales: ${tc.name}`, () => {
      const resEn = humanizeError(tc.raw, en.t);
      expect(resEn.raw).toBe(tc.raw);
      expect(resEn.localized).toBe(true);
      expect(resEn.message).toContain("Couldn't open this .quire file.");
      expect(resEn.message).toContain(tc.enCause);

      for (const { code, tr } of NON_ENGLISH) {
        const res = humanizeError(tc.raw, tr.t);
        expect(res.raw).toBe(tc.raw);
        expect(res.localized).toBe(true);
        expect(res.message).toContain(tr.t('errors.archiveFailed'));
        expect(res.message).not.toBe(resEn.message);
        expectCleanTranslated(code, res.message);
      }

      const resPt = humanizeError(tc.raw, pt.t);
      expect(resPt.message).toContain(tc.ptCause);
    });
  }

  it('translates standalone live-edit validation errors with full subject, field, and range without .quire framing', () => {
    const structEn = humanizeError('duplicate node_id 7 in member_ids', en.t);
    expect(structEn.localized).toBe(true);
    expect(structEn.message).toBe(
      'The book structure contains duplicate or invalid chapter or book references.',
    );
    expect(structEn.message).not.toContain('.quire');

    const trimEn = humanizeError('trim_width_mm must be between 50 and 500 mm (got 10)', en.t);
    expect(trimEn.localized).toBe(true);
    expect(trimEn.message).toBe('Trim width must be between 50 and 500 mm.');

    const targetEn = humanizeError('target_pages must be between 24 and 1200', en.t);
    expect(targetEn.message).toBe('Target pages per book must be between 24 and 1200.');

    const marginEn = humanizeError('horizontal margins exceed trim_width_mm', en.t);
    expect(marginEn.message).toBe('One or more layout or imposition settings are out of range.');
    expect(marginEn.message).not.toContain('Its ');

    const mcpTrimEn = humanizeError(
      "invalid argument 'patch.trim_width_mm': must be between 50 and 500 (got 1e308)",
      en.t,
    );
    expect(mcpTrimEn.localized).toBe(true);
    expect(mcpTrimEn.message).toBe('Trim width must be between 50 and 500.');

    for (const { code, tr } of NON_ENGLISH) {
      const struct = humanizeError('duplicate node_id 7 in member_ids', tr.t);
      expect(struct.localized).toBe(true);
      expect(struct.message).toBe(tr.t('errors.invalidStructure'));
      expect(struct.message).not.toContain('.quire');
      expectCleanTranslated(code, struct.message);

      const trim = humanizeError('trim_width_mm must be between 50 and 500 mm (got 10)', tr.t);
      expect(trim.localized).toBe(true);
      expect(trim.message).toBe(
        tr.t('errors.valueBetween', { field: tr.t('errors.field.trimWidth'), min: '50', max: '500 mm' }),
      );
      expect(trim.message).not.toContain('.quire');
      expectCleanTranslated(code, trim.message);

      const mcpTrim = humanizeError(
        "invalid argument 'patch.trim_width_mm': must be between 50 and 500 (got 1e308)",
        tr.t,
      );
      expect(mcpTrim.localized).toBe(true);
      expect(mcpTrim.message).toBe(
        tr.t('errors.valueBetween', { field: tr.t('errors.field.trimWidth'), min: '50', max: '500' }),
      );
      expectCleanTranslated(code, mcpTrim.message);

      const title = humanizeError('volume title must be between 1 and 300 characters', tr.t);
      expect(title.message).toBe(
        tr.t('errors.valueBetween', {
          field: tr.t('errors.field.volumeTitle'),
          min: '1',
          max: `300 ${tr.t('errors.field.characters')}`,
        }),
      );
      expectCleanTranslated(code, title.message);

      const imgWidth = humanizeError('image width_percent must be between 5 and 100', tr.t);
      expect(imgWidth.message).toBe(
        tr.t('errors.valueBetween', { field: tr.t('images.widthPercent'), min: '5', max: '100' }),
      );
      expectCleanTranslated(code, imgWidth.message);

      const margin = humanizeError('horizontal margins exceed trim_width_mm', tr.t);
      expect(margin.message).toBe(tr.t('errors.invalidSettings'));
      expectCleanTranslated(code, margin.message);
    }

    expect(humanizeError('trim_width_mm must be between 50 and 500 mm (got 10)', pt.t).message).toBe(
      'Largura do formato deve ficar entre 50 e 500 mm.',
    );
    expect(
      humanizeError("invalid argument 'patch.trim_width_mm': must be between 50 and 500 (got 1e308)", pt.t).message,
    ).toBe('Largura do formato deve ficar entre 50 e 500.');
  });

  it('translates corrupt EPUB tails without leaking raw Rust parser errors across all locales', () => {
    const cases = [
      {
        raw: "file 'corrupt.epub' is named .epub but is not a valid ZIP/EPUB archive",
        enMust: 'not a valid ZIP/EPUB archive',
        ptMust: 'não é um ZIP/EPUB válido',
      },
      {
        raw: 'source import failed: corrupt or unreadable container: invalid Zip archive: Could not find central directory end',
        enMust: 'not a valid ZIP/EPUB archive',
        ptMust: 'não é um ZIP/EPUB válido',
      },
      {
        raw: 'source import failed: xml/html parse error: OEBPS/ch1.xhtml: roxmltree unexpected token at 4:12',
        enMust: 'XML or HTML files is malformed',
        ptMust: 'arquivos XML ou HTML internos está malformado',
      },
      {
        raw: 'source import failed: invalid document structure: EPUB spine contains no readable XHTML chapters',
        enMust: 'no readable chapters',
        ptMust: 'não contém capítulos legíveis',
      },
      {
        raw: 'source import failed: invalid document structure: EPUB exceeds import content limit (maximum 300000 paragraphs/blocks); split the source EPUB into smaller files first',
        enMust: 'too many paragraphs, words, or chapters to import as one file',
        ptMust: 'parágrafos, palavras ou capítulos demais para importar em um único arquivo',
      },
      {
        raw: 'source import failed: invalid document structure: EPUB exceeds import content limit (maximum 16 MiB of table of contents data); simplify or split the source EPUB first',
        enMust: 'too many paragraphs, words, or chapters to import as one file',
        ptMust: 'parágrafos, palavras ou capítulos demais para importar em um único arquivo',
      },
      {
        raw: 'source import failed: invalid document structure: EPUB exceeds import content limit (maximum 32 MiB of internal path resolution); simplify or split the source EPUB first',
        enMust: 'too many paragraphs, words, or chapters to import as one file',
        ptMust: 'parágrafos, palavras ou capítulos demais para importar em um único arquivo',
      },
      {
        raw: 'source import failed: invalid archive: OEBPS/ch1.xhtml: entry exceeds decompressed size limit (0 bytes)',
        enMust: 'exceeds the maximum archive size limit',
        ptMust: 'ultrapassa o limite máximo de tamanho',
      },
      {
        raw: 'source import failed: invalid document structure: unrecognized rust detail tail',
        enMust: 'Choose Details to inspect the error.',
        ptMust: 'Abra Detalhes para inspecionar o erro.',
      },
    ];

    for (const tc of cases) {
      const resEn = humanizeError(tc.raw, en.t);
      expect(resEn.message).toContain("Couldn't read this manuscript.");
      expect(resEn.message).toContain(tc.enMust);
      expect(resEn.raw).toBe(tc.raw);

      for (const { code, tr } of NON_ENGLISH) {
        const res = humanizeError(tc.raw, tr.t);
        expect(res.localized).toBe(true);
        expect(res.raw).toBe(tc.raw);
        expect(res.message).not.toBe(resEn.message);
        expectCleanTranslated(code, res.message);
      }

      const resPt = humanizeError(tc.raw, pt.t);
      expect(resPt.message).toContain('Não foi possível ler este manuscrito.');
      expect(resPt.message).toContain(tc.ptMust);
    }
  });

  it('translates PDF import structure errors cleanly across all locales', () => {
    const raw = 'PDF import failed: invalid PDF structure: page missing MediaBox';
    const resEn = humanizeError(raw, en.t);
    expect(resEn.message).toContain("Couldn't read this PDF.");
    expect(resEn.message).not.toContain('MediaBox');

    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(raw, tr.t);
      expect(res.message).toBe(tr.t('errors.pdfInvalid'));
      expectCleanTranslated(code, res.message);
    }
  });

  it('translates .quire-sent-to-source-import error cleanly across all locales', () => {
    const raw =
      "file 'backup.quire' is named .quire (project archive) and cannot be imported as a source book; open it with load_project_archive";
    const resEn = humanizeError(raw, en.t);
    expect(resEn.localized).toBe(true);
    expect(resEn.message).toContain('Open .quire');
    expect(resEn.message).not.toContain('load_project_archive');

    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(raw, tr.t);
      expect(res.localized).toBe(true);
      expect(res.message).toContain(tr.t('file.openArchive'));
      expect(res.message).not.toContain('load_project_archive');
      expectCleanTranslated(code, res.message);
    }
  });

  it('translates Native HTTP 503 session cap without leaking DELETE /mcp', () => {
    const raw =
      'HTTP 503: maximum active MCP sessions with loaded projects reached (8); close an unused session with DELETE /mcp or retry later';

    const resEn = humanizeError(raw, en.t);
    expect(resEn.localized).toBe(true);
    expect(resEn.message).toBe(
      'Quire already has the maximum number of open books running. Close an unused window or tab and try again.',
    );
    expect(resEn.message).not.toContain('DELETE /mcp');
    expect(resEn.message).not.toContain('MCP');

    const connEn = humanizeError('HTTP 503: Too many concurrent connections', en.t);
    expect(connEn.message).toBe(
      'Quire is handling too many requests right now. Wait a moment and try again.',
    );
    expect(connEn.message).not.toContain('open books');

    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(raw, tr.t);
      expect(res.localized).toBe(true);
      expect(res.message).toBe(tr.t('errors.serverBusy'));
      expectCleanTranslated(code, res.message);

      const conn = humanizeError('HTTP 503: Too many concurrent connections', tr.t);
      expect(conn.localized).toBe(true);
      expect(conn.message).toBe(tr.t('errors.tooManyConnections'));
      expectCleanTranslated(code, conn.message);

      const noImg = humanizeError('book contains no illustrations to export', tr.t);
      expect(noImg.localized).toBe(true);
      expect(noImg.message).toBe(tr.t('errors.noIllustrations'));
      expectCleanTranslated(code, noImg.message);

      const missingAsset = humanizeError("asset 'OEBPS/fig-1.png' not found", tr.t);
      expect(missingAsset.localized).toBe(true);
      expect(missingAsset.message).toBe(tr.t('errors.assetNotFound'));
      expectCleanTranslated(code, missingAsset.message);

      const badImg = humanizeError('failed to decode raster image: corrupt header', tr.t);
      expect(badImg.localized).toBe(true);
      expect(badImg.message).toBe(tr.t('errors.invalidImage'));
      expectCleanTranslated(code, badImg.message);

      const hugeImg = humanizeError(
        'image file exceeds maximum size of 67108864 bytes',
        tr.t,
      );
      expect(hugeImg.localized).toBe(true);
      expect(hugeImg.message).toBe(
        tr.t('errors.imageTooLarge', { size: formatByteLimit(67108864, tr.t) }),
      );
      expectCleanTranslated(code, hugeImg.message);

      const badSvg = humanizeError(
        'invalid SVG image: failed to parse SVG (width, height, or viewbox is invalid)',
        tr.t,
      );
      expect(badSvg.localized).toBe(true);
      expect(badSvg.message).toBe(tr.t('errors.invalidImage'));
      expectCleanTranslated(code, badSvg.message);
    }
  });

  it('localizes field names in humanizeWarningText across all locales', () => {
    for (const { code, tr } of NON_ENGLISH) {
      const out = humanizeWarningText('margin_inner_mm and width_percent', tr.t);
      expect(out, code).toContain(tr.t('inspector.actInnerMargin'));
      expect(out, code).toContain(tr.t('images.widthPercent'));
      expect(out, code).not.toContain('Inner margin');
      expect(out, code).not.toContain('Width %');
    }
  });

  it('localizes masked source-caption edit warnings across all 5 locales', () => {
    const raw =
      "edited source caption is currently masked by an active caption_override on image 'author's-map.png'; update or clear caption_override to display this change";
    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      const out = humanizeWarningText(raw, tr.t);
      expect(out, code).toBe(tr.t('warn.editMaskedCaption', { id: "author's-map.png" }));
      expect(out, code).toContain("author's-map.png");
      expect(out, code).not.toContain('caption_override');
      if (code !== 'en') expectCleanTranslated(code, out);
    }
  });

  it('localizes the effective creep named by creep_excessive', () => {
    for (const { code, tr } of NON_ENGLISH) {
      const out = humanizeWarningText(
        'creep (4.20 mm) approaches or exceeds margin_inner_mm (6.0 mm)',
        tr.t,
      );
      expect(out.startsWith(tr.t('impose.creep')), code).toBe(true);
    }
  });

  it('localizes 500-char image caption length errors cleanly across all locales', () => {
    const samples = [
      'caption_override exceeds maximum length of 500 characters (got 600)',
      "caption_override on image 'fig-1.png' exceeds maximum length of 500 characters (got 600)",
      'Caption_override exceeds maximum length of 500 characters (got 600)',
      'image caption exceeds maximum length of 500 characters (got 600)',
      "image caption on image 'fig-1.png' exceeds maximum length of 500 characters (got 600)",
      'caption exceeds maximum length of 500 characters (got 600)',
      "invalid argument 'patch.caption_override': exceeds maximum length of 500 characters (got 600)",
    ];
    for (const raw of samples) {
      const resEn = humanizeError(raw, en.t);
      expect(resEn.localized).toBe(true);
      expect(resEn.message).toBe('Image caption cannot exceed 500 characters (600 entered).');
      expect(resEn.message).not.toContain('caption_override');

      const resPt = humanizeError(raw, pt.t);
      expect(resPt.localized).toBe(true);
      expect(resPt.message).toBe('A legenda da imagem não pode exceder 500 caracteres (600 digitados).');

      for (const { code, tr } of NON_ENGLISH) {
        const res = humanizeError(raw, tr.t);
        expect(res.localized, code).toBe(true);
        expect(res.message, code).toBe(tr.t('err.captionTooLong', { max: '500', got: '600' }));
        expect(res.message, code).not.toContain('caption_override');
        expect(res.message, code).not.toContain('exceeds maximum length');
        expectCleanTranslated(code, res.message);
      }
    }
  });

  it('localizes the request body size limit in KB or MB without leaking the byte count', () => {
    const cases: Array<[string, string, Record<string, string>]> = [
      ['Request body exceeds 262144 byte limit', '256', { en: '256 KB', fr: '256 Ko' }],
      ['HTTP 413: request body exceeds 134217728 byte limit', '128', { en: '128 MB', fr: '128 Mo' }],
      ['request body exceeds 1572864 byte limit', (1.5).toLocaleString(), {}],
    ];
    for (const [raw, amount, units] of cases) {
      for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
        const res = humanizeError(raw, tr.t);
        expect(res.localized, code).toBe(true);
        expect(res.raw, code).toBe(raw);
        expect(res.message, code).toContain(amount);
        if (units[code]) {
          expect(res.message, code).toBe(tr.t('errors.requestTooLarge', { size: units[code] }));
        }
        expect(res.message, code).not.toMatch(/byte limit|request body|\d{6,}/i);
        expectCleanTranslated(code, res.message);
      }
    }
    expect(humanizeError('request body exceeds 262144 byte limit', en.t).message).toBe(
      'This file is too large to send. The limit is 256 KB.',
    );
  });
  it('classifies structured QuireError codes across all locales even when core prose changes completely', () => {
    const oversizeErr = new QuireError(
      'completely reworded engine message without numbers',
      'volume_too_large',
      {
        volume_id: 2,
        words: 610_000,
        estimated_pages: 2_100,
        max_words: 450_000,
        max_pages: 1_500,
      },
    );
    const oversizeEn = humanizeError(oversizeErr, en.t);
    expect(oversizeEn.localized).toBe(true);
    expect(oversizeEn.oversize).toEqual({
      volumeId: 2,
      words: 610_000,
      estimatedPages: 2_100,
      maxWords: 450_000,
      maxPages: 1_500,
    });
    expect(oversizeEn.message).toContain('Book 2');
    expect(oversizeEn.message).toContain('2,100');
    expect(oversizeEn.message).toContain('1,500');
    for (const { code, tr } of NON_ENGLISH) {
      const res = humanizeError(oversizeErr, tr.t);
      expect(res.localized).toBe(true);
      expect(res.oversize).toEqual(oversizeEn.oversize);
      expect(res.message, `${code} must translate volume_too_large`).not.toBe(oversizeEn.message);
      expectCleanTranslated(code, res.message);
    }

    const codeCases: Array<{
      code: string;
      expected: (tr: typeof en.t) => string;
    }> = [
      { code: 'archive_failed', expected: (tr) => tr('errors.archiveFailed') },
      {
        code: 'import_failed',
        expected: (tr) => tr('errors.importFailed', { cause: tr('errors.inspectDetails') }),
      },
      {
        code: 'pdf_import_failed',
        expected: (tr) => tr('errors.pdfImportFailed', { cause: tr('errors.inspectDetails') }),
      },
      { code: 'no_project', expected: (tr) => tr('errors.noProject') },
      { code: 'unsupported_for_pdf', expected: (tr) => tr('errors.epubOnly') },
      { code: 'nothing_to_undo', expected: (tr) => tr('errors.nothingToUndo') },
      { code: 'nothing_to_redo', expected: (tr) => tr('errors.nothingToRedo') },
      { code: 'empty_volume', expected: (tr) => tr('errors.emptyVolume', { id: '?' }) },
      { code: 'volume_not_found', expected: (tr) => tr('errors.volumeNotFound', { id: '?' }) },
      { code: 'node_not_found', expected: (tr) => tr('errors.nodeNotFound') },
      { code: 'asset_not_found', expected: (tr) => tr('errors.assetNotFound') },
      {
        code: 'typeset_failed',
        expected: (tr) => tr('errors.typesetFailed', { cause: tr('errors.inspectDetails') }),
      },
      {
        code: 'impose_failed',
        expected: (tr) => tr('errors.imposeFailed', { cause: tr('errors.inspectDetails') }),
      },
    ];

    for (const tc of codeCases) {
      const err = new QuireError('reworded core error prose that matches no regex', tc.code);
      const resEn = humanizeError(err, en.t);
      expect(resEn.localized, tc.code).toBe(true);
      expect(resEn.raw, tc.code).toBe(err.message);
      expect(resEn.message, tc.code).toBe(tc.expected(en.t));

      for (const { code, tr } of NON_ENGLISH) {
        const res = humanizeError(err, tr.t);
        expect(res.localized, `${code}:${tc.code}`).toBe(true);
        expect(res.message, `${code}:${tc.code}`).toBe(tc.expected(tr.t));
        expect(res.message, `${code}:${tc.code}`).not.toBe(resEn.message);
        expectCleanTranslated(code, res.message);
      }
    }
  });

  it('humanizes HTTP lifecycle and validation error codes across all 5 locales', () => {
    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      expect(humanizeError(new QuireError('body too large', 'payload_too_large'), tr.t).message, code).toBe(
        tr.t('errors.payloadTooLarge'),
      );
      expect(humanizeError(new QuireError('Host header rejected', 'forbidden'), tr.t).message, code).toBe(
        tr.t('errors.requestBlocked'),
      );
      expect(humanizeError(new QuireError('session gone', 'session_expired'), tr.t).message, code).toBe(
        tr.t('errors.sessionExpired'),
      );
      expect(humanizeError(new QuireError('too busy', 'server_busy'), tr.t).message, code).toBe(
        tr.t('errors.serverBusy'),
      );
      expect(humanizeError(new QuireError('timed out', 'request_timeout'), tr.t).message, code).toBe(
        tr.t('errors.requestTimeout'),
      );
      expect(humanizeError(new QuireError('panic details', 'wasm_panic'), tr.t).message, code).toBe(
        tr.t('errors.engineCrashed'),
      );
      expect(humanizeError(new QuireError('oom details', 'wasm_oom'), tr.t).message, code).toBe(
        tr.t('errors.outOfMemory'),
      );
      expect(
        humanizeError(new QuireError('unreachable host', 'network_error'), tr.t).message,
        code,
      ).toBe(tr.t('errors.serverUnreachable'));
      expect(
        humanizeError(new QuireError('signature_index must be >= 1', 'invalid_input'), tr.t).message,
        code,
      ).toBe(tr.t('errors.signatureIndexMin'));
    }
  });

  it('localizes every WarningDetail kind via formatStructuredWarning across all 5 locales', () => {
    const details: WarningDetail[] = [
      { kind: 'trim_marks_suppressed' },
      { kind: 'pages_scaled_down', page_w_mm: 210, page_h_mm: 297, cell_w_mm: 148.5, cell_h_mm: 210, format: 'folio', scale_percent: 70.7 },
      { kind: 'pages_scaled_down', page_w_mm: 210, page_h_mm: 297, cell_w_mm: 148.5, cell_h_mm: 210, format: 'quarto', scale_percent: null },
      { kind: 'inner_gutter_narrow', inner_mm: 12, spine_mm: 24, recommended_mm: 18 },
      { kind: 'outer_margins_narrow', outer_mm: 6, top_mm: 10, bottom_mm: 10, min_mm: 8 },
      { kind: 'missing_glyphs', distinct_count: 1, samples: 'U+4E2D (中)' },
      { kind: 'missing_glyphs', distinct_count: 3, samples: 'U+4E2D (中)' },
      { kind: 'missing_glyphs', distinct_count: 2, samples: '' },
      { kind: 'font_fallback', requested_font: 'EB Garamond', loaded_fonts: 'Libertinus Serif' },
      { kind: 'chapter_heading_font_fallback', requested_font: 'Cinzel' },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 1, samples: "'★' (U+2605)" },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 3, samples: "'★' (U+2605)" },
      { kind: 'chapter_heading_font_missing_glyphs', font_family: 'Cinzel', count: 2, samples: '' },
      { kind: 'drop_cap_font_fallback', requested_font: 'Unifraktur' },
      { kind: 'drop_cap_cursive_skipped' },
      { kind: 'font_missing_style_face', font_family: 'Custom Serif', italic: false },
      { kind: 'font_missing_style_face', font_family: 'Custom Serif', italic: true },
      { kind: 'unreadable_layout_asset', role: 'title_page', asset_id: 'cover.png' },
      { kind: 'unreadable_layout_asset', role: 'chapter_heading_ornament', asset_id: 'ch-orn.png' },
      { kind: 'unreadable_layout_asset', role: 'drop_cap', asset_id: 'init-a.png', letter: 'A' },
      { kind: 'creep_excessive', creep_mm: 4.2, margin_inner_mm: 6.0 },
      { kind: 'page_range_duplicates', duplicate_count: 1, sample_pages: [3] },
      { kind: 'page_range_duplicates', duplicate_count: 2, sample_pages: [3, 4] },
      { kind: 'page_range_duplicates', duplicate_count: 2, sample_pages: [] },
      { kind: 'page_range_invalid', reason: 'out_of_bounds', limit: 16 },
      { kind: 'page_range_invalid', reason: 'too_many_pages', limit: 2000 },
      { kind: 'page_range_invalid', reason: 'invalid' },
      { kind: 'custom_signatures_short', requested_sheets: 1, needed_sheets: 5 },
      { kind: 'custom_signatures_short', requested_sheets: 3, needed_sheets: 5 },
      { kind: 'custom_signatures_extra', requested_sheets: 6, extra_sheets: 1, extra_blank_pages: 4, needed_sheets: 5 },
      { kind: 'custom_signatures_extra', requested_sheets: 6, extra_sheets: 2, extra_blank_pages: 8, needed_sheets: 4 },
      { kind: 'leading_blanks_verso_start', leading_blank_pages: 1 },
      { kind: 'leading_blanks_verso_start', leading_blank_pages: 3 },
      { kind: 'sheet_orientation_mismatch', format: 'quarto', sheet_w_mm: 297, sheet_h_mm: 210, page_w_mm: 105, page_h_mm: 148 },
      { kind: 'spine_thick', spine_mm: 48.2, limit_mm: 45, is_pdf: false },
      { kind: 'spine_thick', spine_mm: 48.2, limit_mm: 45, is_pdf: true },
      { kind: 'collation_marks_dense', signatures: 36, threshold: 30 },
      { kind: 'vertical_writing_fallback', right_bound: false },
      { kind: 'vertical_writing_fallback', right_bound: true },
      { kind: 'static_index_pages', node_id: 9, title: 'Index' },
      { kind: 'line_overflow', page: 12, overflow_mm: 2.3, clipped: false, side: 'right', snippet: 'superlongtoken' },
      { kind: 'line_overflow', page: 14, overflow_mm: 4.5, clipped: true, side: 'left', snippet: 'anotherlongtoken' },
      { kind: 'line_overflow_summary', additional_pages: 1 },
      { kind: 'line_overflow_summary', additional_pages: 4 },
      { kind: 'source_pdf_damaged' },
      { kind: 'source_pdf_damaged', missing_pages: 1 },
      { kind: 'source_pdf_damaged', missing_pages: 2 },
      { kind: 'source_pdf_damaged', page: 5 },
      { kind: 'source_pdf_unflattened_annotations', page: 3, count: 1 },
      { kind: 'source_pdf_unflattened_annotations', page: 3, count: 2 },
      { kind: 'source_pdf_undecodable_streams', page: 4, count: 1 },
      { kind: 'source_pdf_undecodable_streams', page: 4, count: 3 },
      { kind: 'mixed_page_sizes', min_w_mm: 140, max_w_mm: 210, min_h_mm: 200, max_h_mm: 297 },
      { kind: 'dropped_content', detail: 'nested table' },
      { kind: 'epub_drm_detected' },
      { kind: 'archive_duplicate_entry', entry: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_legacy_encoding', path: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_duplicate_spine_item', idref: 'ch1' },
      { kind: 'epub_missing_spine_file', path: 'OEBPS/missing.xhtml' },
      { kind: 'epub_language_mismatch', opf_lang: 'en', xhtml_lang: 'fr' },
      { kind: 'epub_rtl_direction_conflict' },
      { kind: 'epub_title_truncated', original_len: 1200, max_len: 500 },
      { kind: 'epub_unrecognized_direction', value: 'btt' },
      { kind: 'epub_unrecognized_writing_mode', value: 'sideways-lr' },
      { kind: 'epub_malformed_data_image', path: 'OEBPS/ch1.xhtml' },
      { kind: 'import_remote_image_omitted', path: 'OEBPS/ch1.xhtml', url: 'https://example.test/a.png' },
      { kind: 'import_missing_image', path: 'OEBPS/ch1.xhtml', image_path: 'images/fig1.png' },
      { kind: 'markdown_local_image_omitted', path: './images/plate.png' },
      { kind: 'markdown_links_stripped', count: 1 },
      { kind: 'markdown_links_stripped', count: 4 },
      { kind: 'markdown_nested_lists_flattened', count: 1 },
      { kind: 'markdown_nested_lists_flattened', count: 3 },
      { kind: 'markdown_code_blocks_flattened', count: 1 },
      { kind: 'markdown_code_blocks_flattened', count: 2 },
      { kind: 'markdown_strikethrough_flattened', count: 1 },
      { kind: 'markdown_strikethrough_flattened', count: 5 },
      { kind: 'markdown_unresolved_footnote', label: 'note-1' },
      { kind: 'markdown_malformed_frontmatter' },
      { kind: 'import_no_headings_single_chapter', format: 'plain_text' },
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
      { kind: 'import_untitled_headings', untitled_chapters: 1, untitled_parts: 0 },
      { kind: 'import_untitled_headings', untitled_chapters: 4, untitled_parts: 0 },
      { kind: 'import_untitled_headings', untitled_chapters: 0, untitled_parts: 1 },
      { kind: 'import_untitled_headings', untitled_chapters: 0, untitled_parts: 2 },
      { kind: 'import_untitled_headings', untitled_chapters: 3, untitled_parts: 1 },
      { kind: 'epub_remote_spine_item_omitted', idref: 'remote1', url: 'https://example.test/ch.xhtml' },
      { kind: 'epub_complex_css_budget_reached', path: 'OEBPS/ch1.xhtml' },
      { kind: 'epub_css_rule_limit_reached', path: 'OEBPS/style.css' },
      { kind: 'epub_warnings_omitted', count: 1 },
      { kind: 'epub_warnings_omitted', count: 12 },
      { kind: 'book_rtl_direction_mismatch', lang: 'ar', volume_id: 1 },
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
    ];

    for (const detail of details) {
      const warn: StructuredWarning = {
        code: 'general',
        message: 'unlocalized english fallback prose',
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
    expect(
      formatStructuredWarning(
        { code: 'leading_blanks_verso_start', message: '', detail: { kind: 'leading_blanks_verso_start', leading_blank_pages: 1 } },
        en,
      ),
    ).toContain('1 leading blank page');
    expect(
      formatStructuredWarning(
        { code: 'leading_blanks_verso_start', message: '', detail: { kind: 'leading_blanks_verso_start', leading_blank_pages: 3 } },
        en,
      ),
    ).toContain('3 leading blank pages');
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

  it('localizes canonical inline markup validation errors across all 5 locales', () => {
    const samples = [
      "unsupported tag '<strong>' at byte 4; use canonical '<b>...</b>'",
      "unsupported tag '<WASM>' at byte 0; allowed tags are <b>, <i>, <sup>, <sub>, <br/>, <fn>, and <ruby>BASE<rt>RT</rt></ruby>",
      "unclosed '<b>' tag; expected '</b>'",
      "nested <fn> tag at byte 9 is not allowed",
      "mismatched closing tag '</i>' at byte 12; expected '</b>'",
      "tag '<b class=\"x\">' at byte 0 contains attributes or invalid characters; canonical markup tags take no attributes",
      "unescaped '<' at byte 3; escape literal '<' as '&lt;'",
      "unsupported entity '&bogus;' at byte 2; use literal UTF-8 characters or &amp;, &lt;, &gt;, &quot;, &apos;, or numeric references",
      '<ruby> base text before <rt> at byte 6 must not be empty',
      'markup exceeds 512 KiB block limit',
      'block text exceeds maximum size of 524288 bytes',
    ];
    for (const raw of samples) {
      const enText = humanizeMarkupError(raw, en.t);
      expect(enText).not.toContain('at byte');
      for (const { code, tr } of NON_ENGLISH) {
        const localized = humanizeMarkupError(raw, tr.t);
        expect(localized, `${code} must translate "${raw}"`).not.toBe(enText);
        expect(localized, `${code} must not leak raw byte offset`).not.toContain('at byte');
      }
    }
    expect(humanizeMarkupError('markup exceeds 512 KiB block limit', en.t)).toBe(
      en.t('errors.markupTooLarge'),
    );
    expect(humanizeMarkupError('block text exceeds maximum size of 524288 bytes', en.t)).toBe(
      en.t('errors.markupTooLarge'),
    );
  });

  it('localizes apostrophe-bearing caption_override length errors and hidden-image caption warnings', () => {
    const rawErr =
      "caption_override on image 'author's-map.png' exceeds maximum length of 500 characters (got 520)";
    const rawWarn =
      "edited source caption belongs to hidden image 'author's-map.png'; change image placement to display this change";
    const enErr = humanizeError(rawErr, en.t);
    expect(enErr.localized).toBe(true);
    expect(enErr.message).toBe(en.t('err.captionTooLong', { max: '500', got: '520' }));
    const enWarn = humanizeWarningText(rawWarn, en.t);
    expect(enWarn).toBe(en.t('warn.editHiddenImageCaption', { id: "author's-map.png" }));
    for (const { code, tr } of NON_ENGLISH) {
      const locErr = humanizeError(rawErr, tr.t);
      expect(locErr.localized, `${code} caption_override error`).toBe(true);
      expect(locErr.message).toBe(tr.t('err.captionTooLong', { max: '500', got: '520' }));
      const locWarn = humanizeWarningText(rawWarn, tr.t);
      expect(locWarn, `${code} hidden image warning`).toBe(
        tr.t('warn.editHiddenImageCaption', { id: "author's-map.png" }),
      );
      expect(locWarn).not.toBe(enWarn);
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
    );
    const fullEn = humanizeError(fullErr, en.t);
    expect(fullEn.localized).toBe(true);
    expect(fullEn.message).toBe(en.t('errors.projectArchiveFull', { size: '256 MB' }));

    const addedWarn: StructuredWarning = {
      code: 'general',
      message: 'unreadable added page artwork',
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

  it('localizes Wave 4C self-service format rejections and manuscript-only PDF errors across all 5 locales', () => {
    const cases: Array<{ err: QuireError | string; key: string }> = [
      {
        err: new QuireError(
          "unsupported source format for 'macros.docm': macro-enabled .docm files are not supported for security; export as .epub, .html, or .md first",
          'invalid_input',
        ),
        key: 'errors.importDocmUnsupported',
      },
      {
        err: new QuireError(
          "unsupported source format for 'old.doc': legacy binary .doc format is not supported; save as .epub, .html, or .md first",
          'invalid_input',
        ),
        key: 'errors.importDocLegacyUnsupported',
      },
      {
        err: new QuireError(
          "unsupported source format for 'draft.odt': OpenDocument (.odt) files are not supported directly; export as .epub, .html, or .md first",
          'invalid_input',
        ),
        key: 'errors.importOdtUnsupported',
      },
      {
        err: new QuireError(
          "unsupported source format for 'novel.docx': Word (.docx) import is not enabled in this build (supports .epub, .html, .md, .txt, or .pdf); export as .epub, .html, or .md first",
          'invalid_input',
        ),
        key: 'errors.importDocxNotEnabled',
      },
      {
        err: new QuireError(
          "file 'book.docx' is named .docx but is an EPUB archive; rename it to .epub",
          'invalid_input',
        ),
        key: 'errors.importDocxIsEpub',
      },
      {
        err: new QuireError(
          "file 'broken.docx' is named .docx but is not a valid Word (.docx) archive",
          'invalid_input',
        ),
        key: 'errors.importInvalidDocx',
      },
      {
        err: new QuireError(
          "file 'binary.txt' is named .txt but is not valid UTF-8 or UTF-16 text (binary or legacy-encoded files are not supported)",
          'invalid_input',
        ),
        key: 'errors.importInvalidTextEncoding',
      },
      {
        err: new QuireError(
          'source import failed: invalid document structure: plain text file must be valid UTF-8 or UTF-16 with BOM (binary or legacy-encoded files are not supported)',
          'import_failed',
        ),
        key: 'errors.importInvalidTextEncoding',
      },
      {
        err: new QuireError(
          "source import failed: xml/html parse error: messy.html: HTML file has unclosed '<div>' tag (HTML5 tag soup); convert it to .epub or clean XHTML and import that file instead",
          'import_failed',
        ),
        key: 'errors.importHtmlTagSoup',
      },
      {
        err: new QuireError(
          "file 'empty.md' is named .md and is empty (0 bytes)",
          'import_failed',
        ),
        key: 'errors.emptyFile',
      },
      {
        err: "operation 'set_typography' is only available for manuscript projects, not pre-typeset PDFs",
        key: 'errors.epubOnly',
      },
    ];

    for (const tc of cases) {
      const enRes = humanizeError(tc.err, en.t);
      expect(enRes.localized, tc.key).toBe(true);
      expect(enRes.message, tc.key).toBe(en.t(tc.key as Parameters<typeof en.t>[0]));
      expect(enRes.message, tc.key).not.toContain('—');
      for (const { code, tr } of NON_ENGLISH) {
        const loc = humanizeError(tc.err, tr.t);
        expect(loc.localized, `${code}:${tc.key}`).toBe(true);
        expect(loc.message, `${code}:${tc.key}`).toBe(tr.t(tc.key as Parameters<typeof tr.t>[0]));
        expect(loc.message, `${code}:${tc.key}`).not.toBe(enRes.message);
        expect(loc.message, `${code}:${tc.key}`).not.toContain('—');
        expectCleanTranslated(code, loc.message);
      }
    }

    // W4C-13: Markdown empty/no-readable-content error maps to importCauseNoChapters across all 5 locales.
    const emptyMdErr = new QuireError(
      'source import failed: invalid document structure: Markdown file contains no readable content',
      'import_failed',
    );
    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      const res = humanizeError(emptyMdErr, tr.t);
      expect(res.localized, code).toBe(true);
      expect(res.message, code).toBe(
        tr.t('errors.importFailed', { cause: tr.t('errors.importCauseNoChapters') }),
      );
      if (code !== 'en') expectCleanTranslated(code, res.message);
    }

    // W4C-11 & W4C-02: Per-format single-chapter heading guidance and complex table truncation
    // localize cleanly across all 5 locales without telling HTML users to add `# `.
    const htmlNoHeadings = {
      code: 'general' as const,
      message: 'raw',
      detail: { kind: 'import_no_headings_single_chapter' as const, format: 'html' as const },
    };
    const docxNoHeadings = {
      code: 'general' as const,
      message: 'raw',
      detail: { kind: 'import_no_headings_single_chapter' as const, format: 'docx' as const },
    };
    const tableTruncated = {
      code: 'dropped_content' as const,
      message: 'raw',
      detail: {
        kind: 'markdown_complex_table_truncated' as const,
        original_columns: 1000,
        max_columns: 64,
      },
    };
    for (const { code, tr } of [{ code: 'en', tr: en }, ...NON_ENGLISH]) {
      const htmlMsg = formatStructuredWarning(htmlNoHeadings, tr);
      expect(htmlMsg, `${code}:html`).toContain('<h1>');
      expect(htmlMsg, `${code}:html`).toContain('<h2>');
      expect(htmlMsg, `${code}:html`).not.toContain('# ');
      expect(htmlMsg, `${code}:html`).not.toContain('—');

      const docxMsg = formatStructuredWarning(docxNoHeadings, tr);
      expect(docxMsg, `${code}:docx`).not.toContain('# ');
      expect(docxMsg, `${code}:docx`).not.toContain('—');

      const tblMsg = formatStructuredWarning(tableTruncated, tr);
      expect(tblMsg, `${code}:table`).toContain('64');
      expect(tblMsg, `${code}:table`).not.toContain('—');
      if (code !== 'en') {
        expectCleanTranslated(code, htmlMsg);
        expectCleanTranslated(code, docxMsg);
        expectCleanTranslated(code, tblMsg);
      }
    }
  });

  it('localizes Wave 4D DOCX warnings, combine source_file attribution, and undo budget notice across all 5 locales without em-dashes', () => {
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

      const tooManyErr = humanizeError(
        new QuireError('cannot combine more than 200 manuscript files at once', 'invalid_input'),
        tr.t,
      );
      expect(tooManyErr.localized, `${code}:tooMany`).toBe(true);
      expect(tooManyErr.message, `${code}:tooMany`).toContain('200');
      expect(tooManyErr.message, `${code}:tooMany`).not.toContain('—');
    }
  });
});
