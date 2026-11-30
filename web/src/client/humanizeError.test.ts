import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import { formatSmartTypographyToast } from '@/state/store/editorSlice';
import { humanizeError, humanizeWarningText } from './humanizeError';

const en = createTranslator('en', null);
const pt = createTranslator('pt-BR', ptBrMessages);

const FORBIDDEN_PT_SNIPPETS = [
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

function expectCleanPtBr(text: string) {
  for (const forbidden of FORBIDDEN_PT_SNIPPETS) {
    expect(text, `pt-BR text leaked "${forbidden}": ${text}`).not.toContain(forbidden);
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
  ];

  for (const tc of archiveCases) {
    it(`frames .quire archive error cleanly in en and pt-BR: ${tc.name}`, () => {
      const resEn = humanizeError(tc.raw, en.t);
      expect(resEn.raw).toBe(tc.raw);
      expect(resEn.localized).toBe(true);
      expect(resEn.message).toContain("Couldn't open this .quire file.");
      expect(resEn.message).toContain(tc.enCause);

      const resPt = humanizeError(tc.raw, pt.t);
      expect(resPt.raw).toBe(tc.raw);
      expect(resPt.localized).toBe(true);
      expect(resPt.message).toContain('Não foi possível abrir este arquivo .quire.');
      expect(resPt.message).toContain(tc.ptCause);
      expectCleanPtBr(resPt.message);
    });
  }

  it('translates standalone live-edit validation errors without misframing them as .quire files', () => {
    const structPt = humanizeError('duplicate node_id 7 in member_ids', pt.t);
    expect(structPt.localized).toBe(true);
    expect(structPt.message).toContain('referências duplicadas ou inválidas');
    expect(structPt.message).not.toContain('.quire');
    expectCleanPtBr(structPt.message);

    const trimPt = humanizeError('trim_width_mm must be between 50 and 500 mm (got 10)', pt.t);
    expect(trimPt.localized).toBe(true);
    expect(trimPt.message).toContain('configurações de página ou imposição estão fora dos limites');
    expect(trimPt.message).not.toContain('.quire');
    expectCleanPtBr(trimPt.message);
  });

  it('translates corrupt EPUB tails without leaking raw Rust parser errors in pt-BR', () => {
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

      const resPt = humanizeError(tc.raw, pt.t);
      expect(resPt.message).toContain('Não foi possível ler este EPUB.');
      expect(resPt.message).toContain(tc.ptMust);
      expect(resPt.raw).toBe(tc.raw);
      expectCleanPtBr(resPt.message);
    }
  });

  it('translates PDF import structure errors cleanly in en and pt-BR', () => {
    const raw = 'PDF import failed: invalid PDF structure: page missing MediaBox';
    const resEn = humanizeError(raw, en.t);
    expect(resEn.message).toContain("Couldn't read this PDF.");
    expect(resEn.message).not.toContain('MediaBox');

    const resPt = humanizeError(raw, pt.t);
    expect(resPt.message).toContain('Não foi possível ler este PDF.');
    expectCleanPtBr(resPt.message);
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

    const resPt = humanizeError(raw, pt.t);
    expect(resPt.localized).toBe(true);
    expect(resPt.message).toBe(
      'O Quire já atingiu o limite de livros abertos ao mesmo tempo. Feche uma janela ou aba sem uso e tente novamente.',
    );
    expectCleanPtBr(resPt.message);
  });

  it('localizes field names in humanizeWarningText for pt-BR', () => {
    const out = humanizeWarningText('margin_inner_mm and width_percent', pt.t);
    expect(out).toContain('Margem interna');
    expect(out).toContain('Largura %');
    expect(out).not.toContain('Inner margin');
    expect(out).not.toContain('Width %');
  });
});

describe('formatSmartTypographyToast', () => {
  it('uses natural singular/plural bookbinding prose in English and pt-BR', () => {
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
  });
});
