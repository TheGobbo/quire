import { describe, expect, it } from 'vitest';
import deMessages from '@/i18n/locales/de.json';
import enMessages from '@/i18n/locales/en.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import {
  formatRibbonLabel,
  ribbonCmdProps,
  stripRibbonLabelFormatting,
} from './ribbonLabels';

const CATALOGS: ReadonlyArray<readonly [string, Record<string, string>]> = [
  ['en', enMessages],
  ['de', deMessages],
  ['es', esMessages],
  ['fr', frMessages],
  ['pt-BR', ptBrMessages],
];

const RIBBON_KEYS = [
  'file.importEpub',
  'file.importPdf',
  'file.openArchive',
  'file.tutorialBook',
  'file.exportArchive',
  'file.replaceSource',
  'file.stylePresets',
  'file.exportReadingPdf',
  'file.exportManuscript',
  'file.closeBook',
  'file.bookshelfOpen',
  'file.manageAssets',
  'structure.editSplits',
  'structure.splitAtCurrent',
  'structure.excludeBoilerplate',
  'structure.groupSelected',
  'structure.ungroupSelected',
  'structure.mergePrevious',
  'structure.renameNode',
  'edit.findReplace',
  'edit.smartTypography',
  'edit.openIllustrations',
  'pageDesign.dialogTitle',
  'typeset.bookOptions',
  'typeset.compileBook',
  'typeset.compiling',
  'impose.optionsButton',
  'impose.signaturesMap',
  'impose.calibrationSheet',
  'impose.imposeAndView',
  'impose.downloadImposed',
] as const;

describe('ribbon two-line label formatting', () => {
  it('round-trips every ribbon label across all five locales without altering accessible names', () => {
    for (const [locale, messages] of CATALOGS) {
      for (const key of RIBBON_KEYS) {
        const raw = messages[key];
        expect(raw, `${locale}.${key} exists`).toBeTruthy();
        const formatted = formatRibbonLabel(raw, locale);
        expect(stripRibbonLabelFormatting(formatted.text), `${locale}.${key}`).toBe(raw);
        expect(formatted.text, `${locale}.${key} free of em-dashes`).not.toContain('—');
        if (formatted.text !== raw) {
          expect(formatted.ariaLabel, `${locale}.${key} plain ariaLabel`).toBe(raw);
        } else {
          expect(formatted.ariaLabel, `${locale}.${key} omitted ariaLabel`).toBeUndefined();
        }
      }
    }
  });

  it('inserts compound-seam soft hyphens for long German ribbon compounds', () => {
    expect(formatRibbonLabel(deMessages['structure.renameNode'], 'de').text).toBe('Um\u00ADbenennen');
    expect(formatRibbonLabel(deMessages['structure.mergePrevious'], 'de').text).toBe(
      'Zusammen\u00ADführen',
    );
    expect(formatRibbonLabel(deMessages['edit.smartTypography'], 'de').text).toBe(
      'Fein\u00ADtypografie',
    );
    expect(formatRibbonLabel(deMessages['typeset.bookOptions'], 'de').text).toBe(
      'Buch\u00ADoptionen',
    );
    expect(formatRibbonLabel(deMessages['impose.optionsButton'], 'de').text).toBe(
      'Ausschieß\u00ADoptionen',
    );

    const download = formatRibbonLabel(deMessages['impose.downloadImposed'], 'de');
    expect(download.text).toBe('PDF herunter\u00ADladen');
    expect(download.wide).toBe(true);
    expect(download.ariaLabel).toBe('PDF herunterladen');
  });

  it('binds short function words to their following noun across locales', () => {
    expect(formatRibbonLabel(enMessages['edit.findReplace'], 'en').text).toBe('Find &\u00A0Replace');
    expect(formatRibbonLabel(deMessages['edit.findReplace'], 'de').text).toBe(
      'Suchen &\u00A0Ersetzen',
    );
    expect(formatRibbonLabel(esMessages['impose.optionsButton'], 'es').text).toBe(
      'Opciones de\u00A0imposición',
    );
    expect(formatRibbonLabel(frMessages['file.importEpub'], 'fr').text).toBe(
      'Ouvrir un\u00A0manuscrit',
    );
    expect(formatRibbonLabel(frMessages['edit.findReplace'], 'fr').text).toBe(
      'Rechercher et\u00A0remplacer',
    );
    expect(formatRibbonLabel(ptBrMessages['impose.optionsButton'], 'pt-BR').text).toBe(
      'Opções de\u00A0imposição',
    );
    // Spanish "de cuadernillos" exceeds the 82px standard label box and stays unglued.
    expect(formatRibbonLabel(esMessages['impose.signaturesMap'], 'es').text).toBe(
      'Mapa de cuadernillos',
    );
    // Function-word binding respects word boundaries ("e substituir" must not match inside "de substituir").
    expect(formatRibbonLabel('Modo de substituir', 'pt-BR').text).toBe('Modo de substituir');
  });

  it('marks wide commands and preserves explicit ariaLabel overrides', () => {
    const ptBoilerplate = ribbonCmdProps(
      ptBrMessages['structure.excludeBoilerplate'],
      'pt-BR',
      'wide-cls',
      'Excluir páginas acessórias (2 candidatas)',
    );
    expect(ptBoilerplate.className).toBe('wide-cls');
    expect(ptBoilerplate.ariaLabel).toBe('Excluir páginas acessórias (2 candidatas)');

    const enCompile = ribbonCmdProps(enMessages['typeset.compileBook'], 'en', 'wide-cls');
    expect(enCompile.className).toBeUndefined();
    expect(enCompile.ariaLabel).toBeUndefined();
    expect(enCompile.children).toBe('Compile Book');
  });
});
