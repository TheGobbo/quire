import { Search, X } from '@/ui/icons';
import { useId, useMemo, useRef, useState } from 'react';
import type { ProjectCapabilities } from '@/client/types';
import { hasInlineChapterGap } from '@/features/bookOptions/bookOptionsModel';
import { resolveDefaultBookPagesTarget } from '@/features/bookPages/bookPagesModel';
import {
  useImposeOptionsSpotlight,
  usePagePaperSpotlight,
  useRibbonSpotlight,
  useSignaturesSpotlight,
} from '@/features/ribbon/useRibbonSpotlight';
import { printPass } from '@/features/printSummary';
import { type I18nContextValue, useI18n } from '@/i18n';
import { type StudioStore, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { QBadge, QDialog } from '@/ui';
import styles from './CommandPalette.module.css';

export interface CommandItem {
  id: string;
  label: string;
  group: string;
  hint: string;
  /** English search synonyms; they stay untranslated so bindery terms match in every locale. */
  keywords: string;
  opensFilePicker?: boolean;
  /** What the command waits for. A PDF or a capability comes only with an open book. */
  needs?: 'book' | 'pdf' | keyof ProjectCapabilities;
  run: (terms: readonly string[]) => void;
}

/** Lowercases and folds diacritics/ligatures, so `imposicao` finds `Imposição` and `ausschiessen` finds `Ausschießen`. */
export function foldSearch(s: string): string {
  return s
    .toLowerCase()
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/ß/g, 'ss')
    .replace(/œ/g, 'oe');
}

export type BinderyMark = 'fold' | 'trim' | 'collation';

/**
 * The bindery mark a search names: by its English name, or by a word its names in the locale
 * start with (the switch's label, and for collation its plain name). Trim when
 * the search names none.
 */
export function binderyMarkFor(terms: readonly string[], names: Record<BinderyMark, readonly string[]>): BinderyMark {
  return (['fold', 'trim', 'collation'] as const).find((mark) => {
    const folded = names[mark].map(foldSearch);
    return terms.some((term) =>
      mark.startsWith(term) || folded.some((name) => name.startsWith(term) || term.startsWith(name)));
  }) ?? 'trim';
}

/** The Studio state that changes what a command says or opens. */
export const paletteView = (s: StudioStore) => ({
  isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
  draftCount: Object.keys(s.textDrafts).length,
  customSignatures: Boolean(s.volumeSettings?.imposition.custom_signatures?.length),
  inlineChapterGap: Boolean(s.volumeSettings && hasInlineChapterGap(s.volumeSettings.layout)),
  duplexMode: s.volumeSettings?.imposition.duplex_mode,
  sewingEnabled: (s.volumeSettings?.imposition.sewing_marks?.mode ?? 'none') !== 'none',
});

/** A setting a command opens. The beacon names it on arrival, as its label does unless set. */
type SettingItem = Omit<CommandItem, 'group' | 'run'> & { beacon?: string };

export interface PaletteContext extends Pick<I18nContextValue, 't' | 'tp'> {
  view: ReturnType<typeof paletteView>;
  studio: () => StudioStore;
  openTab: ReturnType<typeof useRibbonSpotlight>;
  openImposeOptions: ReturnType<typeof useImposeOptionsSpotlight>;
  openSignatures: ReturnType<typeof useSignaturesSpotlight>;
  openPagePaper: ReturnType<typeof usePagePaperSpotlight>;
  toggleTheme: () => void;
}

