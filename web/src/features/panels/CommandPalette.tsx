import { Search, X } from '@/ui/icons';
import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { resolveDefaultBookPagesTarget } from '@/features/bookPages/bookPagesModel';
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
  requiresBook?: boolean;
  requiresCapability?: 'can_typeset' | 'can_edit_text' | 'can_edit_structure' | 'can_split_volumes';
  run: () => void;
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

/**
 * Ctrl+K / Cmd+K Quick Find palette: searches every setting, dialog, and bindery workflow
 * by plain-language synonyms and jumps directly there with the shared spotlight beacon.
 */
export function CommandPalette() {
  const { t } = useI18n();
  const { toggle: toggleTheme } = useTheme();
  const storeApi = useStudioStoreApi();
  const {
    commandPaletteOpen,
    setCommandPaletteOpen,
    structure,
    capabilities,
    isLocalBookshelf,
    sewingEnabled,
    setRibbonTab,
    setCanvasView,
    setBookOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    setRightToolPanel,
    openQuickFind,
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
    setCommandPaletteOpen: s.setCommandPaletteOpen,
    structure: s.structure,
    capabilities: s.capabilities,
    isLocalBookshelf: s.runtime?.capabilities.bookshelf ?? false,
    sewingEnabled: Boolean(
      s.volumeSettings?.imposition.sewing_marks?.mode &&
        s.volumeSettings.imposition.sewing_marks.mode !== 'none',
    ),
    setRibbonTab: s.setRibbonTab,
    setCanvasView: s.setCanvasView,
    setBookOptionsOpen: s.setBookOptionsOpen,
    setImposeOptionsOpen: s.setImposeOptionsOpen,
    setSignaturesDialogOpen: s.setSignaturesDialogOpen,
    setRightToolPanel: s.setRightToolPanel,
    openQuickFind: s.openQuickFind,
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
  const listId = useId();
  const optionId = (commandId: string) => `${listId}-${commandId}`;

  useEffect(() => {
    if (!commandPaletteOpen) return;
    const frame = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [commandPaletteOpen]);

  const hasBook = Boolean(structure);
  const canTypeset = capabilities.can_typeset;

  const commands = useMemo<CommandItem[]>(() => {
    const goTab = (tab: 'file' | 'structure' | 'edit' | 'typeset' | 'impose', selector: string, label: string) => {
      setRibbonTab(tab);
      window.setTimeout(() => pulseSpotlight(selector, label), 60);
    };
    const goBookOpt = (selector: string, label: string) => {
      setRibbonTab('typeset');
      setBookOptionsOpen(true);
      window.setTimeout(() => pulseSpotlight(selector, label), 120);
    };
    const goImposeOpt = (selector: string, label: string) => {
      setRibbonTab('impose');
      setImposeOptionsOpen(true);
      window.setTimeout(() => pulseSpotlight(selector, label), 120);
    };
    const goSigMap = (selector: string, label: string) => {
      setSignaturesDialogOpen(true);
      window.setTimeout(() => pulseSpotlight(selector, label), 120);
    };

    const gBookOptions = t('palette.group.bookOptions');
    const gTypeset = t('palette.group.typeset');
    const gImpose = t('palette.group.impose');
    const gEdit = t('palette.group.edit');
    const gViews = t('palette.group.views');
    const gStructure = t('palette.group.structure');
    const gFile = t('palette.group.file');
    const gInspector = t('palette.group.inspector');
    const gDiagnostics = t('palette.group.diagnostics');
    const gHelp = t('palette.group.help');
    const gSettings = t('palette.group.settings');

    return [
      // Book Options & Typography
      {
        id: 'direction',
        label: t('palette.cmd.direction.label'),
        group: canTypeset ? gBookOptions : gImpose,
        hint: t('palette.cmd.direction.hint'),
        keywords: 'rtl ltr right to left manga arabic hebrew binding direction imposition',
        requiresBook: true,
        run: () =>
          canTypeset
            ? goBookOpt('[data-testid="select-page-direction"]', t('palette.cmd.direction.beacon'))
            : goImposeOpt(
                '[data-testid="select-impose-page-direction"]',
                t('palette.cmd.direction.beaconPdf'),
              ),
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
        group: gBookOptions,
        hint: t('palette.cmd.textDirection.hint'),
        keywords: 'text direction rtl ltr horizontal manga arabic hebrew',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="select-text-direction"]', t('palette.cmd.textDirection.beacon')),
      },
      {
        id: 'widow-control',
        label: t('palette.cmd.widowControl.label'),
        group: gTypeset,
        hint: t('palette.cmd.widowControl.hint'),
        keywords: 'widow orphan control lines break paragraph',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goTab('typeset', '[data-testid="switch-widow-control"]', t('palette.cmd.widowControl.beacon')),
      },
      {
        id: 'chapter-spacing',
        label: t('palette.cmd.chapterSpacing.label'),
        group: gBookOptions,
        hint: t('palette.cmd.chapterSpacing.hint'),
        keywords: 'chapter top space break space sink vertical spacing mm',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="input-chapter-top-space"]', t('palette.cmd.chapterSpacing.beacon')),
      },
      {
        id: 'drop-cap',
        label: t('palette.cmd.dropCap.label'),
        group: gBookOptions,
        hint: t('palette.cmd.dropCap.hint'),
        keywords: 'drop cap woodcut initial scene break ornament fleuron lines gap',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goBookOpt('[data-testid="select-drop-cap"]', t('palette.cmd.dropCap.beacon')),
      },
      {
        id: 'trim',
        label: t('palette.cmd.trim.label'),
        group: gTypeset,
        hint: t('palette.cmd.trim.hint'),
        keywords: 'trim size a5 trade pocket royal custom mm width height page dimensions',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goTab('typeset', '[data-testid="select-trim-preset"]', t('palette.cmd.trim.beacon')),
      },
      {
        id: 'margin-inner',
        label: t('palette.cmd.marginInner.label'),
        group: gTypeset,
        hint: t('palette.cmd.marginInner.hint'),
        keywords: 'inside inner spine binding gutter margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goTab('typeset', '[data-testid="input-margin-inner"]', t('palette.cmd.marginInner.beacon')),
      },
      {
        id: 'margin-outer',
        label: t('palette.cmd.marginOuter.label'),
        group: gTypeset,
        hint: t('palette.cmd.marginOuter.hint'),
        keywords: 'outside outer fore-edge fore edge margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goTab('typeset', '[data-testid="input-margin-outer"]', t('palette.cmd.marginOuter.beacon')),
      },
      {
        id: 'margin-top',
        label: t('palette.cmd.marginTop.label'),
        group: gTypeset,
        hint: t('palette.cmd.marginTop.hint'),
        keywords: 'top head upper header margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goTab('typeset', '[data-testid="input-margin-top"]', t('palette.cmd.marginTop.beacon')),
      },
      {
        id: 'margin-bottom',
        label: t('palette.cmd.marginBottom.label'),
        group: gTypeset,
        hint: t('palette.cmd.marginBottom.hint'),
        keywords: 'bottom foot tail lower footer margin margins mm page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () =>
          goTab('typeset', '[data-testid="input-margin-bottom"]', t('palette.cmd.marginBottom.beacon')),
      },
      {
        id: 'font',
        label: t('palette.cmd.font.label'),
        group: gTypeset,
        hint: t('palette.cmd.font.hint'),
        keywords: 'font typeface size pt leading line spacing indent justify hyphenate',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => goTab('typeset', '[data-testid="select-font-family"]', t('palette.cmd.font.beacon')),
      },
      // Compile and Impose stay available here even when the ribbon disables them as up to date:
      // the palette is the manual way to force a fresh run.
      {
        id: 'compile',
        label: t('palette.cmd.compile.label'),
        group: gTypeset,
        hint: t('palette.cmd.compile.hint'),
        keywords: 'compile build render pdf book',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => void compileActiveVolume(),
      },

      // Imposition
      {
        id: 'impose',
        label: t('palette.cmd.impose.label'),
        group: gImpose,
        hint: t('palette.cmd.impose.hint'),
        keywords: 'impose sheets signatures folio duplex a4 letter print',
        requiresBook: true,
        run: () => {
          setRibbonTab('impose');
          void imposeActiveVolume(false);
        },
      },
      {
        id: 'sheet-orientation',
        label: t('palette.cmd.sheetOrientation.label'),
        group: gImpose,
        hint: t('palette.cmd.sheetOrientation.hint'),
        keywords: 'rotate 90 landscape portrait orientation paper size sheet a4 letter a3',
        requiresBook: true,
        run: () =>
          goTab(
            'impose',
            '[data-testid="sheet-orientation-control"]',
            t('palette.cmd.sheetOrientation.beacon'),
          ),
      },
      {
        id: 'signatures',
        label: t('palette.cmd.signatures.label'),
        group: gImpose,
        hint: t('palette.cmd.signatures.hint'),
        keywords: 'signatures sheets per sig balance zip per signature files',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-sheets-per-sig"]', t('palette.cmd.signatures.beacon')),
      },
      {
        id: 'blanks-flyleaves',
        label: t('palette.cmd.blanksFlyleaves.label'),
        group: gImpose,
        hint: t('palette.cmd.blanksFlyleaves.hint'),
        keywords: 'blank pages placement split front back flyleaf flyleaves endleaves padding',
        requiresBook: true,
        run: () => goSigMap('[data-testid="sig-map-blank-placement"]', t('palette.cmd.blanksFlyleaves.beacon')),
      },
      {
        id: 'duplex',
        label: t('palette.cmd.duplex.label'),
        group: gImpose,
        hint: t('palette.cmd.duplex.hint'),
        keywords: 'duplex flip short long edge offset alignment registration back',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-flip-edge"]', t('palette.cmd.duplex.beacon')),
      },
      {
        id: 'fold-creep',
        label: t('palette.cmd.foldCreep.label'),
        group: gImpose,
        hint: t('palette.cmd.foldCreep.hint'),
        keywords: 'creep shingling fold auto manual caliper paper thickness stack ream',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="creep-mode-control"]', t('palette.cmd.foldCreep.beacon')),
      },
      {
        id: 'marks',
        label: t('palette.cmd.marks.label'),
        group: gImpose,
        hint: t('palette.cmd.marks.hint'),
        keywords: 'fold marks trim marks collation marks bindery crop cut guides',
        requiresBook: true,
        run: () => goTab('impose', '[data-testid="switch-trim-marks"]', t('palette.cmd.marks.beacon')),
      },
      {
        id: 'impose-format',
        label: t('palette.cmd.imposeFormat.label'),
        group: gImpose,
        hint: t('palette.cmd.imposeFormat.hint'),
        keywords: 'folio quarto octavo sextodecimo 16mo 2-up 4-up 8-up 16-up fold format bookbinder',
        requiresBook: true,
        run: () => goTab('impose', '[data-testid="select-impose-format"]', t('palette.cmd.imposeFormat.beacon')),
      },
      {
        id: 'sewing-marks',
        label: t('palette.cmd.sewingMarks.label'),
        group: gImpose,
        hint: t('palette.cmd.sewingMarks.hint'),
        keywords: 'sewing marks kettle stitch needle stations holes linen tapes punch cradle',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-sewing-mode"]', t('palette.cmd.sewingMarks.beacon')),
      },
      {
        id: 'manual-duplex',
        label: t('palette.cmd.manualDuplex.label'),
        group: gImpose,
        hint: t('palette.cmd.manualDuplex.hint'),
        keywords: 'manual duplex single sided fronts only backs only reverse stack simplex',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-duplex-mode"]', t('palette.cmd.manualDuplex.beacon')),
      },
      {
        id: 'custom-signatures',
        label: t('palette.cmd.customSignatures.label'),
        group: gImpose,
        hint: t('palette.cmd.customSignatures.hint'),
        keywords: 'custom signatures booklet perfect bound schedule sheets per sig',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-custom-signatures"]', t('palette.cmd.customSignatures.beacon')),
      },
      {
        id: 'page-scaling',
        label: t('palette.cmd.pageScaling.label'),
        group: gImpose,
        hint: t('palette.cmd.pageScaling.hint'),
        keywords: 'page scaling 1:1 original fit proportional shrink enlarge',
        requiresBook: true,
        run: () =>
          goImposeOpt('[data-testid="select-scaling-mode"]', t('palette.cmd.pageScaling.beacon')),
      },
      {
        id: 'page-positioning',
        label: t('palette.cmd.pagePositioning.label'),
        group: gImpose,
        hint: t('palette.cmd.pagePositioning.hint'),
        keywords: 'cell alignment page positioning placement spine aligned centered fold',
        requiresBook: true,
        run: () =>
          goImposeOpt(
            '[data-testid="select-page-positioning"]',
            t('palette.cmd.pagePositioning.beacon'),
          ),
      },
      {
        id: 'sheet-margin',
        label: t('palette.cmd.sheetMargin.label'),
        group: gImpose,
        hint: t('palette.cmd.sheetMargin.hint'),
        keywords: 'outer sheet margin border printer edge non-printable press mm',
        requiresBook: true,
        run: () =>
          goImposeOpt('[data-testid="input-sheet-margin"]', t('palette.cmd.sheetMargin.beacon')),
      },
      {
        id: 'sewing-margin',
        label: t('palette.cmd.sewingMargin.label'),
        group: gImpose,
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
        group: gImpose,
        hint: t('palette.cmd.sourceRotation.hint'),
        keywords: 'rotate source pages 90 calendar landscape top binding pdf',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-source-rotation"]', t('palette.cmd.sourceRotation.beacon')),
      },
      {
        id: 'page-range',
        label: t('palette.cmd.pageRange.label'),
        group: gImpose,
        hint: t('palette.cmd.pageRange.hint'),
        keywords: 'page range subset test print reprint partial signature',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-page-range"]', t('palette.cmd.pageRange.beacon')),
      },
      {
        id: 'calibration',
        label: t('palette.cmd.calibration.label'),
        group: gImpose,
        hint: t('palette.cmd.calibration.hint'),
        keywords: 'calibration sheet printer test alignment ruler',
        run: () => void downloadCalibrationSheet(),
      },
      {
        id: 'download-sheets',
        label: t('palette.cmd.downloadSheets.label'),
        group: gImpose,
        hint: t('palette.cmd.downloadSheets.hint'),
        keywords: 'download print imposed sheets pdf export',
        requiresBook: true,
        run: () => void requestExportPdf('imposed'),
      },

      // Edit & Illustrations
      {
        id: 'smart-typography',
        label: t('palette.cmd.smartTypography.label'),
        group: gEdit,
        hint: t('palette.cmd.smartTypography.hint'),
        keywords: 'smart typography curly quotes dashes apostrophes cleanup',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => {
          setRibbonTab('edit');
          setRightToolPanel('smart');
        },
      },
      {
        id: 'find-replace',
        label: t('palette.cmd.findReplace.label'),
        group: gEdit,
        hint: t('palette.cmd.findReplace.hint'),
        keywords: 'find replace search text edit typo',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => {
          setRibbonTab('edit');
          openQuickFind();
        },
      },
      {
        id: 'illustrations',
        label: t('palette.cmd.illustrations.label'),
        group: gEdit,
        hint: t('palette.cmd.illustrations.hint'),
        keywords: 'illustrations images pictures dpi grayscale b&w plate contrast brightness',
        requiresBook: true,
        requiresCapability: 'can_edit_text',
        run: () => setImagesModalOpen(true),
      },
      {
        id: 'book-pages',
        label: t('palette.cmd.bookPages.label'),
        group: gEdit,
        hint: t('palette.cmd.bookPages.hint'),
        keywords: 'book pages title page end page divider dedication epigraph half title credits colophon artwork front matter',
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
        run: () => {
          setRibbonTab('edit');
          setCanvasView('edit');
        },
      },

      // Structure
      {
        id: 'split-books',
        label: t('palette.cmd.explicitSplits.label'),
        group: gStructure,
        hint: t('palette.cmd.explicitSplits.hint'),
        keywords: 'split books volumes auto explicit manual thick oversize multi book chapters',
        requiresBook: true,
        requiresCapability: 'can_split_volumes',
        run: () => openSplitEditor(),
      },
      {
        id: 'rename-node',
        label: t('palette.cmd.renameNode.label'),
        group: gStructure,
        hint: t('palette.cmd.renameNode.hint'),
        keywords: 'rename chapter title kind front matter back matter boilerplate',
        requiresBook: true,
        requiresCapability: 'can_edit_structure',
        run: () => goTab('structure', '[data-testid="ribbon-rename-node"]', t('palette.cmd.renameNode.beacon')),
      },
      {
        id: 'group-nodes',
        label: t('palette.cmd.groupNodes.label'),
        group: gStructure,
        hint: t('palette.cmd.groupNodes.hint'),
        keywords: 'group chapters part volume book container organize',
        requiresBook: true,
        requiresCapability: 'can_edit_structure',
        run: () => goTab('structure', '[data-testid="ribbon-group-nodes"]', t('palette.cmd.groupNodes.beacon')),
      },

      // File, Assets & Studio
      {
        id: 'append-manuscript',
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
        hint: t('palette.cmd.readingPdf.hint'),
        keywords: 'reading pdf export download single page',
        requiresBook: true,
        requiresCapability: 'can_typeset',
        run: () => void requestExportPdf('reading'),
      },
      {
        id: 'export-manuscript',
        label: t('palette.cmd.exportManuscript.label'),
        group: gFile,
        hint: t('palette.cmd.exportManuscript.hint'),
        keywords: 'export manuscript epub docx word affinity markdown typst source zip download',
        requiresBook: true,
        requiresCapability: 'can_typeset',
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
        keywords: 'fonts ornaments woodcut initials assets ttf otf fleuron bulk upload',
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
        id: 'bookshelf',
        label: t(isLocalBookshelf ? 'palette.cmd.bookshelf.label' : 'palette.cmd.browserShelf.label'),
        group: gFile,
        hint: t(isLocalBookshelf ? 'palette.cmd.bookshelf.hint' : 'palette.cmd.browserShelf.hint'),
        keywords: 'bookshelf browser storage drafts save checkpoints restore project',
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
    t,
    canTypeset,
    isLocalBookshelf,
    sewingEnabled,
    setRibbonTab,
    setBookOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    setRightToolPanel,
    openQuickFind,
    setImagesModalOpen,
    setPageDesignTarget,
    setCanvasView,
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
      new Map(
        commands.map((cmd) => [
          cmd.id,
          foldSearch(`${cmd.label} ${cmd.group} ${cmd.hint} ${cmd.keywords}`),
        ]),
      ),
    [commands],
  );

  const filtered = useMemo(() => {
    const terms = foldSearch(query.trim()).split(/\s+/).filter(Boolean);
    return commands.filter((cmd) => {
      if (cmd.requiresBook && !hasBook) return false;
      if (cmd.requiresCapability && !capabilities[cmd.requiresCapability]) return false;
      if (terms.length === 0) return true;
      const hay = haystacks.get(cmd.id) ?? '';
      return terms.every((term) => hay.includes(term));
    });
  }, [commands, haystacks, query, hasBook, capabilities]);

  const clampedIdx = Math.min(activeIdx, Math.max(0, filtered.length - 1));
  const activeItem = filtered[clampedIdx];

  /** Moves the keyboard highlight and keeps it inside the scrolling list. */
  const moveActive = (step: number) => {
    const next = Math.max(0, Math.min(filtered.length - 1, clampedIdx + step));
    setActiveIdx(next);
    const item = filtered[next];
    if (item) document.getElementById(optionId(item.id))?.scrollIntoView({ block: 'nearest' });
  };

  const runItem = (item: CommandItem | undefined) => {
    if (!item) return;
    setCommandPaletteOpen(false);
    item.run();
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
          aria-label={t('palette.placeholder')}
          aria-autocomplete="list"
          aria-expanded="true"
          aria-controls={listId}
          aria-activedescendant={activeItem ? optionId(activeItem.id) : undefined}
          data-testid="command-palette-input"
          className={styles.paletteInput}
          onChange={(e) => {
            setQuery(e.target.value);
            setActiveIdx(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') {
              e.preventDefault();
              moveActive(1);
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              moveActive(-1);
            } else if (e.key === 'Enter') {
              e.preventDefault();
              runItem(activeItem);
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
              setQuery('');
              setActiveIdx(0);
              inputRef.current?.focus();
            }}
          >
            <X size={14} aria-hidden="true" />
          </button>
        )}
      </div>

      <div id={listId} className={styles.paletteList} role="listbox" aria-label={t('palette.title')}>
        {filtered.length === 0 ? (
          <div className={styles.paletteEmpty}>{t('palette.empty')}</div>
        ) : (
          filtered.map((item, idx) => (
            <button
              key={item.id}
              id={optionId(item.id)}
              type="button"
              role="option"
              aria-selected={idx === clampedIdx}
              data-testid={`palette-item-${item.id}`}
              className={`${styles.paletteItem} ${idx === clampedIdx ? styles.paletteItemActive : ''}`}
              onMouseEnter={() => setActiveIdx(idx)}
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
