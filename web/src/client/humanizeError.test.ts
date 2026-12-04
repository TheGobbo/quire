import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { formatSmartTypographyToast } from '@/state/store/editorSlice';
import { humanizeError, humanizeMarkupError, humanizeWarningText, QuireError } from './humanizeError';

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
        raw: 'source import failed: invalid document structure: unrecognized rust detail tail',
        enMust: 'Choose Details to inspect the error.',
        ptMust: 'Abra Detalhes para inspecionar o erro.',
      },
    ];

    for (const tc of cases) {
      const resEn = humanizeError(tc.raw, en.t);
      expect(resEn.message).toContain("Couldn't read this EPUB.");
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
      expect(resPt.message).toContain('Não foi possível ler este EPUB.');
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
      expect(hugeImg.message).toBe(tr.t('errors.imageTooLarge'));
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
      'Caption_override exceeds maximum length of 500 characters (got 600)',
      'image caption exceeds maximum length of 500 characters (got 600)',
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
});