/** Every command, in the order an empty search lists them. */
export function paletteCommands({
  t, tp, view, studio, openTab, openImposeOptions, openSignatures, openPagePaper, toggleTheme,
}: PaletteContext): CommandItem[] {
  // Commands group under the ribbon tab or dialog that holds them.
  const gFile = t('ribbon.tab.file');
  const gManuscript = t('ribbon.tab.manuscript');
  const gDesign = t('ribbon.tab.design');
  const gPrint = t('ribbon.tab.print');
  const gPagePaper = t('typeset.pagePaper');
  const gHelp = t('palette.group.help');
  const gSettings = t('palette.group.settings');

  /**
   * A place that holds settings: its group, what it needs, and how to open it on one of them. A
   * control named by a function is looked up when the command runs.
   */
  const place = (
    group: string,
    needs: CommandItem['needs'],
    open: (selector: string, beacon: string) => void,
  ) => (control: string | (() => string), { beacon, ...item }: SettingItem): CommandItem => ({
    group,
    needs,
    ...item,
    run: () => {
      const testId = typeof control === 'function' ? control() : control;
      open(`[data-testid="${testId}"]`, beacon ?? item.label);
    },
  });
  const inBookOptions = place(t('palette.group.bookOptions'), 'can_typeset', (selector, beacon) => {
    // Supply the selector on the first render so the dialog opens directly on its destination.
    studio().setRibbonTab('design');
    studio().setBookOptionsOpen(true);
    studio().pulseSpotlight(selector, beacon);
  });
  const inDesign = place(gDesign, 'can_typeset', (selector, beacon) => openTab('design', selector, beacon));
  const inImposeOptions = place(gPrint, 'book', openImposeOptions);
  const inSignatures = place(gPrint, 'book', openSignatures);
  // Page & Paper opens for a PDF too. The fields only one of the two has say so.
  const inPagePaper = place(gPagePaper, 'book', (selector, label) => openPagePaper({ selector, label }));

  return [
    // Book Options & Typography
    inPagePaper('select-page-direction', {
      id: 'direction',
      label: t('palette.cmd.direction.label'),
      hint: t('palette.cmd.direction.hint'),
      beacon: t('palette.cmd.direction.beacon'),
      keywords: 'rtl ltr right to left manga arabic hebrew binding direction imposition',
    }),
    inBookOptions('select-book-language', {
      id: 'book-language',
      label: t('bookOpt.language'),
      hint: t('bookOpt.languageHint'),
      keywords: 'book language hyphenation spelling locale bcp-47 english portuguese spanish french german',
    }),
    inBookOptions('select-heading-style', {
      id: 'heading-style',
      label: t('typeset.headingStyle'),
      hint: t('bookOpt.headingHint'),
      keywords: 'chapter heading style centered left ornamental alignment title ornament',
    }),
    inBookOptions('select-heading-font', {
      id: 'heading-font',
      label: t('bookOpt.headingFont'),
      hint: t('bookOpt.headingFontHint'),
      keywords: 'chapter heading font display typeface title divider contents',
    }),
    inBookOptions('select-chapter-label-mode', {
      id: 'chapter-label',
      label: t('bookOpt.groupLabel'),
      hint: t('bookOpt.labelHint'),
      keywords: 'chapter label number numbering roman numeral prefix word',
    }),
    inBookOptions('accent-custom-picker', {
      id: 'accent-ink',
      label: t('bookOpt.sectionAccent'),
      hint: t('bookOpt.inkCustomPick'),
      keywords: 'accent color colour ink rubric crimson headings drop cap rules running head swatch',
    }),
    inBookOptions('select-lead-in', {
      id: 'lead-in',
      label: t('bookOpt.groupLeadIn'),
      hint: t('bookOpt.leadInHint'),
      keywords: 'opening lead in first line words small caps uppercase bold chapter start',
    }),
    inBookOptions('select-code-font', {
      id: 'monospace-font',
      label: t('bookOpt.monospaceFont'),
      hint: t('bookOpt.monospaceFontHint'),
      keywords: 'monospace code font preformatted block typewriter fixed width',
    }),
    inBookOptions('switch-title-page', {
      id: 'title-page',
      label: t('typeset.titlePage'),
      hint: t('bookOpt.titlePageHint'),
      keywords: 'include title page front matter cover book pages',
    }),
    inBookOptions('switch-end-page', {
      id: 'end-page',
      label: t('bookOpt.endPageLabel'),
      hint: t('bookOpt.endPageHint'),
      keywords: 'include end of book page closing recto colophon back matter',
    }),
    inBookOptions('select-page-number-position', {
      id: 'pageNumbers',
      label: t('palette.cmd.pageNumbers.label'),
      hint: t('palette.cmd.pageNumbers.hint'),
      beacon: t('palette.cmd.pageNumbers.beacon'),
      keywords: 'page numbers folio footer pagination corner none off hide disable',
    }),
    inBookOptions('switch-headers', {
      id: 'headers',
      label: t('palette.cmd.headers.label'),
      hint: t('palette.cmd.headers.hint'),
      beacon: t('palette.cmd.headers.beacon'),
      keywords: 'running headers upper header top title chapter header',
    }),
    inBookOptions('select-chapter-start', {
      id: 'chapter-start',
      label: t('palette.cmd.chapterStart.label'),
      hint: t('palette.cmd.chapterStart.hint'),
      beacon: t('palette.cmd.chapterStart.beacon'),
      keywords: 'chapter start recto odd blank verso page break',
    }),
    inBookOptions('switch-toc-enabled', {
      id: 'toc',
      label: t('palette.cmd.toc.label'),
      hint: t('palette.cmd.toc.hint'),
      beacon: t('palette.cmd.toc.beacon'),
      keywords: 'table of contents toc index front matter',
    }),
    inPagePaper('select-text-direction', {
      id: 'text-direction',
      label: t('palette.cmd.textDirection.label'),
      hint: t('palette.cmd.textDirection.hint'),
      beacon: t('palette.cmd.textDirection.beacon'),
      needs: 'can_typeset',
      keywords: 'text direction rtl ltr horizontal manga arabic hebrew',
    }),
    inDesign('switch-widow-control', {
      id: 'widow-control',
      label: t('palette.cmd.widowControl.label'),
      hint: t('palette.cmd.widowControl.hint'),
      beacon: t('palette.cmd.widowControl.beacon'),
      keywords: 'widow orphan control lines break paragraph',
    }),
    ...(view.inlineChapterGap ? [inBookOptions('input-chapter-break-space', {
      id: 'chapter-break-spacing',
      label: `${t('palette.cmd.chapterSpacing.label')} · ${t('typeset.chapterBreakSpace')}`,
      hint: t('bookOpt.chapterBreakSpaceHint'),
      beacon: t('typeset.chapterBreakSpace'),
      keywords: 'chapter break space inline gap vertical spacing mm',
    })] : []),
    inBookOptions('input-chapter-top-space', {
      id: 'chapter-spacing',
      label: `${t('palette.cmd.chapterSpacing.label')} · ${t('typeset.chapterTopSpace')}`,
      hint: t('bookOpt.chapterTopSpaceHint'),
      beacon: t('palette.cmd.chapterSpacing.beacon'),
      keywords: 'chapter top space sink vertical spacing mm',
    }),
    inBookOptions('select-drop-cap', {
      id: 'drop-cap',
      label: t('typeset.dropCap'),
      hint: t('bookOpt.dropCapHint'),
      keywords: 'drop caps woodcut initial lines gap',
    }),
    inBookOptions(() => (
      studio().volumeSettings?.layout.scene_break_asset ? 'select-scene-break-ornament' : 'input-scene-break-glyph'
    ), {
      id: 'scene-break',
      label: t('typeset.sceneBreak'),
      hint: t('bookOpt.sceneBreakHint'),
      keywords: 'scene breaks divider glyph ornament fleuron',
    }),
    inPagePaper('input-margin-inner-dialog', {
      id: 'margin-inner',
      label: t('palette.cmd.marginInner.label'),
      hint: t('palette.cmd.marginInner.hint'),
      beacon: t('palette.cmd.marginInner.beacon'),
      needs: 'can_typeset',
      keywords: 'inside inner spine binding gutter margin margins mm page',
    }),
    inPagePaper('input-margin-outer-dialog', {
      id: 'margin-outer',
      label: t('palette.cmd.marginOuter.label'),
      hint: t('palette.cmd.marginOuter.hint'),
      beacon: t('palette.cmd.marginOuter.beacon'),
      needs: 'can_typeset',
      keywords: 'outside outer fore-edge fore edge margin margins mm page',
    }),
    inPagePaper('input-margin-top-dialog', {
      id: 'margin-top',
      label: t('palette.cmd.marginTop.label'),
      hint: t('palette.cmd.marginTop.hint'),
      beacon: t('palette.cmd.marginTop.beacon'),
      needs: 'can_typeset',
      keywords: 'top head upper header margin margins mm page',
    }),
    inPagePaper('input-margin-bottom-dialog', {
      id: 'margin-bottom',
      label: t('palette.cmd.marginBottom.label'),
      hint: t('palette.cmd.marginBottom.hint'),
      beacon: t('palette.cmd.marginBottom.beacon'),
      needs: 'can_typeset',
      keywords: 'bottom foot tail lower footer margin margins mm page',
    }),
    inPagePaper('select-trim-preset-dialog', {
      id: 'trim',
      label: t('pagePaper.pageSize'),
      hint: t('palette.cmd.trim.hint'),
      needs: 'can_typeset',
      keywords: 'trim size page size fit paper fold a5 trade pocket royal custom mm width height page dimensions',
    }),
    // After the fields it opens, so a search for one of them ("page size") lands on that field.
    {
      id: 'page-paper',
      label: t('typeset.pagePaper'),
      group: gPagePaper,
      hint: t('tip.pagePaper'),
      keywords: 'page paper trim size page size margins sheet size paper size fold dialog',
      needs: 'book',
      run: () => openPagePaper(),
    },
    inBookOptions('select-page-number-start', {
      id: 'page-number-start',
      label: t('bookOpt.pageNumberStart'),
      hint: t('bookOpt.pageNumberStartHint'),
      keywords: 'start page numbering first chapter prologue anchor blind folio front matter',
    }),
    inBookOptions('input-page-number-first', {
      id: 'page-number-first',
      label: t('bookOpt.pageNumberFirst'),
      hint: t('palette.cmd.pageNumberFirst.hint'),
      keywords: 'first page number starting folio volume continuation numbering',
    }),
    inBookOptions('input-page-number-size', {
      id: 'page-number-size',
      label: `${t('typeset.pageNumberPosition')} · ${t('bookOpt.size')}`,
      hint: t('palette.cmd.pageNumberSize.hint'),
      keywords: 'page number folio font size pt',
    }),
    inDesign('select-font-family', {
      id: 'font',
      label: t('typeset.fontFamily'),
      hint: t('tip.fontFamily'),
      keywords: 'font family typeface',
    }),
    inDesign('input-font-size', {
      id: 'font-size',
      label: t('errors.field.fontSize'),
      hint: t('tip.fontSize'),
      keywords: 'font size pt points',
    }),
    inDesign('input-leading', {
      id: 'leading',
      label: t('errors.field.leading'),
      hint: t('tip.leading'),
      keywords: 'leading line spacing height pt',
    }),
    inDesign('input-indent', {
      id: 'indent',
      label: t('errors.field.indent'),
      hint: t('tip.indent'),
      keywords: 'paragraph indent first line em',
    }),
    inDesign('switch-justify', {
      id: 'justify',
      label: t('typeset.justify'),
      hint: t('tip.justify'),
      keywords: 'justify justification alignment',
    }),
    inDesign('switch-hyphenate', {
      id: 'hyphenate',
      label: t('typeset.hyphenate'),
      hint: t('tip.hyphenate'),
      keywords: 'hyphenate hyphenation',
    }),
    // Compile and Impose stay available here even when the ribbon disables them as up to date:
    // the palette is the manual way to force a fresh run.
    {
      id: 'compile',
      label: t('typeset.compileBook'),
      group: gDesign,
      hint: t('tip.compileBook'),
      keywords: 'compile build render pdf book',
      needs: 'can_typeset',
      run: () => void studio().compileActiveVolume(),
    },

    // Imposition
    inPagePaper('select-sheet-preset-dialog', {
      id: 'sheet-size',
      label: t('impose.sheetPreset'),
      hint: t('tip.sheetPreset'),
      keywords: 'sheet size paper printer a4 letter a3 custom width height',
    }),
    inPagePaper('sheet-orientation-control-dialog', {
      id: 'sheet-orientation',
      label: t('palette.cmd.sheetOrientation.label'),
      hint: t('palette.cmd.sheetOrientation.hint'),
      beacon: t('palette.cmd.sheetOrientation.beacon'),
      keywords: 'rotate 90 landscape portrait orientation paper sheet',
    }),
    inPagePaper('select-impose-format-dialog', {
      id: 'impose-format',
      label: t('palette.cmd.imposeFormat.label'),
      hint: t('palette.cmd.imposeFormat.hint'),
      beacon: t('palette.cmd.imposeFormat.beacon'),
      keywords: 'folio quarto octavo sextodecimo 16mo 2-up 4-up 8-up 16-up fold format bookbinder',
    }),
    inSignatures(view.customSignatures ? 'input-custom-signatures' : 'input-sheets-per-sig', {
      id: 'signatures',
      label: t('impose.sheetsPerSig'),
      hint: t(view.customSignatures ? 'tip.sheetsPerSigCustom' : 'tip.sheetsPerSig'),
      beacon: t(view.customSignatures ? 'impose.customSigs' : 'impose.sheetsPerSig'),
      keywords: 'signatures sheets per sig',
    }),
    {
      id: 'signatures-map',
      label: t('impose.signaturesMap'),
      group: gPrint,
      hint: t('tip.signaturesMap'),
      keywords: `signatures map check page order reprint zip per signature pdf files download balance uniform ${t('impose.balanceSigs')} ${t('sig.uniform')}`,
      needs: 'book',
      run: () => studio().setSignaturesDialogOpen(true),
    },
    inSignatures('sig-map-blank-placement', {
      id: 'blanks-flyleaves',
      label: t('palette.cmd.blanksFlyleaves.label'),
      hint: t('palette.cmd.blanksFlyleaves.hint'),
      beacon: t('palette.cmd.blanksFlyleaves.beacon'),
      keywords: 'blank pages placement split front back flyleaf flyleaves endleaves padding',
    }),
    inImposeOptions('input-print-offset-x', {
      id: 'print-offset-x',
      label: t('impose.printOffsetX'),
      hint: t('tip.printOffsetX'),
      keywords: 'center centre centering paper middle x print position image shift x whole print delta x horizontal',
    }),
    inImposeOptions('input-print-offset-y', {
      id: 'print-offset-y',
      label: t('impose.printOffsetY'),
      hint: t('tip.printOffsetY'),
      keywords: 'center centre centering paper middle y print position image shift y whole print delta y vertical',
    }),
    inImposeOptions('input-offset-x', {
      id: 'back-offset-x',
      label: t('impose.offsetX'),
      hint: t('tip.offsetX'),
      keywords: 'back offset x delta x registration horizontal',
    }),
    inImposeOptions('input-offset-y', {
      id: 'back-offset-y',
      label: t('impose.offsetY'),
      hint: t('tip.offsetY'),
      keywords: 'back offset y delta y registration vertical',
    }),
    inImposeOptions('select-flip-edge-dialog', {
      id: 'duplex',
      label: t('palette.cmd.duplex.label'),
      hint: t('palette.cmd.duplex.hint'),
      beacon: t('palette.cmd.duplex.beacon'),
      keywords: 'duplex both sides printer flip short long edge alignment back',
    }),
    inImposeOptions('input-caliper', {
      id: 'paper-caliper',
      label: t('impose.caliper'),
      hint: t('tip.caliper'),
      keywords: 'paper caliper sheet thickness',
    }),
    inImposeOptions('creep-mode-control', {
      id: 'fold-creep',
      label: t('palette.cmd.foldCreep.label'),
      hint: t('palette.cmd.foldCreep.hint'),
      beacon: t('palette.cmd.foldCreep.beacon'),
      keywords: 'creep shingling fold auto manual caliper paper thickness stack ream',
    }),
    {
      id: 'marks',
      label: t('palette.cmd.marks.label'),
      hint: t('palette.cmd.marks.hint'),
      group: gPrint,
      // The collation switch keeps its short trade word; its plain name finds it too.
      keywords: `fold marks trim marks collation marks bindery crop cut guides ${t('impose.collationMarksPlain')}`,
      needs: 'book',
      run: (terms) => {
        // Keep a single Bindery marks result, but aim it at the mark the user named.
        const mark = binderyMarkFor(terms, {
          fold: [t('impose.foldMarks')],
          trim: [t('impose.trimMarks')],
          collation: [t('impose.collationMarks'), t('impose.collationMarksPlain')],
        });
        openImposeOptions(`[data-testid="switch-${mark}-marks-dialog"]`, t('palette.cmd.marks.beacon'));
      },
    },
    inImposeOptions('switch-spine-bounds', {
      id: 'spine-ticks',
      label: t('impose.spineBoundsLabel'),
      hint: t('impose.spineBoundsHint'),
      keywords: 'spine ticks head tail bounds',
    }),
    inImposeOptions('select-mark-tone', {
      id: 'mark-tone',
      label: t('impose.markTone'),
      hint: t('impose.markToneHint'),
      keywords: 'mark tone ink black gray grey',
    }),
    inImposeOptions('select-mark-line-style', {
      id: 'mark-line-style',
      label: t('impose.markLineStyle'),
      hint: t('impose.markLineStyleHelp'),
      keywords: 'mark line style solid dotted dashed',
    }),
    inImposeOptions('select-sewing-mode', {
      id: 'sewing-marks',
      label: t('palette.cmd.sewingMarks.label'),
      hint: t('palette.cmd.sewingMarks.hint'),
      beacon: t('palette.cmd.sewingMarks.beacon'),
      keywords: 'sewing marks kettle stitch needle stations holes linen tapes punch cradle',
    }),
    inImposeOptions('select-duplex-mode-dialog', {
      id: 'manual-duplex',
      label: t('palette.cmd.manualDuplex.label'),
      hint: t('palette.cmd.manualDuplex.hint'),
      beacon: t('palette.cmd.manualDuplex.beacon'),
      keywords: 'manual duplex both sides by hand printer mode single sided fronts only backs only reverse stack simplex',
    }),
    inSignatures('input-custom-signatures', {
      id: 'custom-signatures',
      label: t('palette.cmd.customSignatures.label'),
      hint: t('palette.cmd.customSignatures.hint'),
      beacon: t('palette.cmd.customSignatures.beacon'),
      keywords: 'custom signatures booklet perfect bound schedule sheets per sig',
    }),
    inPagePaper('select-scaling-mode', {
      id: 'page-scaling',
      label: t('palette.cmd.pageScaling.label'),
      hint: t('palette.cmd.pageScaling.hint'),
      beacon: t('palette.cmd.pageScaling.beacon'),
      keywords: 'page scaling 1:1 original fit proportional shrink enlarge',
    }),
    inPagePaper('select-page-positioning', {
      id: 'page-positioning',
      label: t('palette.cmd.pagePositioning.label'),
      hint: t('palette.cmd.pagePositioning.hint'),
      beacon: t('palette.cmd.pagePositioning.beacon'),
      keywords: 'cell alignment page positioning placement spine aligned centered fold',
    }),
    inPagePaper('input-sheet-margin', {
      id: 'sheet-margin',
      label: t('palette.cmd.sheetMargin.label'),
      hint: t('impose.sheetMarginHint'),
      beacon: t('palette.cmd.sheetMargin.beacon'),
      keywords: 'outer sheet margin border printer edge non-printable press mm',
    }),
    inImposeOptions(view.sewingEnabled ? 'input-sewing-margin' : 'select-sewing-mode', {
      id: 'sewing-margin',
      label: t('palette.cmd.sewingMargin.label'),
      hint: t('palette.cmd.sewingMargin.hint'),
      beacon: t(view.sewingEnabled ? 'palette.cmd.sewingMargin.beacon' : 'palette.cmd.sewingMarks.beacon'),
      keywords: 'kettle inset sewing margin head tail stitch spine edge mm',
    }),
    inPagePaper('select-source-rotation', {
      id: 'source-rotation',
      label: t('palette.cmd.sourceRotation.label'),
      hint: t('palette.cmd.sourceRotation.hint'),
      beacon: t('palette.cmd.sourceRotation.beacon'),
      needs: 'pdf',
      keywords: 'rotate source pages 90 calendar landscape top binding pdf',
    }),
    inSignatures('input-page-range', {
      id: 'page-range',
      label: t('impose.pageRange'),
      hint: t('palette.cmd.pageRange.hint'),
      beacon: t('palette.cmd.pageRange.beacon'),
      keywords: 'source page range subset partial layout',
    }),
    {
      id: 'impose',
      label: t('impose.imposeAndView'),
      group: gPrint,
      hint: t('tip.imposeView'),
      keywords: 'impose sheets signatures folio duplex a4 letter print',
      needs: 'book',
      run: () => {
        studio().setRibbonTab('print');
        void studio().imposeActiveVolume();
      },
    },
    {
      id: 'calibration',
      label: t('palette.cmd.calibration.label'),
      hint: t('palette.cmd.calibration.hint'),
      group: gPrint,
      keywords: 'calibration sheet printer test alignment ruler fold center centering print position image shift printer checked true',
      run: () => void studio().downloadCalibrationSheet(),
    },
    {
      id: 'download-sheets',
      label: t('palette.cmd.downloadSheets.label'),
      group: gPrint,
      hint: printPass(t, view.duplexMode) ?? t('tip.imposeDownload'),
      keywords: 'download print imposed sheets pdf export',
      needs: 'book',
      run: () => void studio().requestExportPdf('imposed'),
    },

    // Manuscript: text tools and illustrations
    {
      id: 'smart-typography',
      label: t('palette.cmd.smartTypography.label'),
      hint: t('palette.cmd.smartTypography.hint'),
      group: gManuscript,
      keywords: 'smart typography curly quotes dashes apostrophes cleanup',
      needs: 'can_edit_text',
      run: () => {
        studio().setRibbonTab('manuscript');
        studio().setProofingTool('smart');
      },
    },
    {
      id: 'review-words',
      label: t('words.title'),
      hint: t('words.hint'),
      group: gManuscript,
      keywords: 'proofing spelling dictionary review words scan errors OCR ebook',
      needs: 'can_edit_text',
      run: () => studio().setProofingTool('words'),
    },
    {
      id: 'find-replace',
      label: t('palette.cmd.findReplace.label'),
      hint: t('palette.cmd.findReplace.hint'),
      group: gManuscript,
      keywords: 'find replace search text edit typo',
      needs: 'can_edit_text',
      run: () => {
        studio().setRibbonTab('manuscript');
        studio().setProofingTool('find');
      },
    },
    {
      id: 'illustrations',
      label: t('palette.cmd.illustrations.label'),
      hint: t('palette.cmd.illustrations.hint'),
      group: gManuscript,
      keywords: 'illustrations images pictures dpi grayscale b&w plate contrast brightness',
      needs: 'can_edit_text',
      run: () => studio().setImagesModalOpen(true),
    },
    {
      id: 'book-pages',
      label: t('palette.cmd.bookPages.label'),
      hint: t('palette.cmd.bookPages.hint'),
      group: gDesign,
      keywords: [
        'book pages title page end page divider dedication epigraph half title credits colophon artwork front matter ornament fleuron rule',
        t('images.roleTitlePageOrnament'), t('images.roleDividerOrnament'), t('images.roleEndPageOrnament'),
        t('pageDesign.hairlineRule'),
      ].join(' '),
      needs: 'can_typeset',
      run: () => {
        const s = studio();
        s.setPageDesignTarget(
          resolveDefaultBookPagesTarget({
            canvasView: s.canvasView,
            activeSpreadPage: s.activeSpreadPage,
            diagnostics: s.diagnostics,
            selectedNodeId: s.selectedNodeId,
            tree: s.structure?.tree,
          }),
        );
      },
    },
    {
      id: 'text-view',
      label: t('palette.cmd.textView.label'),
      hint: t('palette.cmd.textView.hint'),
      group: t('palette.group.views'),
      keywords: 'text edit manuscript paragraphs blocks',
      needs: 'can_edit_text',
      run: () => studio().setRibbonTab('manuscript'),
    },

    // Manuscript: books and chapters
    {
      id: 'split-books',
      label: t('palette.cmd.explicitSplits.label'),
      hint: t('palette.cmd.explicitSplits.hint'),
      group: gManuscript,
      keywords: 'split books volumes auto explicit manual thick oversize multi book chapters',
      needs: 'can_split_volumes',
      run: () => studio().openSplitEditor(),
    },
    {
      id: 'split-chapters',
      label: t('palette.cmd.splitChapters.label'),
      hint: t('palette.cmd.splitChapters.hint'),
      group: gManuscript,
      keywords: 'split chapters chapter break breaks detect chapters find chapters one chapter long chapter headings',
      needs: 'can_typeset',
      run: () => studio().openSplitChapters(),
    },
    {
      id: 'rename-node',
      label: t('palette.cmd.renameNode.label'),
      hint: t('palette.cmd.renameNode.hint'),
      group: gManuscript,
      keywords: 'rename chapter title kind front matter back matter boilerplate',
      needs: 'can_edit_structure',
      run: () => {
        const s = studio();
        if (s.selectedNodeId !== null) s.setRenameNodeTarget(s.selectedNodeId);
      },
    },
    {
      id: 'organize',
      label: t('organize.title'),
      group: gManuscript,
      hint: t('organize.tip'),
      keywords: 'organize chapters sections rename include exclude boilerplate merge',
      needs: 'can_edit_structure',
      run: () => studio().setOrganizeOpen(true),
    },
    {
      id: 'group-nodes',
      label: t('palette.cmd.groupNodes.label'),
      hint: t('palette.cmd.groupNodes.hint'),
      group: gManuscript,
      keywords: 'group chapters part volume book container organize',
      needs: 'can_edit_structure',
      run: () => studio().setGroupNodesOpen(true),
    },

    // File, Assets & Studio
    {
      id: 'append-manuscript',
      opensFilePicker: true,
      label: t('palette.cmd.appendManuscript.label'),
      hint: t('palette.cmd.appendManuscript.hint'),
      group: gFile,
      keywords: 'append manuscript chapter part docx epub markdown html txt combine add series',
      needs: 'can_typeset',
      run: () => document.querySelector<HTMLInputElement>('[data-testid="ribbon-input-append"]')?.click(),
    },
    {
      id: 'reading-pdf',
      label: t('palette.cmd.readingPdf.label'),
      group: gFile,
      hint: t('tip.readingPdf'),
      keywords: 'reading pdf export download single page',
      needs: 'can_typeset',
      run: () => void studio().requestExportPdf('reading'),
    },
    {
      // An imported PDF opens it too, with the .quire file as its one choice.
      id: 'export',
      label: t('file.export'),
      group: gFile,
      hint: t('tip.export'),
      keywords: 'export manuscript source epub docx word affinity markdown typst zip download copy .quire backup archive reading pdf',
      needs: 'book',
      run: () => studio().setExportManuscriptOpen(true),
    },
    {
      id: 'style-presets',
      label: t('palette.cmd.stylePresets.label'),
      hint: t('palette.cmd.stylePresets.hint'),
      group: gFile,
      keywords: 'style preset imposition preset template json export apply house style',
      needs: 'book',
      run: () => studio().setPresetDialogOpen(true),
    },
    {
      id: 'replace-source',
      label: t('palette.cmd.replaceSource.label'),
      hint: t('palette.cmd.replaceSource.hint'),
      group: gFile,
      keywords: 'replace manuscript source reimport v2 revision epub docx markdown html',
      needs: 'can_typeset',
      run: () => studio().setReplaceSourceOpen(true),
    },
    {
      id: 'dictionaries',
      label: t('dict.title'),
      hint: t('dict.formats'),
      group: gFile,
      keywords: 'library dictionaries hunspell spelling oxt dic aff zip',
      run: () => studio().setAssetsOpen(true, { initialTab: 'dictionaries' }),
    },
    {
      id: 'assets',
      label: t('palette.cmd.assets.label'),
      hint: t('palette.cmd.assets.hint'),
      group: gFile,
      keywords: 'fonts ornaments woodcut initials assets library ttf otf fleuron bulk upload',
      run: () => studio().setAssetsOpen(true),
    },
    {
      id: 'chapter-overrides',
      label: t('palette.cmd.chapterOverrides.label'),
      hint: t('palette.cmd.chapterOverrides.hint'),
      group: t('palette.group.inspector'),
      keywords: 'chapter override leading tracking drop cap initial nudge fine tune',
      needs: 'can_typeset',
      run: () => studio().openInspector({ addSections: ['overrides'], reveal: 'overrides' }),
    },
    {
      id: 'save',
      label: t('common.save'),
      group: gFile,
      hint: t(view.isLocalBookshelf ? 'tip.saveNative' : 'tip.saveBrowser'),
      keywords: 'save project ctrl+s cmd+s',
      needs: 'book',
      run: () => void studio().saveProject(),
    },
    {
      id: 'download-copy',
      label: t('file.exportArchive'),
      group: gFile,
      hint: view.draftCount ? tp('edit.unsavedDraftsExcluded', view.draftCount) : t('tip.exportArchive'),
      keywords: 'download copy .quire backup archive',
      needs: 'book',
      run: () => void studio().exportArchive(),
    },
    {
      id: 'bookshelf',
      label: t(view.isLocalBookshelf ? 'palette.cmd.bookshelf.label' : 'palette.cmd.browserShelf.label'),
      hint: t(view.isLocalBookshelf ? 'palette.cmd.bookshelf.hint' : 'palette.cmd.browserShelf.hint'),
      group: gFile,
      keywords: 'bookshelf library browser storage drafts save checkpoints restore project',
      run: () => studio().setBookshelfOpen(true),
    },
    {
      id: 'inspector',
      label: t('palette.cmd.inspector.label'),
      hint: t('palette.cmd.inspector.hint'),
      group: t('palette.group.diagnostics'),
      keywords: 'craft inspector health report widows orphans short pages warnings dpi',
      needs: 'book',
      run: () => studio().openInspector(),
    },
    {
      id: 'format-guide',
      label: t('canvas.formatGuideToggle'),
      group: gHelp,
      hint: t('canvas.formatGuideTitle'),
      keywords: 'format guide import export epub pdf docx word markdown html txt quire typst',
      run: () => studio().setFormatGuideOpen(true),
    },
    {
      id: 'tutorial',
      label: t('palette.cmd.tutorial.label'),
      hint: t('palette.cmd.tutorial.hint'),
      group: gHelp,
      keywords: 'tutorial tour walkthrough guide sample book canterville ghost',
      run: () => studio().requestTutorial(),
    },
    {
      id: 'theme',
      label: t('palette.cmd.theme.label'),
      hint: t('palette.cmd.theme.hint'),
      group: gSettings,
      keywords: 'theme dark light mode appearance',
      run: toggleTheme,
    },
    {
      id: 'settings',
      label: t('palette.cmd.settings.label'),
      hint: t('palette.cmd.settings.hint'),
      group: gSettings,
      keywords: 'settings diagnostics bug report mcp updates version interface language locale ui theme palette accent low memory compile limit timeout custom css',
      run: () => studio().setSettingsOpen(true),
    },
  ];
}

