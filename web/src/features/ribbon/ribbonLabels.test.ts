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
  'file.openFile',
  'file.tutorialBook',
  'file.export',
  'file.replaceSource',
  'file.stylePresets',
  'file.closeBook',
  'file.bookshelfOpen',
  'file.manageAssets',
  'structure.editSplits',
  'structure.splitAtCurrent',
  'structure.excludeBoilerplate',
  'structure.groupSelected',
  'structure.ungroupSelected',
  'structure.mergePrevious',
  'structure.renameTitle',
  'edit.findReplace',
  'edit.smartTypography',
  'edit.openIllustrations',
  'pageDesign.dialogTitle',
  'typeset.bookOptions',
  'typeset.pagePaper',
  'typeset.compileBook',
  'typeset.compiling',
  'impose.optionsButton',
  'impose.signaturesMap',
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
    expect(formatRibbonLabel(deMessages['structure.mergePrevious'], 'de').text).toBe(
      'Zusammen\u00ADführen',
    );
    expect(formatRibbonLabel(deMessages['edit.smartTypography'], 'de').text).toBe(
      'Fein\u00ADtypografie',
    );
    expect(formatRibbonLabel(deMessages['typeset.bookOptions'], 'de').text).toBe(
      'Buch\u00ADoptionen',
    );
    expect(formatRibbonLabel(deMessages['file.manageAssets'], 'de').text).toBe(
      'Bibliotheks\u00ADressourcen',
    );
    expect(formatRibbonLabel(deMessages['impose.optionsButton'], 'de').text).toBe(
      'Ausschieß\u00ADoptionen',
    );
  });

  it('binds short function words to their following noun across locales', () => {
    expect(formatRibbonLabel(enMessages['edit.findReplace'], 'en').text).toBe('Find &\u00A0Replace');
    expect(formatRibbonLabel(deMessages['edit.findReplace'], 'de').text).toBe(
      'Suchen &\u00A0Ersetzen',
    );
    expect(formatRibbonLabel(esMessages['file.manageAssets'], 'es').text).toBe(
      'Recursos de la\u00A0biblioteca',
    );
    expect(formatRibbonLabel(esMessages['impose.optionsButton'], 'es').text).toBe(
      'Opciones de\u00A0imposición',
    );
    expect(formatRibbonLabel(frMessages['file.openFile'], 'fr').text).toBe(
      'Ouvrir un\u00A0fichier',
    );
    expect(formatRibbonLabel(frMessages['edit.findReplace'], 'fr').text).toBe(
      'Rechercher et\u00A0remplacer',
    );
    expect(formatRibbonLabel(ptBrMessages['impose.optionsButton'], 'pt-BR').text).toBe(
      'Opções de\u00A0imposição',
    );
    // Spanish "de cuadernillos" exceeds the 82px standard label box and stays unglued.
    expect(formatRibbonLabel('Mapa de cuadernillos', 'es').text).toBe(
      'Mapa de cuadernillos',
    );
    // Function-word binding respects word boundaries ("e substituir" must not match inside "de substituir").
    expect(formatRibbonLabel('Modo de substituir', 'pt-BR').text).toBe('Modo de substituir');
  });

  it('breaks Page & Paper before its conjunction in every locale', () => {
    const broken = CATALOGS.map(([locale, messages]) =>
      formatRibbonLabel(messages['typeset.pagePaper'], locale).text);
    expect(broken).toEqual([
      'Page\n&\u00A0Paper',
      'Seite\n&\u00A0Papier',
      'Página\ny\u00A0papel',
      'Page\net\u00A0papier',
      'Página\ne\u00A0papel',
    ]);
    // The break needs a word before the phrase and matches whole words only.
    expect(formatRibbonLabel('& Paper', 'en').text).toBe('& Paper');
    expect(formatRibbonLabel('Page & Papers', 'en').text).toBe('Page & Papers');
  });

  it('preserves explicit ariaLabel overrides', () => {
    const ptBoilerplate = ribbonCmdProps(
      ptBrMessages['structure.excludeBoilerplate'],
      'pt-BR',
      'Omitir seções acessórias (2 candidatas)',
    );
    expect(ptBoilerplate.ariaLabel).toBe('Omitir seções acessórias (2 candidatas)');

    const enCompile = ribbonCmdProps(enMessages['typeset.compileBook'], 'en');
    expect(enCompile.ariaLabel).toBeUndefined();
    expect(enCompile.children).toBe('Typeset Full Book');
  });
});
