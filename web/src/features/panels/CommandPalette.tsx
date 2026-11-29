import { Search } from '@/ui/icons';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { useTheme } from '@/theme/ThemeProvider';
import { QBadge, QDialog } from '@/ui';
import styles from '@/components/studio.module.css';

interface CommandItem {
  id: string;
  label: string;
  group: string;
  hint: string;
  keywords: string;
  requiresBook?: boolean;
  requiresEpub?: boolean;
  run: () => void;
}

/**
 * Ctrl+K / Cmd+K Quick Find palette: searches every setting, dialog, and bindery workflow
 * by plain-language synonyms and jumps directly there with the shared spotlight beacon.
 */
export function CommandPalette() {
  const { t } = useI18n();
  const { toggle: toggleTheme } = useTheme();
  const studio = useStudio();
  const {
    commandPaletteOpen,
    setCommandPaletteOpen,
    structure,
    isPdfProject,
    setRibbonTab,
    setCanvasView,
    setBookOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    setRightToolPanel,
    setImagesModalOpen,
    setAssetsOpen,
    setBookshelfOpen,
    setSettingsOpen,
    setInspectorOpen,
    setInspectorTab,
    openAutoSplit,
    setExplicitSplitsOpen,
    requestTutorial,
    compileActiveVolume,
    imposeActiveVolume,
    requestExportPdf,
    downloadCalibrationSheet,
    pulseSpotlight,
  } = studio;

  const [query, setQuery] = useState('');
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  // Global Ctrl+K / Cmd+K shortcut.
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault();
        if (!commandPaletteOpen) {
          setQuery('');
          setActiveIdx(0);
        }
        setCommandPaletteOpen(!commandPaletteOpen);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [commandPaletteOpen, setCommandPaletteOpen]);

  useEffect(() => {
    if (!commandPaletteOpen) return;
    const frame = window.requestAnimationFrame(() => {
      inputRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(frame);
  }, [commandPaletteOpen]);

  const hasBook = Boolean(structure);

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

    return [
      // Book Options & Typography
      {
        id: 'direction',
        label: 'Page direction (LTR / RTL)',
        group: isPdfProject ? 'Impose' : 'Book Options',
        hint: 'Switch between left-bound and right-bound (manga / Arabic / Hebrew)',
        keywords: 'rtl ltr right to left manga arabic hebrew binding direction imposition',
        requiresBook: true,
        run: () =>
          isPdfProject
            ? goImposeOpt(
                '[data-testid="select-impose-page-direction"]',
                'Binding direction (LTR / RTL)',
              )
            : goBookOpt('[data-testid="select-page-direction"]', 'Page direction (LTR / RTL)'),
      },
      {
        id: 'folios',
        label: 'Page numbers (Folio position)',
        group: 'Book Options',
        hint: 'Bottom center, bottom outer, or top outer page numbers',
        keywords: 'page numbers folio footer pagination corner',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="select-folio-position"]', 'Folio position'),
      },
      {
        id: 'headers',
        label: 'Running headers',
        group: 'Book Options',
        hint: 'Toggle top-of-page author and chapter headers',
        keywords: 'running headers upper header top title chapter header',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="switch-headers"]', 'Running headers'),
      },
      {
        id: 'chapter-start',
        label: 'Chapter start (Recto / Next / Same page)',
        group: 'Book Options',
        hint: 'Control blank verso pages before new chapters',
        keywords: 'chapter start recto odd blank verso page break',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="select-chapter-start"]', 'Chapter start'),
      },
      {
        id: 'toc',
        label: 'Table of Contents',
        group: 'Book Options',
        hint: 'Enable and style an auto-numbered Contents section',
        keywords: 'table of contents toc index front matter',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="switch-toc-enabled"]', 'Table of Contents'),
      },
      {
        id: 'text-direction',
        label: 'Text direction (LTR / RTL)',
        group: 'Book Options',
        hint: 'Set horizontal text flow independently from binding direction (e.g. English manga)',
        keywords: 'text direction rtl ltr horizontal manga arabic hebrew',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="select-text-direction"]', 'Text direction'),
      },
      {
        id: 'widow-control',
        label: 'Widow & orphan control',
        group: 'Typeset',
        hint: 'Prevent single stranded lines at the top or bottom of a page',
        keywords: 'widow orphan control lines break paragraph',
        requiresBook: true,
        requiresEpub: true,
        run: () => goTab('typeset', '[data-testid="switch-widow-control"]', 'Widow & orphan control'),
      },
      {
        id: 'chapter-spacing',
        label: 'Chapter top & break spacing',
        group: 'Book Options',
        hint: 'Adjust vertical sink before chapter headings (mm)',
        keywords: 'chapter top space break space sink vertical spacing mm',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="input-chapter-top-space"]', 'Chapter top spacing'),
      },
      {
        id: 'drop-cap',
        label: 'Drop Caps & Scene Breaks',
        group: 'Book Options',
        hint: 'Typographic or woodcut opening initials, lines, gap, and scene dividers',
        keywords: 'drop cap woodcut initial scene break ornament fleuron lines gap',
        requiresBook: true,
        requiresEpub: true,
        run: () => goBookOpt('[data-testid="select-drop-cap"]', 'Drop Caps & Scene Breaks'),
      },
      {
        id: 'trim',
        label: 'Trim size & page margins',
        group: 'Typeset',
        hint: 'A5, Trade 6×9", Pocket, Royal, or custom mm + gutter margins',
        keywords: 'trim size a5 trade pocket royal custom mm margins inner outer gutter',
        requiresBook: true,
        requiresEpub: true,
        run: () => goTab('typeset', '[data-testid="select-trim-preset"]', 'Trim preset'),
      },
      {
        id: 'font',
        label: 'Font family, size & leading',
        group: 'Typeset',
        hint: 'Change body typeface, point size, line spacing, and indent',
        keywords: 'font typeface size pt leading line spacing indent justify hyphenate',
        requiresBook: true,
        requiresEpub: true,
        run: () => goTab('typeset', '[data-testid="select-font-family"]', 'Font family'),
      },
      {
        id: 'compile',
        label: 'Compile Book',
        group: 'Typeset',
        hint: 'Render the full print-ready reading volume and craft diagnostics',
        keywords: 'compile build render pdf book',
        requiresBook: true,
        requiresEpub: true,
        run: () => void compileActiveVolume(),
      },

      // Imposition
      {
        id: 'impose',
        label: 'Impose duplex sheets',
        group: 'Impose',
        hint: 'Fold pages onto 2-up A4 / US Letter printer signatures',
        keywords: 'impose sheets signatures folio duplex a4 letter print',
        requiresBook: true,
        run: () => {
          setRibbonTab('impose');
          void imposeActiveVolume(false);
        },
      },
      {
        id: 'rotate-sheet',
        label: 'Rotate sheet / paper orientation',
        group: 'Impose',
        hint: 'Swap sheet width and height (portrait / landscape) beside the paper size preset',
        keywords: 'rotate 90 landscape portrait orientation paper size sheet a4 letter a3',
        requiresBook: true,
        run: () => goTab('impose', '[data-testid="btn-rotate-sheet"]', 'Rotate sheet'),
      },
      {
        id: 'signatures',
        label: 'Sheets per signature & balancing',
        group: 'Impose',
        hint: 'Set signature size (sheets/sig) and avoid thin final signatures',
        keywords: 'signatures sheets per sig balance zip per signature files',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-sheets-per-sig"]', 'Sheets per signature'),
      },
      {
        id: 'blanks-flyleaves',
        label: 'Blank page placement & flyleaves',
        group: 'Impose',
        hint: 'Organize printer blanks (front, split, back) and add front/back endleaf flyleaves',
        keywords: 'blank pages placement split front back flyleaf flyleaves endleaves padding',
        requiresBook: true,
        run: () => goSigMap('[data-testid="sig-map-blank-placement"]', 'Blank pages & flyleaves'),
      },
      {
        id: 'duplex-creep',
        label: 'Duplex flip edge, creep & back alignment',
        group: 'Impose',
        hint: 'Short/long edge flip, fold creep compensation, Back X/Y shift',
        keywords: 'duplex flip short long edge creep offset alignment caliper paper thickness',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-flip-edge"]', 'Duplex flip & creep'),
      },
      {
        id: 'marks',
        label: 'Bindery marks (Fold, Trim, Collation)',
        group: 'Impose',
        hint: 'Toggle printed fold ticks, corner trim guides, and spine marks',
        keywords: 'fold marks trim marks collation marks bindery crop cut guides',
        requiresBook: true,
        run: () => goTab('impose', '[data-testid="switch-trim-marks"]', 'Bindery marks'),
      },
      {
        id: 'impose-format',
        label: 'Folding format (Folio / Quarto / Octavo / Sextodecimo)',
        group: 'Impose',
        hint: 'Switch between 2-up Folio (4 pp/sh), 4-up Quarto (8 pp/sh), 8-up Octavo (16 pp/sh), and 16-up Sextodecimo (32 pp/sh)',
        keywords: 'folio quarto octavo sextodecimo 16mo 2-up 4-up 8-up 16-up fold format bookbinder',
        requiresBook: true,
        run: () => goTab('impose', '[data-testid="select-impose-format"]', 'Folding format'),
      },
      {
        id: 'sewing-marks',
        label: 'Sewing marks & kettle stitches (tapes)',
        group: 'Impose',
        hint: 'Add needle-station guides and paired linen-tape holes along signature folds',
        keywords: 'sewing marks kettle stitch needle stations holes linen tapes punch cradle',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-sewing-mode"]', 'Sewing marks'),
      },
      {
        id: 'manual-duplex',
        label: 'Manual duplex / single-sided printer mode',
        group: 'Impose',
        hint: 'Print all fronts then all backs (with optional reversed back stack), or fronts/backs only',
        keywords: 'manual duplex single sided fronts only backs only reverse stack simplex',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-duplex-mode"]', 'Duplex print mode'),
      },
      {
        id: 'custom-signatures',
        label: 'Custom signature schedule & presets',
        group: 'Impose',
        hint: 'Single booklet, perfect bound, or explicit sheet counts like 4, 4, 3',
        keywords: 'custom signatures booklet perfect bound schedule sheets per sig',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-custom-signatures"]', 'Custom signatures'),
      },
      {
        id: 'scaling-margin',
        label: 'Page scaling (1:1 / Fit) & sheet margin',
        group: 'Impose',
        hint: 'Proportional Fit scaling, spine-aligned vs centered placement, outer sheet margin',
        keywords: 'scaling fit proportional margin sheet border positioning centered spine',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-scaling-mode"]', 'Page scaling'),
      },
      {
        id: 'source-rotation',
        label: 'Rotate source pages (PDF)',
        group: 'Impose',
        hint: 'Turn imported PDF pages 90° before placing them, e.g. landscape pages on portrait cells',
        keywords: 'rotate source pages 90 calendar landscape top binding pdf',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="select-source-rotation"]', 'Source rotation'),
      },
      {
        id: 'page-range',
        label: 'Source page range (test print / reprint)',
        group: 'Impose',
        hint: 'Impose only selected pages (e.g. 1-16) for quick physical test signatures',
        keywords: 'page range subset test print reprint partial signature',
        requiresBook: true,
        run: () => goImposeOpt('[data-testid="input-page-range"]', 'Page range'),
      },
      {
        id: 'calibration',
        label: 'Download Calibration Sheet',
        group: 'Impose',
        hint: 'Download a test sheet PDF to measure front/back duplex offset',
        keywords: 'calibration sheet printer test alignment ruler',
        run: () => void downloadCalibrationSheet(),
      },
      {
        id: 'download-sheets',
        label: 'Download Imposed Sheets PDF',
        group: 'Impose',
        hint: 'Save print-ready duplex folio sheets PDF',
        keywords: 'download print imposed sheets pdf export',
        requiresBook: true,
        run: () => requestExportPdf('imposed'),
      },

      // Edit & Illustrations
      {
        id: 'smart-typography',
        label: 'Smart Typography (curly quotes & dashes)',
        group: 'Edit',
        hint: 'Preview and curl straight quotes, apostrophes, and em-dashes',
        keywords: 'smart typography curly quotes dashes apostrophes cleanup',
        requiresBook: true,
        requiresEpub: true,
        run: () => {
          setRibbonTab('edit');
          setRightToolPanel('smart');
        },
      },
      {
        id: 'find-replace',
        label: 'Find & Replace text',
        group: 'Edit',
        hint: 'Search and replace across one chapter or the whole book',
        keywords: 'find replace search text edit typo',
        requiresBook: true,
        requiresEpub: true,
        run: () => {
          setRibbonTab('edit');
          setRightToolPanel('find');
        },
      },
      {
        id: 'illustrations',
        label: 'Illustrations Studio (DPI, B&W, Plate)',
        group: 'Edit',
        hint: 'Preview images on the page, adjust grayscale, width, and contrast',
        keywords: 'illustrations images pictures dpi grayscale b&w plate contrast brightness',
        requiresBook: true,
        requiresEpub: true,
        run: () => setImagesModalOpen(true),
      },
      {
        id: 'text-view',
        label: 'Edit Chapter Text view',
        group: 'Views',
        hint: 'Edit or delete individual paragraphs in the manuscript',
        keywords: 'text edit manuscript paragraphs blocks',
        requiresBook: true,
        requiresEpub: true,
        run: () => {
          setRibbonTab('edit');
          setCanvasView('edit');
        },
      },

      // Structure
      {
        id: 'auto-split',
        label: 'Auto-Split into physical volumes',
        group: 'Structure',
        hint: 'Divide thick books at chapter boundaries into bindable volumes',
        keywords: 'auto split volumes thick oversize multi book',
        requiresBook: true,
        requiresEpub: true,
        run: () => openAutoSplit(),
      },
      {
        id: 'explicit-splits',
        label: 'Edit Physical Splits',
        group: 'Structure',
        hint: 'Manually assign chapters to physical volumes',
        keywords: 'explicit splits manual volumes chapters',
        requiresBook: true,
        requiresEpub: true,
        run: () => setExplicitSplitsOpen(true),
      },
      {
        id: 'rename-node',
        label: 'Rename or reclassify chapter',
        group: 'Structure',
        hint: 'Edit selected chapter title or mark as front/back matter',
        keywords: 'rename chapter title kind front matter back matter boilerplate',
        requiresBook: true,
        requiresEpub: true,
        run: () => goTab('structure', '[data-testid="ribbon-rename-node"]', 'Rename chapter'),
      },
      {
        id: 'group-nodes',
        label: 'Group chapters into Part / Volume',
        group: 'Structure',
        hint: 'Organize literary chapters under a container heading',
        keywords: 'group chapters part volume book container organize',
        requiresBook: true,
        requiresEpub: true,
        run: () => goTab('structure', '[data-testid="ribbon-group-nodes"]', 'Group nodes'),
      },

      // File, Assets & Studio
      {
        id: 'reading-pdf',
        label: 'Download Reading PDF',
        group: 'File',
        hint: 'Export sequential single-page PDF for screen reading',
        keywords: 'reading pdf export download single page',
        requiresBook: true,
        requiresEpub: true,
        run: () => requestExportPdf('reading'),
      },
      {
        id: 'assets',
        label: 'Fonts, Woodcut Initials & Ornaments',
        group: 'File',
        hint: 'Add custom .ttf/.otf fonts, drop-cap initials, and scene ornaments',
        keywords: 'fonts ornaments woodcut initials assets ttf otf fleuron bulk upload',
        run: () => setAssetsOpen(true),
      },
      {
        id: 'chapter-overrides',
        label: 'Per-chapter typography overrides',
        group: 'Craft Inspector',
        hint: 'Adjust leading, tracking, or woodcut initial on a single chapter',
        keywords: 'chapter override leading tracking drop cap initial nudge fine tune',
        requiresBook: true,
        requiresEpub: true,
        run: () => {
          setInspectorTab('overrides');
          setInspectorOpen(true);
        },
      },
      {
        id: 'bookshelf',
        label: 'Local Bookshelf & Checkpoints',
        group: 'File',
        hint: 'Save and restore project snapshots',
        keywords: 'bookshelf save checkpoints restore project',
        run: () => setBookshelfOpen(true),
      },
      {
        id: 'inspector',
        label: 'Craft Inspector (health & warnings)',
        group: 'Diagnostics',
        hint: 'Inspect short trailing pages, widows, low DPI, and binding warnings',
        keywords: 'craft inspector health report widows orphans short pages warnings dpi',
        requiresBook: true,
        run: () => {
          setInspectorTab('warnings');
          setInspectorOpen(true);
        },
      },
      {
        id: 'tutorial',
        label: 'Start Guided Tutorial',
        group: 'Help',
        hint: 'Open The Little Gingerbread Man and walk through the studio',
        keywords: 'tutorial tour walkthrough guide sample book gingerbread',
        run: () => requestTutorial(),
      },
      {
        id: 'theme',
        label: 'Switch Light / Dark theme',
        group: 'Settings',
        hint: 'Toggle studio appearance',
        keywords: 'theme dark light mode appearance',
        run: () => toggleTheme(),
      },
      {
        id: 'settings',
        label: 'Studio Settings & Diagnostics',
        group: 'Settings',
        hint: 'Theme, language, Local MCP address, diagnostic report, updates',
        keywords: 'settings diagnostics bug report mcp updates version language',
        run: () => setSettingsOpen(true),
      },
    ];
  }, [
    isPdfProject,
    setRibbonTab,
    setBookOptionsOpen,
    setImposeOptionsOpen,
    setSignaturesDialogOpen,
    setRightToolPanel,
    setImagesModalOpen,
    setCanvasView,
    openAutoSplit,
    setExplicitSplitsOpen,
    requestExportPdf,
    setAssetsOpen,
    setBookshelfOpen,
    setInspectorTab,
    setInspectorOpen,
    requestTutorial,
    toggleTheme,
    setSettingsOpen,
    compileActiveVolume,
    imposeActiveVolume,
    downloadCalibrationSheet,
    pulseSpotlight,
  ]);

  const filtered = useMemo(() => {
    const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
    return commands.filter((cmd) => {
      if (cmd.requiresBook && !hasBook) return false;
      if (cmd.requiresEpub && isPdfProject) return false;
      if (terms.length === 0) return true;
      const hay = `${cmd.label} ${cmd.group} ${cmd.hint} ${cmd.keywords}`.toLowerCase();
      return terms.every((term) => hay.includes(term));
    });
  }, [commands, query, hasBook, isPdfProject]);

  const clampedIdx = Math.min(activeIdx, Math.max(0, filtered.length - 1));

  const runItem = (item: CommandItem | undefined) => {
    if (!item) return;
    setCommandPaletteOpen(false);
    item.run();
  };

  return (
    <QDialog
      open={commandPaletteOpen}
      onOpenChange={(open) => {
        if (open) {
          setQuery('');
          setActiveIdx(0);
        }
        setCommandPaletteOpen(open);
      }}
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
          aria-label={t('palette.placeholder')}
          data-testid="command-palette-input"
          className={styles.paletteInput}
          onChange={(e) => {
            setQuery(e.target.value);
            setActiveIdx(0);
          }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') {
              e.preventDefault();
              setActiveIdx((i) => Math.min(filtered.length - 1, i + 1));
            } else if (e.key === 'ArrowUp') {
              e.preventDefault();
              setActiveIdx((i) => Math.max(0, i - 1));
            } else if (e.key === 'Enter') {
              e.preventDefault();
              runItem(filtered[clampedIdx]);
            }
          }}
        />
      </div>

      <div className={styles.paletteList} role="listbox" aria-label={t('palette.title')}>
        {filtered.length === 0 ? (
          <div className={styles.paletteEmpty}>{t('palette.empty')}</div>
        ) : (
          filtered.map((item, idx) => (
            <button
              key={item.id}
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