/**
 * Ctrl+K / Cmd+K command palette: searches every setting, dialog, and bindery workflow
 * by plain-language synonyms and jumps directly there with the shared spotlight beacon.
 */
export function CommandPalette() {
  const { t, tp } = useI18n();
  const { toggle: toggleTheme } = useTheme();
  const storeApi = useStudioStoreApi();
  const openTab = useRibbonSpotlight();
  const openImposeOptions = useImposeOptionsSpotlight();
  const openSignatures = useSignaturesSpotlight();
  const openPagePaper = usePagePaperSpotlight();
  const view = useStudioShallow(paletteView);
  const { commandPaletteOpen, savingProject, structuralBusy, setCommandPaletteOpen, structure, capabilities } =
    useStudioShallow((s) => ({
      commandPaletteOpen: s.activeModal?.kind === 'commandPalette',
      savingProject: s.savingProject,
      structuralBusy: s.structuralBusy,
      setCommandPaletteOpen: s.setCommandPaletteOpen,
      structure: s.structure,
      capabilities: s.capabilities,
    }));

  const [query, setQuery] = useState('');
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const listId = useId();
  const optionId = (commandId: string) => `${listId}-${commandId}`;

  const hasBook = Boolean(structure);
  const hasPdf = structure?.source_kind === 'pdf' && Boolean(structure.pdf_source);

  const commands = useMemo(
    () => paletteCommands({
      t, tp, view, studio: storeApi.getState, openTab, openImposeOptions, openSignatures, openPagePaper, toggleTheme,
    }),
    [t, tp, view, storeApi, openTab, openImposeOptions, openSignatures, openPagePaper, toggleTheme],
  );

  const haystacks = useMemo(
    () =>
      commands.map((cmd) => ({
        cmd,
        label: foldSearch(cmd.label),
        words: foldSearch(cmd.label).split(/[^\p{L}\p{N}]+/u),
        text: foldSearch(`${cmd.label} ${cmd.group} ${cmd.hint} ${cmd.keywords}`),
      })),
    [commands],
  );

  const terms = useMemo(() => foldSearch(query.trim()).split(/\s+/).filter(Boolean), [query]);
  const filtered = useMemo(() => {
    // A full word in the title wins over a partial match ("In-folio" vs "Folios" in French).
    const exact: CommandItem[] = [];
    const named: CommandItem[] = [];
    // The words as typed, together, win over the same words scattered through the help.
    const phrase = terms.join(' ');
    const phrased: CommandItem[] = [];
    const related: CommandItem[] = [];
    const met = { book: true, pdf: hasPdf, ...capabilities };
    for (const { cmd, label, words, text } of haystacks) {
      if (cmd.needs && !(hasBook && met[cmd.needs])) continue;
      if (terms.every((term) => words.includes(term))) exact.push(cmd);
      else if (terms.every((term) => label.includes(term))) named.push(cmd);
      else if (text.includes(phrase)) phrased.push(cmd);
      else if (terms.every((term) => text.includes(term))) related.push(cmd);
    }
    return exact.concat(named, phrased, related);
  }, [haystacks, terms, hasBook, hasPdf, capabilities]);

  const clampedIdx = Math.min(activeIdx, Math.max(0, filtered.length - 1));
  const activeItem = filtered[clampedIdx];

  const changeQuery = (value: string) => {
    setQuery(value);
    setActiveIdx(0);
    listRef.current?.scrollTo(0, 0);
  };

  /** Moves the keyboard highlight and keeps it inside the scrolling list. */
  const moveActive = (step: number) => {
    const next = Math.max(0, Math.min(filtered.length - 1, clampedIdx + step));
    setActiveIdx(next);
    const item = filtered[next];
    if (item) document.getElementById(optionId(item.id))?.scrollIntoView({ block: 'nearest' });
  };

  // A temporary hold keeps the same command under the pointer and the Enter key.
  const held = (item: CommandItem) =>
    (item.opensFilePicker && structuralBusy) || (item.id === 'save' && (structuralBusy || savingProject));
  const runItem = (item: CommandItem | undefined) => {
    if (!item || held(item)) return;
    setCommandPaletteOpen(false);
    item.run(terms);
  };

  return (
    <QDialog
      open={commandPaletteOpen}
      onOpenChange={setCommandPaletteOpen}
      title={t('palette.title')}
      size="md"
      testId="command-palette"
    >
      <div className={styles.paletteSearchWrap}>
        <Search size={15} className={styles.paletteSearchIcon} aria-hidden="true" />
        <input
          ref={inputRef}
          type="search"
          value={query}
          placeholder={t('palette.placeholder')}
          role="combobox"
          data-autofocus=""
          aria-label={t('palette.placeholder')}
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={activeItem ? optionId(activeItem.id) : undefined}
          data-testid="command-palette-input"
          className={styles.paletteInput}
          onChange={(e) => changeQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === 'ArrowDown') {
              e.preventDefault();
              moveActive(1);
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              moveActive(-1);
            } else if (e.key === 'Enter') {
              e.preventDefault();
              if (!e.repeat) runItem(activeItem);
            }
          }}
        />
        {query.length > 0 && (
          <button
            type="button"
            className={styles.paletteClearBtn}
            aria-label={t('common.reset')}
            data-testid="command-palette-clear"
            onClick={() => {
              changeQuery('');
              inputRef.current?.focus();
            }}
          >
            <X size={14} aria-hidden="true" />
          </button>
        )}
      </div>

      <div
        ref={listRef}
        id={listId}
        className={styles.paletteList}
        role="listbox"
        tabIndex={-1}
        aria-label={t('palette.title')}
      >
        {filtered.length === 0 ? (
          <div className={styles.paletteEmpty}>{t('palette.empty')}</div>
        ) : (
          filtered.map((item, idx) => (
            <button
              key={item.id}
              id={optionId(item.id)}
              type="button"
              role="option"
              tabIndex={-1}
              aria-selected={idx === clampedIdx}
              aria-disabled={held(item) || undefined}
              data-testid={`palette-item-${item.id}`}
              className={styles.paletteItem}
              onMouseDown={(event) => event.preventDefault()}
              onMouseMove={() => setActiveIdx(idx)}
              onClick={() => runItem(item)}
            >
              <div className={styles.paletteItemHead}>
                <strong>{item.label}</strong>
                <QBadge tone="neutral">{item.group}</QBadge>
              </div>
              <span className={styles.paletteItemHint}>{item.hint}</span>
            </button>
          ))
        )}
      </div>
    </QDialog>
  );
}
