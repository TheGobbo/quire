import { Search, X } from '@/ui/icons';
import { useId, useMemo, useRef, useState } from 'react';
import { hasInlineChapterGap } from '@/features/bookOptions/bookOptionsModel';
import { resolveDefaultBookPagesTarget } from '@/features/bookPages/bookPagesModel';
import {
  useImposeOptionsSpotlight,
  usePagePaperSpotlight,
  useRibbonSpotlight,
  useSignaturesSpotlight,
} from '@/features/ribbon/useRibbonSpotlight';
import { printPass } from '@/features/printSummary';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { QBadge, QDialog } from '@/ui';
import styles from './CommandPalette.module.css';

interface CommandItem {
  id: string;
  label: string;
  group: string;
  hint: string;
  /** English search synonyms; they stay untranslated so bindery terms match in every locale. */
  keywords: string;
  opensFilePicker?: boolean;
  requiresBook?: boolean;
  requiresPdf?: boolean;
  requiresCapability?: 'can_typeset' | 'can_edit_text' | 'can_edit_structure' | 'can_split_volumes';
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

/**
 * Ctrl+K / Cmd+K command palette: searches every setting, dialog, and bindery workflow
 * by plain-language synonyms and jumps directly there with the shared spotlight beacon.
 */
export function CommandPalette() {
  const { t, tp } = useI18n();
  const { toggle: toggleTheme } = useTheme();
  const storeApi = useStudioStoreApi();
  const goTab = useRibbonSpotlight();
  const goImposeOpt = useImposeOptionsSpotlight();
  const goSigs = useSignaturesSpotlight();
  const goPagePaper = usePagePaperSpotlight();
  const {
    commandPaletteOpen,
    savingProject,
    structuralBusy,
    setCommandPaletteOpen,
    structure,
    capabilities,
    isLocalBookshelf,
    draftCount,
    customSignatures,
    inlineChapterGap,
    duplexMode,
    sewingEnabled,
    setRibbonTab,
    setBookOptionsOpen,
    setSignaturesDialogOpen,
    setProofingTool,
    openSplitChapters,
    setImagesModalOpen,
    setPageDesignTarget,
    setAssetsOpen,
    setBookshelfOpen,
    setExportManuscriptOpen,
    setPresetDialogOpen,
    setReplaceSourceOpen,
    setSettingsOpen,
    openInspector,
    openSplitEditor,
    requestTutorial,
    compileActiveVolume,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
    pulseSpotlight,
  } = useStudioShallow((s) => ({
    commandPaletteOpen: s.activeModal?.kind === 'commandPalette',
    structuralBusy: s.structuralBusy,
    setCommandPaletteOpen: s.setCommandPaletteOpen,
    structure: s.structure,
    capabilities: s.capabilities,
    isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
    draftCount: Object.keys(s.textDrafts).length,
    savingProject: s.savingProject,
    customSignatures: Boolean(s.volumeSettings?.imposition.custom_signatures?.length),
    inlineChapterGap: s.volumeSettings && hasInlineChapterGap(s.volumeSettings.layout),
    duplexMode: s.volumeSettings?.imposition.duplex_mode,
    sewingEnabled: Boolean(
      s.volumeSettings?.imposition.sewing_marks?.mode &&
        s.volumeSettings.imposition.sewing_marks.mode !== 'none',
    ),
    setRibbonTab: s.setRibbonTab,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    setProofingTool: s.setProofingTool,
    openSplitChapters: s.openSplitChapters,
    setImagesModalOpen: s.setImagesModalOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    setAssetsOpen: s.setAssetsOpen,
    setBookshelfOpen: s.setBookshelfOpen,
    setExportManuscriptOpen: s.setExportManuscriptOpen,
    setPresetDialogOpen: s.setPresetDialogOpen,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    setSettingsOpen: s.setSettingsOpen,
    openInspector: s.openInspector,
    openSplitEditor: s.openSplitEditor,
    requestTutorial: s.requestTutorial,
    compileActiveVolume: s.compileActiveVolume,
    imposeActiveVolume: s.imposeActiveVolume,
    requestExportPdf: s.requestExportPdf,
    downloadCalibrationSheet: s.downloadCalibrationSheet,
    pulseSpotlight: s.pulseSpotlight,
  }));

  const [query, setQuery] = useState('');
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLDivElement | null>(null);
  const listId = useId();
  const optionId = (commandId: string) => `${listId}-${commandId}`;

  const hasBook = Boolean(structure);
  const hasPdf = structure?.source_kind === 'pdf' && Boolean(structure.pdf_source);

  const commands = useMemo<CommandItem[]>(() => {
    // Supply the selector on the first render so the dialog opens directly on its destination.
    const goBookOpt = (selector: string, label: string) => {
      setRibbonTab('design');
      setBookOptionsOpen(true);
      pulseSpotlight(selector, label);
    };
    const goPaper = (selector: string, label: string) => goPagePaper({ selector, label });

    const gBookOptions = t('palette.group.bookOptions');
    const gPagePaper = t('typeset.pagePaper');
    // Commands group under the ribbon tab that holds them.
    const gFile = t('ribbon.tab.file');
    const gManuscript = t('ribbon.tab.manuscript');
    const gDesign = t('ribbon.tab.design');
    const gPrint = t('ribbon.tab.print');
    const gViews = t('palette.group.views');
    const gInspector = t('palette.group.inspector');
    const gDiagnostics = t('palette.group.diagnostics');
    const gHelp = t('palette.group.help');
    const gSettings = t('palette.group.settings');

    const setting = (
      tab: 'design' | 'print',
      selector: string,
      item: Pick<CommandItem, 'id' | 'label' | 'hint' | 'keywords'>,
    ): CommandItem => {
      return {
        ...item,
        group: tab === 'design' ? gDesign : gPrint,
        requiresBook: true,
        requiresCapability: tab === 'design' ? 'can_typeset' : undefined,
        run: () => tab === 'design'
          ? goTab(tab, selector, item.label)
          : goImposeOpt(selector, item.label),
      };
    };

    return [
      // Book Options & Typography
      {
        id: 'direction',
        label: t('palette.cmd.direction.label'),
        group: gPagePaper,
        hint: t('palette.cmd.direction.hint'),
        keywords: 'rtl ltr right to left manga arabic hebrew binding direction imposition',
        requiresBook: true,
        run: () => goPaper('[data-testid="select-page-direction"]', t('palette.cmd.direction.beacon')),
      },
      {
        id: 'pageNumbers',
        label: t('palette.cmd.pageNumbers.label'),
        group: gBookOptions,
        hint: t('palette.cmd.pageNumbers.hint'),
        keywords: 'page numbers folio footer pagination corner',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="select-page-number-position"]', t('palette.cmd.pageNumbers.beacon')),
      },
      {
        id: 'headers',
        label: t('palette.cmd.headers.label'),
        group: gBookOptions,
        hint: t('palette.cmd.headers.hint'),
        keywords: 'running headers upper header top title chapter header',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="switch-headers"]', t('palette.cmd.headers.beacon')),
      },
      {
        id: 'chapter-start',
        label: t('palette.cmd.chapterStart.label'),
        group: gBookOptions,
        hint: t('palette.cmd.chapterStart.hint'),
        keywords: 'chapter start recto odd blank verso page break',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="select-chapter-start"]', t('palette.cmd.chapterStart.beacon')),
      },
      {
        id: 'toc',
        label: t('palette.cmd.toc.label'),
        group: gBookOptions,
        hint: t('palette.cmd.toc.hint'),
        keywords: 'table of contents toc index front matter',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="switch-toc-enabled"]', t('palette.cmd.toc.beacon')),
      },
      {
        id: 'text-direction',
        label: t('palette.cmd.textDirection.label'),
        group: gPagePaper,
        hint: t('palette.cmd.textDirection.hint'),
        keywords: 'text direction rtl ltr horizontal manga arabic hebrew',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goPaper('[data-testid="select-text-direction"]', t('palette.cmd.textDirection.beacon')),
      },
      {
        id: 'widow-control',
        label: t('palette.cmd.widowControl.label'),
        group: gDesign,
        hint: t('palette.cmd.widowControl.hint'),
        keywords: 'widow orphan control lines break paragraph',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goTab('design', '[data-testid="switch-widow-control"]', t('palette.cmd.widowControl.beacon')),
      },
      ...(inlineChapterGap ? [{
        id: 'chapter-break-spacing',
        label: `${t('palette.cmd.chapterSpacing.label')} · ${t('typeset.chapterBreakSpace')}`,
        group: gBookOptions,
        hint: t('bookOpt.chapterBreakSpaceHint'),
        keywords: 'chapter break space inline gap vertical spacing mm',
        requiresBook: true,
        requiresCapability: 'can_typeset' as const,
        run: () => goBookOpt('[data-testid="input-chapter-break-space"]', t('typeset.chapterBreakSpace')),
      }] : []),
      {
        id: 'chapter-spacing',
        label: `${t('palette.cmd.chapterSpacing.label')} · ${t('typeset.chapterTopSpace')}`,
        group: gBookOptions,
        hint: t('bookOpt.chapterTopSpaceHint'),
        keywords: 'chapter top space sink vertical spacing mm',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="input-chapter-top-space"]', t('palette.cmd.chapterSpacing.beacon')),
      },
      {
        id: 'drop-cap',
        label: t('typeset.dropCap'),
        group: gBookOptions,
        hint: t('bookOpt.dropCapHint'),
        keywords: 'drop caps woodcut initial lines gap',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="select-drop-cap"]', t('typeset.dropCap')),
      },
      {
        id: 'scene-break',
        label: t('typeset.sceneBreak'),
        group: gBookOptions,
        hint: t('bookOpt.sceneBreakHint'),
        keywords: 'scene breaks divider glyph ornament fleuron',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt(
          storeApi.getState().volumeSettings?.layout.scene_break_asset
            ? '[data-testid="select-scene-break-ornament"]'
            : '[data-testid="input-scene-break-glyph"]',
          t('typeset.sceneBreak'),
        ),
      },
      {
        id: 'margin-inner',
        label: t('palette.cmd.marginInner.label'),
        group: gPagePaper,
        hint: t('palette.cmd.marginInner.hint'),
        keywords: 'inside inner spine binding gutter margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goPaper('[data-testid="input-margin-inner-dialog"]', t('palette.cmd.marginInner.beacon')),
      },
      {
        id: 'margin-outer',
        label: t('palette.cmd.marginOuter.label'),
        group: gPagePaper,
        hint: t('palette.cmd.marginOuter.hint'),
        keywords: 'outside outer fore-edge fore edge margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goPaper('[data-testid="input-margin-outer-dialog"]', t('palette.cmd.marginOuter.beacon')),
      },
      {
        id: 'margin-top',
        label: t('palette.cmd.marginTop.label'),
        group: gPagePaper,
        hint: t('palette.cmd.marginTop.hint'),
        keywords: 'top head upper header margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goPaper('[data-testid="input-margin-top-dialog"]', t('palette.cmd.marginTop.beacon')),
      },
      {
        id: 'margin-bottom',
        label: t('palette.cmd.marginBottom.label'),
        group: gPagePaper,
        hint: t('palette.cmd.marginBottom.hint'),
        keywords: 'bottom foot tail lower footer margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goPaper('[data-testid="input-margin-bottom-dialog"]', t('palette.cmd.marginBottom.beacon')),
      },
      {
        id: 'trim',
        label: t('pagePaper.pageSize'),
        group: gPagePaper,
        hint: t('palette.cmd.trim.hint'),
        keywords: 'trim size page size fit paper fold a5 trade pocket royal custom mm width height page dimensions',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goPaper('[data-testid="select-trim-preset-dialog"]', t('pagePaper.pageSize')),
      },
      // After the fields it opens, so a search for one of them ("page size") lands on that field.
      {
        id: 'page-paper',
        label: t('typeset.pagePaper'),
        group: gPagePaper,
        hint: t('tip.pagePaper'),
        keywords: 'page paper trim size page size margins sheet size paper size fold dialog',
        requiresBook: true,
        run: () => goPagePaper(),
      },
      setting('design', '[data-testid="select-font-family"]', {
        id: 'font',
        label: t('typeset.fontFamily'),
        hint: t('tip.fontFamily'),
        keywords: 'font family typeface',
      }),
      setting('design', '[data-testid="input-font-size"]', {
        id: 'font-size',
        label: t('errors.field.fontSize'),
        hint: t('tip.fontSize'),
        keywords: 'font size pt points',
      }),
      setting('design', '[data-testid="input-leading"]', {
        id: 'leading',
        label: t('errors.field.leading'),
        hint: t('tip.leading'),
        keywords: 'leading line spacing height pt',
      }),
      setting('design', '[data-testid="input-indent"]', {
        id: 'indent',
        label: t('errors.field.indent'),
        hint: t('tip.indent'),
        keywords: 'paragraph indent first line em',
      }),
      setting('design', '[data-testid="switch-justify"]', {
        id: 'justify',
        label: t('typeset.justify'),
        hint: t('tip.justify'),
        keywords: 'justify justification alignment',
      }),
      setting('design', '[data-testid="switch-hyphenate"]', {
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
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => void compileActiveVolume(),
      },

      // Imposition
      {
        id: 'sheet-size',
        label: t('impose.sheetPreset'),
        group: gPagePaper,
        hint: t('tip.sheetPreset'),
        keywords: 'sheet size paper printer a4 letter a3 custom width height',
        requiresBook: true,
        run: () => goPaper('[data-testid="select-sheet-preset-dialog"]', t('impose.sheetPreset')),
      },
      {
        id: 'sheet-orientation',
        label: t('palette.cmd.sheetOrientation.label'),
        group: gPagePaper,
        hint: t('palette.cmd.sheetOrientation.hint'),
        keywords: 'rotate 90 landscape portrait orientation paper sheet',
        requiresBook: true,
        run: () =>
          goPaper(
            '[data-testid="sheet-orientation-control-dialog"]',
            t('palette.cmd.sheetOrientation.beacon'),
          ),
      },
      {
        id: 'impose-format',
        label: t('palette.cmd.imposeFormat.label'),
        group: gPagePaper,
        hint: t('palette.cmd.imposeFormat.hint'),
        keywords: 'folio quarto octavo sextodecimo 16mo 2-up 4-up 8-up 16-up fold format bookbinder',
        requiresBook: true,
        run: () => goPaper('[data-testid="select-impose-format-dialog"]', t('palette.cmd.imposeFormat.beacon')),
      },
      {
        id: 'signatures',
        label: t('impose.sheetsPerSig'),
        group: gPrint,
        hint: customSignatures ? t('tip.sheetsPerSigCustom') : t('tip.sheetsPerSig'),
        keywords: 'signatures sheets per sig',
        requiresBook: true,
        run: () => customSignatures
          ? goSigs('[data-testid="input-custom-signatures"]', t('impose.customSigs'))
          : goSigs('[data-testid="input-sheets-per-sig"]', t('impose.sheetsPerSig')),
      },
      {
        id: 'signatures-map',
        label: t('impose.signaturesMap'),
        group: gPrint,
        hint: t('tip.signaturesMap'),
        keywords: `signatures map check page order reprint zip per signature pdf files download balance uniform ${t('impose.balanceSigs')} ${t('sig.uniform')}`,
        requiresBook: true,
        run: () => setSignaturesDialogOpen(true),
      },
      {
        id: 'blanks-flyleaves',
        label: t('palette.cmd.blanksFlyleaves.label'),
        group: gPrint,
        hint: t('palette.cmd.blanksFlyleaves.hint'),
        keywords: 'blank pages placement split front back flyleaf flyleaves endleaves padding',
        requiresBook: true,
        run: () => goSigs('[data-testid="sig-map-blank-placement"]', t('palette.cmd.blanksFlyleaves.beacon')),
      },
      setting('print', '[data-testid="input-print-offset-x"]', {
        id: 'print-offset-x',
        label: t('impose.printOffsetX'),
        hint: t('tip.printOffsetX'),
        keywords: 'center centre centering paper middle x print position image shift x whole print delta x horizontal',
      }),
      setting('print', '[data-testid="input-print-offset-y"]', {
        id: 'print-offset-y',
        label: t('impose.printOffsetY'),
        hint: t('tip.printOffsetY'),
        keywords: 'center centre centering paper middle y print position image shift y whole print delta y vertical',
      }),
      setting('print', '[data-testid="input-offset-x"]', {
        id: 'back-offset-x',
        label: t('impose.offsetX'),
        hint: t('tip.offsetX'),
        keywords: 'back offset x delta x registration horizontal',
      }),
      setting('print', '[data-testid="input-offset-y"]', {
        id: 'back-offset-y',
        label: t('impose.offsetY'),
        hint: t('tip.offsetY'),
        keywords: 'back offset y delta y registration vertical',
      }),
      {
        id: 'duplex',
        label: t('palette.cmd.duplex.label'),
        group: gPrint,
        hint: t('palette.cmd.duplex.hint'),
        keywords: 'duplex both sides printer flip short long edge alignment back',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-flip-edge-dialog"]', t('palette.cmd.duplex.beacon')),
      },
      setting('print', '[data-testid="input-caliper"]', {
        id: 'paper-caliper',
        label: t('impose.caliper'),
        hint: t('tip.caliper'),
        keywords: 'paper caliper sheet thickness',
      }),
      {
        id: 'fold-creep',
        label: t('palette.cmd.foldCreep.label'),
        group: gPrint,
        hint: t('palette.cmd.foldCreep.hint'),
        keywords: 'creep shingling fold auto manual caliper paper thickness stack ream',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="creep-mode-control"]', t('palette.cmd.foldCreep.beacon')),
      },
      {
        id: 'marks',
        label: t('palette.cmd.marks.label'),
        group: gPrint,
        hint: t('palette.cmd.marks.hint'),
        // The collation switch keeps its short trade word; its plain name finds it too.
        keywords: `fold marks trim marks collation marks bindery crop cut guides ${t('impose.collationMarksPlain')}`,
        requiresBook: true,
        run: (terms) => {
          // Keep a single Bindery marks result, but aim it at the mark the user named.
          const mark = binderyMarkFor(terms, {
            fold: [t('impose.foldMarks')],
            trim: [t('impose.trimMarks')],
            collation: [t('impose.collationMarks'), t('impose.collationMarksPlain')],
          });
          const selectors = {
            fold: '[data-testid="switch-fold-marks-dialog"]',
            trim: '[data-testid="switch-trim-marks-dialog"]',
            collation: '[data-testid="switch-collation-marks-dialog"]',
          };
          goImposeOpt(selectors[mark], t('palette.cmd.marks.beacon'));
        },
      },
      setting('print', '[data-testid="switch-spine-bounds"]', {
        id: 'spine-ticks',
        label: t('impose.spineBoundsLabel'),
        hint: t('impose.spineBoundsHint'),
        keywords: 'spine ticks head tail bounds',
      }),
      setting('print', '[data-testid="select-mark-tone"]', {
        id: 'mark-tone',
        label: t('impose.markTone'),
        hint: t('impose.markToneHint'),
        keywords: 'mark tone ink black gray grey',
      }),
      setting('print', '[data-testid="select-mark-line-style"]', {
        id: 'mark-line-style',
        label: t('impose.markLineStyle'),
        hint: t('impose.markLineStyleHelp'),
        keywords: 'mark line style solid dotted dashed',
      }),
      {
        id: 'sewing-marks',
        label: t('palette.cmd.sewingMarks.label'),
        group: gPrint,
        hint: t('palette.cmd.sewingMarks.hint'),
        keywords: 'sewing marks kettle stitch needle stations holes linen tapes punch cradle',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-sewing-mode"]', t('palette.cmd.sewingMarks.beacon')),
      },
      {
        id: 'manual-duplex',
        label: t('palette.cmd.manualDuplex.label'),
        group: gPrint,
        hint: t('palette.cmd.manualDuplex.hint'),
        keywords: 'manual duplex both sides by hand printer mode single sided fronts only backs only reverse stack simplex',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-duplex-mode-dialog"]', t('palette.cmd.manualDuplex.beacon')),
      },
      {
        id: 'custom-signatures',
        label: t('palette.cmd.customSignatures.label'),
        group: gPrint,
        hint: t('palette.cmd.customSignatures.hint'),
        keywords: 'custom signatures booklet perfect bound schedule sheets per sig',
        requiresBook: true,
        run: () => goSigs('[data-testid="input-custom-signatures"]', t('palette.cmd.customSignatures.beacon')),
      },
      {
        id: 'page-scaling',
        label: t('palette.cmd.pageScaling.label'),
        group: gPagePaper,
        hint: t('palette.cmd.pageScaling.hint'),
        keywords: 'page scaling 1:1 original fit proportional shrink enlarge',
        requiresBook: true,
        run: () =>
          goPaper('[data-testid="select-scaling-mode"]', t('palette.cmd.pageScaling.beacon')),
      },
      {
        id: 'page-positioning',
        label: t('palette.cmd.pagePositioning.label'),
        group: gPagePaper,
        hint: t('palette.cmd.pagePositioning.hint'),
        keywords: 'cell alignment page positioning placement spine aligned centered fold',
        requiresBook: true,
        run: () =>
          goPaper(
            '[data-testid="select-page-positioning"]',
            t('palette.cmd.pagePositioning.beacon'),
          ),
      },
      {
        id: 'sheet-margin',
        label: t('palette.cmd.sheetMargin.label'),
        group: gPagePaper,
        hint: t('impose.sheetMarginHint'),
        keywords: 'outer sheet margin border printer edge non-printable press mm',
        requiresBook: true,
        run: () =>
          goPaper('[data-testid="input-sheet-margin"]', t('palette.cmd.sheetMargin.beacon')),
      },
      {
        id: 'sewing-margin',
        label: t('palette.cmd.sewingMargin.label'),
        group: gPrint,
        hint: t('palette.cmd.sewingMargin.hint'),
        keywords: 'kettle inset sewing margin head tail stitch spine edge mm',
        requiresBook: true,
        run: () =>
          goImposeOpt(
            sewingEnabled
              ? '[data-testid="input-sewing-margin"]'
              : '[data-testid="select-sewing-mode"]',
            sewingEnabled
              ? t('palette.cmd.sewingMargin.beacon')
              : t('palette.cmd.sewingMarks.beacon'),
          ),
      },
      {
        id: 'source-rotation',
        label: t('palette.cmd.sourceRotation.label'),
        group: gPagePaper,
        hint: t('palette.cmd.sourceRotation.hint'),
        keywords: 'rotate source pages 90 calendar landscape top binding pdf',
        requiresPdf: true,
        run: () => goPaper('[data-testid="select-source-rotation"]', t('palette.cmd.sourceRotation.beacon')),
      },
      {
        id: 'page-range',
        label: t('impose.pageRange'),
        group: gPrint,
        hint: t('palette.cmd.pageRange.hint'),
        keywords: 'source page range subset partial layout',
        requiresBook: true,
        run: () => goSigs('[data-testid="input-page-range"]', t('palette.cmd.pageRange.beacon')),
      },
      {
        id: 'impose',
        label: t('impose.imposeAndView'),
        group: gPrint,
        hint: t('tip.imposeView'),
        keywords: 'impose sheets signatures folio duplex a4 letter print',
        requiresBook: true,
        run: () => {
          setRibbonTab('print');
          void imposeActiveVolume();
        },
      },
      {
        id: 'calibration',
        label: t('palette.cmd.calibration.label'),
        group: gPrint,
        hint: t('palette.cmd.calibration.hint'),
        keywords: 'calibration sheet printer test alignment ruler fold center centering print position image shift',
        run: () => void downloadCalibrationSheet(),
      },
      {
        id: 'download-sheets',
        label: t('palette.cmd.downloadSheets.label'),
        group: gPrint,
        hint: printPass(t, duplexMode) ?? t('tip.imposeDownload'),
        keywords: 'download print imposed sheets pdf export',
        requiresBook: true,
        run: () => void requestExportPdf('imposed'),
      },

      // Manuscript: text tools and illustrations
      {
        id: 'smart-typography',
        label: t('palette.cmd.smartTypography.label'),
        group: gManuscript,
        hint: t('palette.cmd.smartTypography.hint'),
        keywords: 'smart typography curly quotes dashes apostrophes cleanup',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => {
          setRibbonTab('manuscript');
          setProofingTool('smart');
        },
      },
      {
        id: 'find-replace',
        label: t('palette.cmd.findReplace.label'),
        group: gManuscript,
        hint: t('palette.cmd.findReplace.hint'),
        keywords: 'find replace search text edit typo',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => {
          setRibbonTab('manuscript');
          setProofingTool('find');
        },
      },
      {
        id: 'illustrations',
        label: t('palette.cmd.illustrations.label'),
        group: gManuscript,
        hint: t('palette.cmd.illustrations.hint'),
        keywords: 'illustrations images pictures dpi grayscale b&w plate contrast brightness',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => setImagesModalOpen(true),
      },
      {
        id: 'book-pages',
        label: t('palette.cmd.bookPages.label'),
        group: gDesign,
        hint: t('palette.cmd.bookPages.hint'),
        keywords: [
          'book pages title page end page divider dedication epigraph half title credits colophon artwork front matter ornament fleuron rule',
          t('images.roleTitlePageOrnament'), t('images.roleDividerOrnament'), t('images.roleEndPageOrnament'),
          t('pageDesign.hairlineRule'),
        ].join(' '),
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => {
          const s = storeApi.getState();
          setPageDesignTarget(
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
        group: gViews,
        hint: t('palette.cmd.textView.hint'),
        keywords: 'text edit manuscript paragraphs blocks',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => setRibbonTab('manuscript'),
      },

      // Manuscript: books and chapters
      {
        id: 'split-books',
        label: t('palette.cmd.explicitSplits.label'),
        group: gManuscript,
        hint: t('palette.cmd.explicitSplits.hint'),
        keywords: 'split books volumes auto explicit manual thick oversize multi book chapters',
        requiresBook: true,
        requiresCapability: 'can_split_volumes',
        run: () => openSplitEditor(),
      },
      {
        id: 'split-chapters',
        label: t('palette.cmd.splitChapters.label'),
        group: gManuscript,
        hint: t('palette.cmd.splitChapters.hint'),
        keywords: 'split chapters chapter break breaks detect chapters find chapters one chapter long chapter headings',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => openSplitChapters(),
      },
      {
        id: 'rename-node',
        label: t('palette.cmd.renameNode.label'),
        group: gManuscript,
        hint: t('palette.cmd.renameNode.hint'),
        keywords: 'rename chapter title kind front matter back matter boilerplate',
        requiresBook: true,
        requiresCapability: 'can_edit_structure',
        run: () => {
          const s = storeApi.getState();
          if (s.selectedNodeId !== null) s.setRenameNodeTarget(s.selectedNodeId);
        },
      },
      {
        id: 'organize',
        label: t('organize.title'),
        group: gManuscript,
        hint: t('organize.tip'),
        keywords: 'organize chapters sections rename include exclude boilerplate merge',
        requiresBook: true,
        requiresCapability: 'can_edit_structure',
        run: () => storeApi.getState().setOrganizeOpen(true),
      },
      {
        id: 'group-nodes',
        label: t('palette.cmd.groupNodes.label'),
        group: gManuscript,
        hint: t('palette.cmd.groupNodes.hint'),
        keywords: 'group chapters part volume book container organize',
        requiresBook: true,
        requiresCapability: 'can_edit_structure',
        run: () => storeApi.getState().setGroupNodesOpen(true),
      },

      // File, Assets & Studio
      {
        id: 'append-manuscript',
        opensFilePicker: true,
        label: t('palette.cmd.appendManuscript.label'),
        group: gFile,
        hint: t('palette.cmd.appendManuscript.hint'),
        keywords: 'append manuscript chapter part docx epub markdown html txt combine add series',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => {
          const input = document.querySelector<HTMLInputElement>('[data-testid="ribbon-input-append"]');
          input?.click();
        },
      },
      {
        id: 'reading-pdf',
        label: t('palette.cmd.readingPdf.label'),
        group: gFile,
        hint: t('tip.readingPdf'),
        keywords: 'reading pdf export download single page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => void requestExportPdf('reading'),
      },
      {
        // An imported PDF opens it too, with the .quire file as its one choice.
        id: 'export',
        label: t('file.export'),
        group: gFile,
        hint: t('tip.export'),
        keywords: 'export manuscript source epub docx word affinity markdown typst zip download copy .quire backup archive reading pdf',
        requiresBook: true,
        run: () => setExportManuscriptOpen(true),
      },
      {
        id: 'style-presets',
        label: t('palette.cmd.stylePresets.label'),
        group: gFile,
        hint: t('palette.cmd.stylePresets.hint'),
        keywords: 'style preset imposition preset template json export apply house style',
        requiresBook: true,
        run: () => setPresetDialogOpen(true),
      },
      {
        id: 'replace-source',
        label: t('palette.cmd.replaceSource.label'),
        group: gFile,
        hint: t('palette.cmd.replaceSource.hint'),
        keywords: 'replace manuscript source reimport v2 revision epub docx markdown html',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => setReplaceSourceOpen(true),
      },
      {
        id: 'assets',
        label: t('palette.cmd.assets.label'),
        group: gFile,
        hint: t('palette.cmd.assets.hint'),
        keywords: 'fonts ornaments woodcut initials assets library ttf otf fleuron bulk upload',
        run: () => setAssetsOpen(true),
      },
      {
        id: 'chapter-overrides',
        label: t('palette.cmd.chapterOverrides.label'),
        group: gInspector,
        hint: t('palette.cmd.chapterOverrides.hint'),
        keywords: 'chapter override leading tracking drop cap initial nudge fine tune',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => openInspector({ addSections: ['overrides'], reveal: 'overrides' }),
      },
      {
        id: 'save',
        label: t('common.save'),
        group: gFile,
        hint: t(isLocalBookshelf ? 'tip.saveNative' : 'tip.saveBrowser'),
        keywords: 'save project ctrl+s cmd+s',
        requiresBook: true,
        run: () => void storeApi.getState().saveProject(),
      },
      {
        id: 'download-copy',
        label: t('file.exportArchive'),
        group: gFile,
        hint: draftCount ? tp('edit.unsavedDraftsExcluded', draftCount) : t('tip.exportArchive'),
        keywords: 'download copy .quire backup archive',
        requiresBook: true,
        run: () => void storeApi.getState().exportArchive(),
      },
      {
        id: 'bookshelf',
        label: t(isLocalBookshelf ? 'palette.cmd.bookshelf.label' : 'palette.cmd.browserShelf.label'),
        group: gFile,
        hint: t(isLocalBookshelf ? 'palette.cmd.bookshelf.hint' : 'palette.cmd.browserShelf.hint'),
        keywords: 'bookshelf library browser storage drafts save checkpoints restore project',
        run: () => setBookshelfOpen(true),
      },
      {
        id: 'inspector',
        label: t('palette.cmd.inspector.label'),
        group: gDiagnostics,
        hint: t('palette.cmd.inspector.hint'),
        keywords: 'craft inspector health report widows orphans short pages warnings dpi',
        requiresBook: true,
        run: () => openInspector(),
      },
      {
        id: 'format-guide',
        label: t('canvas.formatGuideToggle'),
        group: gHelp,
        hint: t('canvas.formatGuideTitle'),
        keywords: 'format guide import export epub pdf docx word markdown html txt quire typst',
        run: () => storeApi.getState().setFormatGuideOpen(true),
      },
      {
        id: 'tutorial',
        label: t('palette.cmd.tutorial.label'),
        group: gHelp,
        hint: t('palette.cmd.tutorial.hint'),
        keywords: 'tutorial tour walkthrough guide sample book canterville ghost',
        run: () => requestTutorial(),
      },
      {
        id: 'theme',
        label: t('palette.cmd.theme.label'),
        group: gSettings,
        hint: t('palette.cmd.theme.hint'),
        keywords: 'theme dark light mode appearance',
        run: () => toggleTheme(),
      },
      {
        id: 'settings',
        label: t('palette.cmd.settings.label'),
        group: gSettings,
        hint: t('palette.cmd.settings.hint'),
        keywords: 'settings diagnostics bug report mcp updates version language',
        run: () => setSettingsOpen(true),
      },
    ];
  }, [
    t, tp,
    isLocalBookshelf,
    draftCount,
    customSignatures,
    inlineChapterGap,
    duplexMode,
    sewingEnabled,
    goTab,
    goImposeOpt,
    goSigs,
    goPagePaper,
    setRibbonTab,
    setBookOptionsOpen,
    setSignaturesDialogOpen,
    setProofingTool,
    openSplitChapters,
    setImagesModalOpen,
    setPageDesignTarget,
    openSplitEditor,
    requestExportPdf,
    setAssetsOpen,
    setBookshelfOpen,
    setExportManuscriptOpen,
    setPresetDialogOpen,
    setReplaceSourceOpen,
    openInspector,
    requestTutorial,
    toggleTheme,
    setSettingsOpen,
    compileActiveVolume,
    imposeActiveVolume,
    downloadCalibrationSheet,
    pulseSpotlight,
    storeApi,
  ]);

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
    for (const { cmd, label, words, text } of haystacks) {
      if (cmd.requiresBook && !hasBook) continue;
      if (cmd.requiresPdf && !hasPdf) continue;
      if (cmd.requiresCapability && !capabilities[cmd.requiresCapability]) continue;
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
