import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  BookPages,
  Check,
  Code2,
  Image as ImageIcon,
  Link2,
  Pencil,
  Scissors,
  Trash2,
  TriangleAlert,
  Undo2,
  X,
} from '@/ui/icons';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import { createPortal } from 'react-dom';
import { humanizeMarkupError } from '@/client/humanizeError';
import type { BlockAlignPatch, PlainSpanKind, ReadableBlock, TextFormat } from '@/client/types';
import { QuickFindBar } from '@/features/editReview';
import { SAMPLE_MANIFEST } from '@/features/tutorial/manifest';
import { type MessageKey, useI18n } from '@/i18n';
import { remapDeletedBlockKey } from '@/state/store/runtimeHelpers';
import { findNodeSummary, nodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  QButton,
  QCheckbox,
  QSegmentedControl,
  QTextarea,
  scrollElementIntoContainer,
  usePhoneLayout,
} from '@/ui';
import studioStyles from '@/components/studio.module.css';
import { InlineRuns } from './InlineRuns';
import { preformattedEditFormat, preformattedEditorText } from './preformattedText';
import { alignAttr, headingClass, ReadOnlyBlockContent } from './ReadOnlyBlockContent';
import {
  chapterHasCjk,
  findRichInlineKinds,
  findTouchedPlainSpans,
  shouldShowBrowserCjkHint,
} from './textViewCues';
import styles from './TextEditView.module.css';

const EDITABLE_KINDS = new Set(['paragraph', 'heading', 'preformatted']);
// Headings are left out: the engine already keeps every subheading with the text below it.
const KEEP_WITH_NEXT_KINDS = new Set(['paragraph', 'preformatted', 'scene_break', 'image']);

let phoneKeyBarHostEl: HTMLElement | null = null;
const phoneKeyBarHostListeners = new Set<() => void>();

/** Ref callback registered on App's `#q-phone-keybar-host` slot so TextEditView portals synchronously. */
export function setPhoneKeyBarHostEl(el: HTMLElement | null): void {
  if (phoneKeyBarHostEl === el) return;
  phoneKeyBarHostEl = el;
  for (const listener of phoneKeyBarHostListeners) listener();
}

function subscribePhoneKeyBarHost(listener: () => void): () => void {
  phoneKeyBarHostListeners.add(listener);
  return () => {
    phoneKeyBarHostListeners.delete(listener);
  };
}

function getPhoneKeyBarHostSnapshot(): HTMLElement | null {
  return phoneKeyBarHostEl;
}

type MarkupToolId = 'b' | 'i' | 'sup' | 'sub' | 'br' | 'fn' | 'ruby';

interface MarkupToolDef {
  id: MarkupToolId;
  face: string;
  label: string;
  tip: string;
}

function MarkupFormatButtons({
  tools,
  effectiveFormat,
  isDirty,
  hasActiveSelection,
  dirtyTip,
  rubyNeedsSelTip,
  nodeId,
  blockIndex,
  onTrigger,
}: {
  tools: readonly MarkupToolDef[];
  effectiveFormat: TextFormat;
  isDirty: boolean;
  hasActiveSelection: boolean;
  dirtyTip: string;
  rubyNeedsSelTip: string;
  nodeId: number;
  blockIndex: number;
  onTrigger: (tool: MarkupToolId) => void;
}) {
  return (
    <>
      {tools.map((tool) => {
        const rubyNeedsSel =
          tool.id === 'ruby' && effectiveFormat === 'markup' && !hasActiveSelection;
        const disabled = (effectiveFormat === 'plain' && isDirty) || rubyNeedsSel;
        const tip =
          effectiveFormat === 'plain' && isDirty
            ? dirtyTip
            : rubyNeedsSel
              ? rubyNeedsSelTip
              : tool.tip;
        return (
          <QButton
            key={tool.id}
            variant="ghost"
            size="xs"
            disabled={disabled}
            ariaLabel={tool.label}
            title={tip}
            testId={`block-fmt-${tool.id}-${nodeId}-${blockIndex}`}
            onClick={() => onTrigger(tool.id)}
          >
            <span
              className={
                tool.id === 'b'
                  ? styles.fmtBold
                  : tool.id === 'i'
                    ? styles.fmtItalic
                    : undefined
              }
            >
              {tool.face}
            </span>
          </QButton>
        );
      })}
    </>
  );
}

const NODE_KIND_KEYS: Record<string, MessageKey> = {
  front_matter: 'structure.kind.front_matter',
  part: 'structure.kind.part',
  volume: 'structure.kind.volume',
  book: 'structure.kind.book',
  chapter: 'structure.kind.chapter',
  back_matter: 'structure.kind.back_matter',
};

const BLOCK_KIND_KEYS: Record<string, MessageKey> = {
  paragraph: 'edit.blockKind.paragraph',
  heading: 'edit.blockKind.heading',
  preformatted: 'edit.blockKind.preformatted',
};

const SPAN_KIND_KEYS: Record<PlainSpanKind, MessageKey> = {
  footnote: 'edit.richInline.footnote',
  ruby: 'edit.richInline.ruby',
  line_break: 'edit.richInline.lineBreak',
};

/**
 * The format a block edits in and its unedited editor text in that format. `picked` is the
 * format the writer chose for this block, if any. Preformatted text follows
 * `preformattedEditFormat`, and in markup shows its lines as newlines.
 */
function blockEditBaseline(
  block: ReadableBlock,
  picked: TextFormat | undefined,
  defaultFormat: TextFormat,
): { format: TextFormat; markupBaseline: string; baseline: string } {
  const isPreformatted = block.kind === 'preformatted';
  const format: TextFormat = isPreformatted
    ? preformattedEditFormat(block, picked)
    : (picked ?? defaultFormat);
  const markup = block.markup ?? block.text;
  const markupBaseline = isPreformatted ? preformattedEditorText(markup) : markup;
  return { format, markupBaseline, baseline: format === 'markup' ? markupBaseline : block.text };
}

/** Computes the scroll offset placing `blockIndex` cleanly below the top padding, or null if unloaded. */
function computeSyncedBlockTop(stage: HTMLDivElement, blockIndex: number): number | null {
  if (blockIndex <= 0) return 0;
  const el = stage.querySelector<HTMLElement>(`[data-block-index="${blockIndex}"]`);
  if (!el) return null;
  const stageRect = stage.getBoundingClientRect();
  const elRect = el.getBoundingClientRect();
  return Math.max(0, elRect.top - stageRect.top + stage.scrollTop - 16);
}

/** Renders a translated template with its one `{slot}` placeholder filled by bold text. */
function withStrong(template: string, slot: string, strong: string) {
  const [before, after = ''] = template.split(`{${slot}}`);
  return (
    <>
      {before}
      <strong>{strong}</strong>
      {after}
    </>
  );
}

/** Formats a short feature list using the active locale's conjunction list style. */
function formatFeatureList(items: string[], locale: string): string {
  if (items.length <= 1) return items[0] ?? '';
  try {
    return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(items);
  } catch {
    return items.join(', ');
  }
}

export function TextEditView({
  dismissedCjkHintKey = null,
  onDismissCjkHint,
}: {
  dismissedCjkHintKey?: string | null;
  onDismissCjkHint?: (key: string) => void;
} = {}) {
  const { t, locale, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    runtime,
    canTypeset,
    diagnostics,
    chapterPreview,
    structure,
    selectedNodeId,
    activeChapter,
    volumeSettings,
    focusedBlock,
    pendingTextScrollBlock,
    projectGen,
    textSelection,
    textDrafts,
    textEditFormat,
    textBlockErrors,
    activeChapterMarks,
    tutorialStep,
    setTextDraft,
    setTextEditFormat,
    clearTextBlockError,
    setTextScrollTop,
    setTextReadingBlock,
    clearPendingTextScroll,
    setTextSelection,
    markFocusedBlockScrolled,
    setImagesModalOpen,
    setAssetsOpen,
    setPageDesignTarget,
    patchEditTool,
    editBlock,
    deleteBlock,
    deleteBlocks,
    splitChapterAtHeading,
    structuralBusy,
    toggleKeepWithNext,
    loadMoreBlocks,
    images,
    editPeeking,
    inspectorPeekActive,
    setPhoneKeyBarActive,
    reviewPanel,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    canTypeset: s.capabilities.can_typeset,
    diagnostics: s.diagnostics,
    chapterPreview: s.chapterPreview,
    structure: s.structure,
    selectedNodeId: s.selectedNodeId,
    activeChapter: s.activeChapter,
    volumeSettings: s.volumeSettings,
    focusedBlock: s.focusedBlock,
    pendingTextScrollBlock: s.pendingTextScrollBlock,
    projectGen: s.projectGen,
    textSelection: s.textSelection,
    textDrafts: s.textDrafts,
    textEditFormat: s.textEditFormat,
    textBlockErrors: s.textBlockErrors,
    activeChapterMarks: s.editTool.activeChapterMarks,
    tutorialStep: s.tutorialStep,
    setTextDraft: s.setTextDraft,
    setTextEditFormat: s.setTextEditFormat,
    clearTextBlockError: s.clearTextBlockError,
    setTextScrollTop: s.setTextScrollTop,
    setTextReadingBlock: s.setTextReadingBlock,
    clearPendingTextScroll: s.clearPendingTextScroll,
    setTextSelection: s.setTextSelection,
    markFocusedBlockScrolled: s.markFocusedBlockScrolled,
    setImagesModalOpen: s.setImagesModalOpen,
    setAssetsOpen: s.setAssetsOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    patchEditTool: s.patchEditTool,
    editBlock: s.editBlock,
    deleteBlock: s.deleteBlock,
    deleteBlocks: s.deleteBlocks,
    splitChapterAtHeading: s.splitChapterAtHeading,
    structuralBusy: s.structuralBusy,
    toggleKeepWithNext: s.toggleKeepWithNext,
    loadMoreBlocks: s.loadMoreBlocks,
    images: s.images,
    editPeeking: s.rightToolPanel !== null && s.editTool.peeking,
    reviewPanel: s.rightToolPanel,
    inspectorPeekActive: s.inspectorPeek !== null,
    setPhoneKeyBarActive: s.setPhoneKeyBarActive,
  }));

  // While a review (Smart Typography or Find & Replace) is open, Text view shows the chapter as
  // the changes leave it (After) or as it is (Now). Each opening starts on that review's default.
  const resultViewDefault = reviewPanel === 'find' ? 'now' : 'after';
  const [resultView, setResultView] = useState<'now' | 'after'>(resultViewDefault);
  const [resultViewPanel, setResultViewPanel] = useState(reviewPanel);
  if (resultViewPanel !== reviewPanel) {
    setResultViewPanel(reviewPanel);
    setResultView(resultViewDefault);
  }
  const showResult = reviewPanel !== null && resultView === 'after';

  const isPhone = usePhoneLayout();
  const keyBarHost = useSyncExternalStore(
    subscribePhoneKeyBarHost,
    getPhoneKeyBarHostSnapshot,
    () => null,
  );

  const selectedContainer = useMemo(() => {
    if (!structure || selectedNodeId === null) return null;
    const node = findNodeSummary(structure.tree, selectedNodeId);
    return node && node.children.length > 0 ? node : null;
  }, [structure, selectedNodeId]);

  const chapterNodeId = activeChapter?.node_id ?? null;
  const selectedIndices = useMemo(
    () =>
      new Set(textSelection && textSelection.nodeId === chapterNodeId ? textSelection.indices : []),
    [textSelection, chapterNodeId],
  );
  const [activeBlockKey, setActiveBlockKey] = useState<string | null>(null);
  const [blockFormatOverrides, setBlockFormatOverrides] = useState<Record<string, TextFormat>>({});
  const [plainEnterErrorKey, setPlainEnterErrorKey] = useState<string | null>(null);
  const [selectionState, setSelectionState] = useState<{ key: string; hasSelection: boolean }>({
    key: '',
    hasSelection: false,
  });
  const [mobileFormatOpenKey, setMobileFormatOpenKey] = useState<string | null>(null);
  const activeChapterHasCjk = useMemo(() => chapterHasCjk(activeChapter), [activeChapter]);

  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const pendingDeleteRemapRef = useRef<{
    nodeId: number;
    deletedIndices: number[];
    prevChapter: typeof activeChapter;
  } | null>(null);

  const applyDeleteRemap = useCallback((deletedNodeId: number, deletedIndices: number[]) => {
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const remapKey = (key: string) =>
      remapDeletedBlockKey(key, deletedNodeId, sortedDeleted, deletedSet);
    setActiveBlockKey((cur) => (cur ? remapKey(cur) : null));
    setBlockFormatOverrides((prev) => {
      const next: Record<string, TextFormat> = {};
      let changed = false;
      for (const [k, v] of Object.entries(prev)) {
        const mapped = remapKey(k);
        if (mapped !== k) changed = true;
        if (mapped !== null) next[mapped] = v;
      }
      return changed ? next : prev;
    });
  }, []);

  useLayoutEffect(() => {
    const pending = pendingDeleteRemapRef.current;
    if (
      !pending ||
      activeChapter === pending.prevChapter ||
      activeChapter?.node_id !== pending.nodeId
    ) {
      return;
    }
    pendingDeleteRemapRef.current = null;
    applyDeleteRemap(pending.nodeId, pending.deletedIndices);
  }, [activeChapter, applyDeleteRemap]);

  const splittingRef = useRef(false);
  const hasAnyDraft = Object.keys(textDrafts).length > 0;
  const splitTip = hasAnyDraft ? t('structure.saveDraftsFirst') : t('edit.splitChapterTip');
  const runSplitAtHeading = async (nodeId: number, blockIndex: number) => {
    if (splittingRef.current) return;
    splittingRef.current = true;
    try {
      const ok = await splitChapterAtHeading(nodeId, blockIndex);
      if (ok) setActiveBlockKey(null);
    } finally {
      splittingRef.current = false;
    }
  };

  const runDelete = async (deletedIndices: number[], remove: () => Promise<unknown>) => {
    if (deletingRef.current) return;
    deletingRef.current = true;
    setDeleting(true);
    const deletedNodeId = activeChapter?.node_id ?? null;
    if (deletedNodeId !== null) {
      pendingDeleteRemapRef.current = {
        nodeId: deletedNodeId,
        deletedIndices,
        prevChapter: activeChapter,
      };
    }
    try {
      await remove();
      if (deletedNodeId === null) {
        setActiveBlockKey(null);
      }
    } finally {
      pendingDeleteRemapRef.current = null;
      deletingRef.current = false;
      setDeleting(false);
    }
  };
  const stageRef = useRef<HTMLDivElement | null>(null);
  const textDraftsRef = useRef(textDrafts);
  useEffect(() => {
    textDraftsRef.current = textDrafts;
  }, [textDrafts]);

  const openBlockEditor = useCallback((nodeId: number, blockIndex: number) => {
    const key = `${nodeId}:${blockIndex}`;
    setActiveBlockKey(key);
    setPlainEnterErrorKey(null);
    window.requestAnimationFrame(() => {
      const ta = stageRef.current?.querySelector<HTMLTextAreaElement>(
        `[data-testid="block-editor-${nodeId}-${blockIndex}"]`,
      );
      ta?.focus();
    });
  }, []);

  const scrollTopRef = useRef(0);
  const programmaticScrollRef = useRef(false);
  const programmaticScrollRafRef = useRef<number | null>(null);

  const setStageScrollProgrammatic = useCallback((stage: HTMLDivElement, top: number) => {
    programmaticScrollRef.current = true;
    stage.scrollTop = top;
    scrollTopRef.current = stage.scrollTop;
    if (programmaticScrollRafRef.current !== null) {
      window.cancelAnimationFrame(programmaticScrollRafRef.current);
    }
    programmaticScrollRafRef.current = window.requestAnimationFrame(() => {
      programmaticScrollRafRef.current = null;
      programmaticScrollRef.current = false;
    });
  }, []);

  useEffect(() => {
    return () => {
      if (programmaticScrollRafRef.current !== null) {
        window.cancelAnimationFrame(programmaticScrollRafRef.current);
        programmaticScrollRafRef.current = null;
      }
    };
  }, []);

  useLayoutEffect(() => {
    if (chapterNodeId === null) return;
    const state = storeApi.getState();
    const pending = state.pendingTextScrollBlock;
    if (pending && pending.nodeId === chapterNodeId && stageRef.current) {
      const targetTop = computeSyncedBlockTop(stageRef.current, pending.blockIndex);
      if (targetTop !== null) {
        setStageScrollProgrammatic(stageRef.current, targetTop);
        clearPendingTextScroll(pending.token);
      }
    } else {
      const saved = state.textScrollTops[chapterNodeId] ?? 0;
      if (stageRef.current) setStageScrollProgrammatic(stageRef.current, saved);
      else scrollTopRef.current = saved;
    }
    return () => setTextScrollTop(projectGen, chapterNodeId, scrollTopRef.current);
  }, [
    chapterNodeId,
    projectGen,
    storeApi,
    setTextScrollTop,
    clearPendingTextScroll,
    setStageScrollProgrammatic,
  ]);

  useLayoutEffect(() => {
    if (
      !pendingTextScrollBlock ||
      !activeChapter ||
      activeChapter.node_id !== pendingTextScrollBlock.nodeId
    ) {
      return;
    }
    if (focusedBlock && !focusedBlock.scrolled && focusedBlock.nodeId === activeChapter.node_id) {
      clearPendingTextScroll(pendingTextScrollBlock.token);
      return;
    }
    if (stageRef.current) {
      const targetTop = computeSyncedBlockTop(stageRef.current, pendingTextScrollBlock.blockIndex);
      if (targetTop !== null) {
        setStageScrollProgrammatic(stageRef.current, targetTop);
        clearPendingTextScroll(pendingTextScrollBlock.token);
      }
    }
  }, [
    pendingTextScrollBlock,
    activeChapter,
    focusedBlock,
    clearPendingTextScroll,
    setStageScrollProgrammatic,
  ]);

  useEffect(() => {
    if (
      !focusedBlock ||
      focusedBlock.scrolled ||
      !activeChapter ||
      activeChapter.node_id !== focusedBlock.nodeId
    ) {
      return;
    }
    const id = window.requestAnimationFrame(() => {
      const el = document.querySelector(
        `[data-testid="block-card-${focusedBlock.nodeId}-${focusedBlock.blockIndex}"]`,
      );
      if (el) {
        scrollElementIntoContainer(el, {
          block: 'center',
          behavior: 'smooth',
          container: stageRef.current,
        });
      }
      markFocusedBlockScrolled(focusedBlock.token);
    });
    return () => window.cancelAnimationFrame(id);
  }, [focusedBlock, activeChapter, markFocusedBlockScrolled]);

  const handleMarkClick = useCallback(
    (key: string) => {
      patchEditTool({ currentOccurrenceKey: key });
    },
    [patchEditTool],
  );

  const phoneKeyBarKey = useMemo(() => {
    if (!isPhone || !activeChapter) return null;
    if (activeBlockKey) {
      const matched = activeChapter.blocks.find(
        (b) => EDITABLE_KINDS.has(b.kind) && `${activeChapter.node_id}:${b.index}` === activeBlockKey,
      );
      if (matched) return activeBlockKey;
    }
    // While peeking from Review or Craft Inspector, let the 36px PhoneReturnBar own the bottom
    // slot unless the user actively opened/focused a block editor (`activeBlockKey !== null`).
    if (editPeeking || inspectorPeekActive) return null;
    for (const block of activeChapter.blocks) {
      if (!EDITABLE_KINDS.has(block.kind)) continue;
      const key = `${activeChapter.node_id}:${block.index}`;
      const draft = textDrafts[key];
      const { baseline: base } = blockEditBaseline(
        block,
        draft?.format ?? blockFormatOverrides[key],
        textEditFormat,
      );
      const dirty = draft !== undefined && draft.value !== base;
      const hasErr = (textBlockErrors[key] ?? null) !== null || plainEnterErrorKey === key;
      if (dirty || hasErr) return key;
    }
    return null;
  }, [
    isPhone,
    activeChapter,
    activeBlockKey,
    editPeeking,
    inspectorPeekActive,
    textDrafts,
    blockFormatOverrides,
    textEditFormat,
    textBlockErrors,
    plainEnterErrorKey,
  ]);

  useEffect(() => {
    setPhoneKeyBarActive(phoneKeyBarKey !== null);
  }, [phoneKeyBarKey, setPhoneKeyBarActive]);

  useEffect(() => {
    return () => setPhoneKeyBarActive(false);
  }, [setPhoneKeyBarActive]);

  if (!activeChapter) {
    return (
      <div className={studioStyles.canvasStage}>
        <p style={{ color: 'var(--q-ink-muted)' }}>{t('edit.selectChapterPrompt')}</p>
      </div>
    );
  }

  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  const sceneBreakGlyph = volumeSettings?.layout.scene_break_glyph ?? '* * *';
  const footnoteLabel = t('edit.footnoteBadge');
  const imageByAsset = new Map(images.map((img) => [img.asset_id, img]));
  const keepWithNextSet = new Set(
    volumeSettings?.layout.keep_with_next_blocks?.[String(activeChapter.node_id)] ?? [],
  );

  const chapterPreviewWarnings =
    chapterPreview && chapterPreview.node_id === activeChapter.node_id
      ? chapterPreview.structured_warnings
      : null;
  const compiledWarnings = diagnostics?.structured_warnings ?? null;
  const volumePreviewWarnings = chapterPreview?.structured_warnings ?? null;
  const cjkWarningSignature = (
    chapterPreviewWarnings ??
    compiledWarnings ??
    volumePreviewWarnings ??
    []
  )
    .filter((w) => w.code === 'missing_glyphs')
    .map((w) =>
      w.detail?.kind === 'missing_glyphs'
        ? `${w.detail.distinct_count}:${w.detail.samples}`
        : w.message,
    )
    .join('|');
  const cjkHintKey = `${projectGen}:${cjkWarningSignature}`;
  const showCjkFallbackHint =
    dismissedCjkHintKey !== cjkHintKey &&
    shouldShowBrowserCjkHint({
      runtimeMode: runtime?.mode,
      canTypeset,
      chapterHasCjk: activeChapterHasCjk,
      chapterPreviewWarnings,
      compiledWarnings,
      volumePreviewWarnings,
    });

  const toggleSelect = (nodeId: number, idx: number, checked: boolean) => {
    const next = new Set(selectedIndices);
    if (checked) next.add(idx);
    else next.delete(idx);
    setTextSelection({ nodeId, indices: [...next].sort((a, b) => a - b) });
  };

  const toggleHeaderMarkupMode = () => {
    const next: TextFormat = textEditFormat === 'markup' ? 'plain' : 'markup';
    setTextEditFormat(next);
    setBlockFormatOverrides({});
    setPlainEnterErrorKey(null);
  };

  const markupTools: Array<{
    id: MarkupToolId;
    face: string;
    label: string;
    tip: string;
  }> = [
    { id: 'b', face: 'B', label: t('edit.fmt.bold'), tip: t('edit.fmt.boldTip') },
    { id: 'i', face: 'I', label: t('edit.fmt.italic'), tip: t('edit.fmt.italicTip') },
    { id: 'sup', face: 'x²', label: t('edit.fmt.sup'), tip: t('edit.fmt.supTip') },
    { id: 'sub', face: 'x₂', label: t('edit.fmt.sub'), tip: t('edit.fmt.subTip') },
    { id: 'br', face: '↵', label: t('edit.fmt.lineBreak'), tip: t('edit.fmt.lineBreakTip') },
    { id: 'fn', face: t('edit.footnoteBadge'), label: t('edit.fmt.footnote'), tip: t('edit.fmt.footnoteTip') },
    { id: 'ruby', face: t('edit.fmt.rubyFace'), label: t('edit.fmt.ruby'), tip: t('edit.fmt.rubyTip') },
  ];

  return (
    <div className={styles.textViewShell} data-testid="text-edit-view">
      <div className={styles.edTextHead}>
        <div className={styles.editorContainer}>
          {selectedContainer && (
            <div className={`${studioStyles.banner} ${studioStyles.inlineBanner}`}>
              <span>
                {withStrong(t('edit.dividerBanner'), 'title', nodeDisplayTitle(selectedContainer))}
              </span>
              <QButton
                variant="secondary"
                size="xs"
                icon={<BookPages size={13} />}
                title={t('tip.bookPages')}
                onClick={() =>
                  setPageDesignTarget({
                    kind: 'divider_page',
                    nodeId: selectedContainer.id,
                    title: nodeDisplayTitle(selectedContainer),
                  })
                }
              >
                {t('pageDesign.dialogTitle')}
              </QButton>
            </div>
          )}

          <div className={styles.editorHeader} data-sticky-header="">
            <h2 className={styles.editorTitle} title={nodeDisplayTitle(activeChapter)}>
              {nodeDisplayTitle(activeChapter)}
            </h2>
            <span className={styles.editorMeta}>
              {t('edit.chapterMeta', {
                id: activeChapter.node_id,
                kind: NODE_KIND_KEYS[activeChapter.kind]
                  ? t(NODE_KIND_KEYS[activeChapter.kind])
                  : activeChapter.kind,
                words: formatNumber(activeChapter.word_count, 0),
              })}
            </span>

            <div className={styles.editorHeaderActions}>
              {reviewPanel !== null && (
                <span data-q-tip={t('edit.resultViewTip')}>
                  <QSegmentedControl
                    value={resultView}
                    onChange={setResultView}
                    options={[
                      { value: 'now', label: t('edit.resultViewNow') },
                      { value: 'after', label: t('edit.resultViewAfter') },
                    ]}
                    ariaLabel={t('edit.resultView')}
                    testId="text-result-view"
                  />
                </span>
              )}
              <QButton
                variant={textEditFormat === 'markup' ? 'secondary' : 'ghost'}
                size="xs"
                pressed={textEditFormat === 'markup'}
                icon={<Code2 size={13} />}
                title={t('edit.markupModeTip')}
                testId="btn-toggle-markup-mode"
                onClick={toggleHeaderMarkupMode}
              >
                {t('edit.markupMode')}
              </QButton>

              {selectedIndices.size > 0 && (
                <QButton
                  variant="danger"
                  size="xs"
                  icon={<Trash2 size={13} />}
                  disabled={deleting}
                  testId="btn-delete-selected-blocks"
                  onClick={() => {
                    const indices = Array.from(selectedIndices);
                    void runDelete(indices, () => deleteBlocks(activeChapter.node_id, indices));
                  }}
                >
                  {t('edit.deleteSelectedBlocks')} ({selectedIndices.size})
                </QButton>
              )}
            </div>
          </div>

          {showCjkFallbackHint && (
            <div
              className={`${studioStyles.banner} ${studioStyles.inlineBanner} ${styles.msCjkHint}`}
              role="note"
              data-testid="text-cjk-fallback-hint"
            >
              <span>{t('edit.cjkFallbackHint')}</span>
              <div className={studioStyles.ribbonRow}>
                <QButton
                  variant="secondary"
                  size="xs"
                  testId="btn-text-cjk-add-font"
                  onClick={() => setAssetsOpen(true)}
                >
                  {t('glyphBanner.addFont')}
                </QButton>
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<X size={13} />}
                  ariaLabel={t('oversize.dismiss')}
                  onClick={() => onDismissCjkHint?.(cjkHintKey)}
                />
              </div>
            </div>
          )}

          <QuickFindBar />
        </div>
      </div>

      <div
        ref={stageRef}
        className={`${studioStyles.canvasStage} ${styles.manuscriptStage}`}
        data-testid="text-edit-scroll"
        onScroll={(e) => {
          const stage = e.currentTarget;
          scrollTopRef.current = stage.scrollTop;
          if (programmaticScrollRef.current) return;
          const stageTop = stage.getBoundingClientRect().top;
          const cards = stage.querySelectorAll<HTMLElement>('[data-block-index]');
          for (const card of cards) {
            if (card.getBoundingClientRect().bottom > stageTop + 8) {
              const idx = Number(card.dataset.blockIndex);
              if (Number.isInteger(idx) && idx >= 0) {
                setTextReadingBlock(projectGen, activeChapter.node_id, idx, true);
              }
              break;
            }
          }
        }}
      >
        <div className={styles.editorContainer} data-testid="manuscript-column">
          <div className={styles.manuscriptSheet}>
            {activeChapter.blocks.map((block) => {
              const draftKey = `${activeChapter.node_id}:${block.index}`;
              const isEditable = EDITABLE_KINDS.has(block.kind);
              const draft = textDrafts[draftKey];
              const blockError = textBlockErrors[draftKey] ?? null;
              const showPlainEnterError = plainEnterErrorKey === draftKey;
              // The core keeps no alignment for preformatted text, so its editor has no format
              // or alignment switches.
              const isPreformatted = block.kind === 'preformatted';
              const {
                format: effectiveFormat,
                markupBaseline,
                baseline,
              } = blockEditBaseline(
                block,
                draft?.format ?? blockFormatOverrides[draftKey],
                textEditFormat,
              );
              const draftValue = draft ? draft.value : baseline;
              const isDirty = draft !== undefined && draft.value !== baseline;
              const hasRemoveMe = tutorialStep !== null && draftValue.includes(SAMPLE_MANIFEST.markerText);
              const isActive =
                isEditable &&
                (activeBlockKey === draftKey ||
                  isDirty ||
                  blockError !== null ||
                  showPlainEnterError ||
                  hasRemoveMe);
              const blockMarks = activeChapterMarks[block.index];

              const assetId = block.kind === 'image' ? block.asset_id?.trim() || null : null;
              const imageItem = assetId ? imageByAsset.get(assetId) : undefined;
              const imageOccKey = `${activeChapter.node_id}:${block.index}`;
              const imageOcc = imageItem?.occurrences?.find(
                (occ) => occ.occurrence_key === imageOccKey,
              );
              const effectiveImageOverride =
                imageOcc?.caption_override ?? imageItem?.caption_override ?? null;
              const parsedImage =
                block.kind === 'image'
                  ? {
                      assetId,
                      caption:
                        block.caption?.trim() ||
                        (effectiveImageOverride === null ? block.alt?.trim() : null) ||
                        null,
                    }
                  : null;
              const imagePlacement = imageItem?.placement ?? 'inline';
              const keepWithNextBlockedTip =
                imagePlacement === 'full_page_plate'
                  ? t('edit.keepWithNextPlateTip')
                  : imagePlacement === 'hidden'
                    ? t('edit.keepWithNextHiddenTip')
                    : null;
              const keptWithNext = keepWithNextSet.has(block.index) && keepWithNextBlockedTip === null;
              const isFocused =
                focusedBlock !== null &&
                focusedBlock.nodeId === activeChapter.node_id &&
                focusedBlock.blockIndex === block.index;

              const restoreEditFocus = () => {
                const nodeId = activeChapter.node_id;
                const blockIdx = block.index;
                window.requestAnimationFrame(() => {
                  const editBtn = stageRef.current?.querySelector<HTMLButtonElement>(
                    `[data-testid="edit-block-${nodeId}-${blockIdx}"]`,
                  );
                  if (editBtn) {
                    editBtn.focus();
                    return;
                  }
                  const textarea = stageRef.current?.querySelector<HTMLTextAreaElement>(
                    `[data-testid="block-editor-${nodeId}-${blockIdx}"]`,
                  );
                  textarea?.focus();
                });
              };

              const closeEditor = (discardDraft: boolean) => {
                const card = stageRef.current?.querySelector<HTMLElement>(
                  `[data-testid="block-card-${activeChapter.node_id}-${block.index}"]`,
                );
                const hadFocusInside = Boolean(
                  (card && card.contains(document.activeElement)) ||
                    (keyBarHost && keyBarHost.contains(document.activeElement)),
                );
                if (discardDraft) {
                  setTextDraft(draftKey, null);
                }
                clearTextBlockError(draftKey);
                if (plainEnterErrorKey === draftKey) setPlainEnterErrorKey(null);
                setBlockFormatOverrides((prev) => {
                  if (!(draftKey in prev)) return prev;
                  const copy = { ...prev };
                  delete copy[draftKey];
                  return copy;
                });
                setActiveBlockKey((cur) => (cur === draftKey ? null : cur));
                if (hadFocusInside) {
                  restoreEditFocus();
                }
              };

              const commitDraft = async () => {
                if (!isDirty) return;
                const card = stageRef.current?.querySelector<HTMLElement>(
                  `[data-testid="block-card-${activeChapter.node_id}-${block.index}"]`,
                );
                const hadFocusInside = Boolean(
                  (card && card.contains(document.activeElement)) ||
                    (keyBarHost && keyBarHost.contains(document.activeElement)),
                );
                const submittedValue = draftValue;
                const submittedFormat = effectiveFormat;
                const res = await editBlock(activeChapter.node_id, block.index, {
                  newText: submittedValue,
                  format: submittedFormat,
                });
                if (
                  res !== null &&
                  textDraftsRef.current[draftKey]?.value === submittedValue &&
                  textDraftsRef.current[draftKey]?.format === submittedFormat
                ) {
                  setTextDraft(draftKey, null);
                  if (plainEnterErrorKey === draftKey) setPlainEnterErrorKey(null);
                  setBlockFormatOverrides((prev) => {
                    if (!(draftKey in prev)) return prev;
                    const copy = { ...prev };
                    delete copy[draftKey];
                    return copy;
                  });
                  setActiveBlockKey((cur) => (cur === draftKey ? null : cur));
                  if (hadFocusInside) {
                    restoreEditFocus();
                  }
                }
              };

              const applyAlign = (nextAlign: BlockAlignPatch) => {
                const currentAlign: BlockAlignPatch = block.align ?? 'inherit';
                if (currentAlign === nextAlign) return;
                void editBlock(activeChapter.node_id, block.index, { align: nextAlign });
              };

              const switchBlockFormat = (nextFormat: TextFormat) => {
                if (isDirty || effectiveFormat === nextFormat) return;
                clearTextBlockError(draftKey);
                if (plainEnterErrorKey === draftKey) setPlainEnterErrorKey(null);
                setBlockFormatOverrides((prev) => ({ ...prev, [draftKey]: nextFormat }));
              };

              const applyMarkupTool = (el: HTMLTextAreaElement, tool: MarkupToolId) => {
                const start = el.selectionStart ?? 0;
                const end = el.selectionEnd ?? start;
                const selected = el.value.slice(start, end);
                let insertedText: string;
                let nextSelStart = start;
                let nextSelEnd = end;
                if (tool === 'br') {
                  insertedText = isPreformatted ? '\n' : '<br/>';
                  nextSelStart = start + insertedText.length;
                  nextSelEnd = nextSelStart;
                } else if (tool === 'ruby') {
                  if (!selected) return;
                  insertedText = `<ruby>${selected}<rt></rt></ruby>`;
                  // Place caret inside `<rt>|</rt>` so typed furigana lands cleanly in the annotation.
                  nextSelStart = start + `<ruby>${selected}<rt>`.length;
                  nextSelEnd = nextSelStart;
                } else {
                  insertedText = `<${tool}>${selected}</${tool}>`;
                  const openLen = tool.length + 2;
                  nextSelStart = start + openLen;
                  nextSelEnd = end + openLen;
                }
                const expected = `${el.value.slice(0, start)}${insertedText}${el.value.slice(end)}`;
                el.focus();
                el.setSelectionRange(start, end);
                const inserted =
                  typeof document.execCommand === 'function' &&
                  document.execCommand('insertText', false, insertedText);
                const synced =
                  inserted &&
                  el.value === expected &&
                  (expected === markupBaseline
                    ? storeApi.getState().textDrafts[draftKey] === undefined
                    : storeApi.getState().textDrafts[draftKey]?.value === expected);
                if (!synced) {
                  setTextDraft(
                    draftKey,
                    expected === markupBaseline ? null : { value: expected, format: 'markup' },
                  );
                }
                if (el.value === expected) {
                  el.setSelectionRange(nextSelStart, nextSelEnd);
                }
                window.requestAnimationFrame(() => {
                  el.focus();
                  if (el.value === expected) {
                    el.setSelectionRange(nextSelStart, nextSelEnd);
                  }
                });
              };

              const triggerMarkupTool = (tool: MarkupToolId) => {
                const ta = stageRef.current?.querySelector<HTMLTextAreaElement>(
                  `[data-testid="block-editor-${activeChapter.node_id}-${block.index}"]`,
                );
                if (effectiveFormat === 'plain') {
                  if (isDirty) return;
                  const selStart = ta?.selectionStart ?? 0;
                  const selEnd = ta?.selectionEnd ?? selStart;
                  const canWrapImmediately = markupBaseline === block.text;
                  switchBlockFormat('markup');
                  window.requestAnimationFrame(() => {
                    const nextTa = stageRef.current?.querySelector<HTMLTextAreaElement>(
                      `[data-testid="block-editor-${activeChapter.node_id}-${block.index}"]`,
                    );
                    if (!nextTa) return;
                    nextTa.focus();
                    if (canWrapImmediately) {
                      nextTa.setSelectionRange(selStart, selEnd);
                      if (tool !== 'ruby' || selEnd > selStart) {
                        applyMarkupTool(nextTa, tool);
                      }
                    }
                  });
                  return;
                }
                if (ta) applyMarkupTool(ta, tool);
              };

              const alignOptions: Array<{
                patch: BlockAlignPatch;
                active: boolean;
                label: string;
                icon?: React.ReactNode;
              }> = [
                {
                  patch: 'inherit',
                  active: block.align == null,
                  label: t('edit.alignAuto'),
                },
                {
                  patch: 'left',
                  active: block.align === 'left',
                  label: t('edit.alignLeft'),
                  icon: <AlignLeft size={13} />,
                },
                {
                  patch: 'center',
                  active: block.align === 'center',
                  label: t('edit.alignCenter'),
                  icon: <AlignCenter size={13} />,
                },
                {
                  patch: 'right',
                  active: block.align === 'right',
                  label: t('edit.alignRight'),
                  icon: <AlignRight size={13} />,
                },
              ];

              // Plain preformatted text holds only text and line breaks, which it shows as
              // newlines, so it has no cue to show.
              const richCounts =
                isActive && effectiveFormat === 'plain' && !isPreformatted
                  ? findRichInlineKinds(block.inlines)
                  : null;
              const cuePills = richCounts
                ? [
                    ...(richCounts.footnote > 0
                      ? [{ kind: 'footnote', label: t('edit.footnoteBadge'), count: richCounts.footnote }]
                      : []),
                    ...(richCounts.ruby > 0
                      ? [{ kind: 'ruby', label: t('edit.fmt.rubyFace'), count: richCounts.ruby }]
                      : []),
                    ...(richCounts.lineBreak > 0
                      ? [{ kind: 'line_break', label: '↵', count: richCounts.lineBreak }]
                      : []),
                  ]
                : [];
              const touchedSpans =
                isActive && effectiveFormat === 'plain' && isDirty
                  ? findTouchedPlainSpans(block.text, draftValue, block.plain_spans)
                  : [];
              const touchedKinds = Array.from(new Set(touchedSpans.map((sp) => t(SPAN_KIND_KEYS[sp.kind]))));
              const hasActiveSelection =
                selectionState.key === draftKey && selectionState.hasSelection;
              const errorMessage = blockError
                ? humanizeMarkupError(blockError, t)
                : showPlainEnterError
                  ? t('errors.plainNewlineUnsupported')
                  : null;

              return (
                <div
                  key={block.index}
                  className={`${styles.msBlock} ${isActive ? styles.msBlockEditing : ''} ${
                    isDirty ? styles.msBlockDirty : ''
                  } ${hasRemoveMe ? styles.msBlockMarker : ''} ${
                    isFocused ? styles.msBlockFocused : ''
                  } ${keptWithNext ? styles.msBlockKeepWithNext : ''} ${
                    selectedIndices.has(block.index) ? styles.msBlockSelected : ''
                  }`}
                  data-block-index={block.index}
                  data-block-kind={block.kind}
                  data-block-align={alignAttr(block.align)}
                  data-q-active-block-editor={isActive ? 'true' : undefined}
                  data-testid={`block-card-${activeChapter.node_id}-${block.index}`}
                  onKeyDown={(e) => {
                    if (isActive && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') {
                      e.preventDefault();
                      if (isDirty) void commitDraft();
                      return;
                    }
                    if (isDirty && (e.ctrlKey || e.metaKey) && e.key === 'Enter') {
                      e.preventDefault();
                      void commitDraft();
                      return;
                    }
                    if (
                      isActive &&
                      effectiveFormat === 'markup' &&
                      (e.ctrlKey || e.metaKey) &&
                      !e.altKey &&
                      !e.shiftKey &&
                      (e.key.toLowerCase() === 'b' || e.key.toLowerCase() === 'i') &&
                      e.target instanceof HTMLTextAreaElement
                    ) {
                      e.preventDefault();
                      applyMarkupTool(e.target, e.key.toLowerCase() as 'b' | 'i');
                      return;
                    }
                    if (e.key === 'Escape' && isActive) {
                      if (showPlainEnterError && !isDirty) {
                        e.preventDefault();
                        e.stopPropagation();
                        setPlainEnterErrorKey(null);
                      } else if (!isDirty && !blockError && !hasRemoveMe) {
                        e.preventDefault();
                        e.stopPropagation();
                        closeEditor(false);
                      } else if (isDirty) {
                        e.preventDefault();
                        e.stopPropagation();
                        // Decision 8: Escape on a dirty block moves focus to the Discard button.
                        const discardBtn = document.querySelector<HTMLButtonElement>(
                          `[data-testid="cancel-block-${activeChapter.node_id}-${block.index}"]`,
                        );
                        discardBtn?.focus();
                      }
                    }
                  }}
                >
                  <div className={styles.msGutter}>
                    <QCheckbox
                      label={t('edit.selectBlockAria', { index: block.index })}
                      hideLabel
                      checked={selectedIndices.has(block.index)}
                      onChange={(c) => toggleSelect(activeChapter.node_id, block.index, c)}
                    />
                  </div>
                  <div className={styles.msTools}>
                    {isEditable && !isActive && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<Pencil size={13} />}
                        ariaLabel={t('edit.editBlockAria', { index: block.index })}
                        title={t('edit.editBlockTip')}
                        testId={`edit-block-${activeChapter.node_id}-${block.index}`}
                        onClick={() => openBlockEditor(activeChapter.node_id, block.index)}
                      />
                    )}
                    {KEEP_WITH_NEXT_KINDS.has(block.kind) && (
                      <QButton
                        variant={keptWithNext ? 'secondary' : 'ghost'}
                        size="xs"
                        pressed={keptWithNext}
                        icon={<Link2 size={13} />}
                        ariaLabel={t('edit.keepWithNextAria', { index: block.index })}
                        title={
                          keepWithNextBlockedTip ??
                          (keptWithNext
                            ? t('edit.keepWithNextOnTip')
                            : t('edit.keepWithNextOffTip'))
                        }
                        disabled={keepWithNextBlockedTip !== null}
                        testId={`keep-with-next-${activeChapter.node_id}-${block.index}`}
                        onClick={() => void toggleKeepWithNext(activeChapter.node_id, block.index)}
                      />
                    )}
                    {block.kind === 'heading' && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<Scissors size={13} />}
                        ariaLabel={t('edit.splitChapterAria', { index: block.index })}
                        title={
                          block.can_split_chapter === true
                            ? splitTip
                            : t('edit.splitChapterUnavailableTip')
                        }
                        disabled={
                          !canTypeset ||
                          hasAnyDraft ||
                          structuralBusy ||
                          block.can_split_chapter !== true
                        }
                        testId={`split-at-heading-${activeChapter.node_id}-${block.index}`}
                        onClick={() =>
                          void runSplitAtHeading(activeChapter.node_id, block.index)
                        }
                      />
                    )}
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<Trash2 size={13} />}
                      ariaLabel={t('edit.deleteBlockAria', { index: block.index })}
                      title={t('common.delete')}
                      disabled={deleting}
                      testId={`delete-block-${activeChapter.node_id}-${block.index}`}
                      onClick={() =>
                        void runDelete([block.index], () => deleteBlock(activeChapter.node_id, block.index))
                      }
                    />
                  </div>
                  {hasRemoveMe && (
                    <div className={styles.msMarkerTag}>
                      {withStrong(t('edit.removeMeHint'), 'marker', SAMPLE_MANIFEST.markerText)}
                    </div>
                  )}
                  {parsedImage ? (
                    <div
                      className={styles.msImageCard}
                      data-testid={`image-block-card-${activeChapter.node_id}-${block.index}`}
                    >
                      <div className={styles.msImageCardHead}>
                        <div className={styles.msFigureLabel}>
                          <ImageIcon size={15} aria-hidden="true" />
                          <span>{parsedImage.assetId ?? t('edit.figureBlock')}</span>
                        </div>
                        <QButton
                          variant="secondary"
                          size="xs"
                          testId={`open-image-block-${activeChapter.node_id}-${block.index}`}
                          onClick={() => setImagesModalOpen(true, parsedImage.assetId)}
                        >
                          {t('images.openGallery')}
                        </QButton>
                      </div>
                      {parsedImage.caption && (
                        <div className={styles.msImageCaption} dir={bookDir}>
                          {parsedImage.caption}
                        </div>
                      )}
                    </div>
                  ) : isEditable ? (
                    isActive ? (
                      <div
                        className={`${styles.msEditWrap} ${
                          effectiveFormat === 'markup' ? styles.msEditWrapMarkup : ''
                        } ${isPreformatted ? styles.msEditWrapPre : ''}`}
                        data-align={effectiveFormat === 'plain' ? alignAttr(block.align) : 'inherit'}
                      >
                        <div className={styles.msTextareaHost}>
                          {cuePills.length > 0 && (
                            <div
                              className={styles.msPlainCornerCues}
                              data-testid={`block-plain-inline-cue-${activeChapter.node_id}-${block.index}`}
                            >
                              {cuePills.map((cue) => (
                                <button
                                  key={cue.kind}
                                  type="button"
                                  className={styles.msCuePill}
                                  disabled={isDirty}
                                  data-q-tip={
                                    isDirty ? t('edit.formatSwitchDirtyTip') : t('edit.plainCueOpenMarkupTip')
                                  }
                                  onClick={() => switchBlockFormat('markup')}
                                >
                                  {cue.label}
                                  {cue.count > 1 ? ` ×${cue.count}` : ''}
                                </button>
                              ))}
                            </div>
                          )}
                          <div
                            onSelectCapture={(e) => {
                              const ta = e.target;
                              if (ta instanceof HTMLTextAreaElement) {
                                const hasSel = (ta.selectionEnd ?? 0) > (ta.selectionStart ?? 0);
                                setSelectionState((prev) =>
                                  prev.key === draftKey && prev.hasSelection === hasSel
                                    ? prev
                                    : { key: draftKey, hasSelection: hasSel },
                                );
                              }
                            }}
                          >
                            <QTextarea
                              value={draftValue}
                              rows={
                                isPreformatted
                                  ? Math.min(12, Math.max(2, draftValue.split('\n').length))
                                  : Math.min(8, Math.max(2, Math.ceil(draftValue.length / 88)))
                              }
                              dir={bookDir}
                              ariaLabel={t('edit.blockEditorAria', {
                                index: block.index,
                                kind: BLOCK_KIND_KEYS[block.kind] ? t(BLOCK_KIND_KEYS[block.kind]) : block.kind,
                              })}
                              testId={`block-editor-${activeChapter.node_id}-${block.index}`}
                              onKeyDown={(e) => {
                                if (
                                  effectiveFormat === 'plain' &&
                                  !isPreformatted &&
                                  e.key === 'Enter' &&
                                  !e.nativeEvent.isComposing &&
                                  !e.ctrlKey &&
                                  !e.metaKey &&
                                  !e.altKey
                                ) {
                                  e.preventDefault();
                                  setPlainEnterErrorKey(draftKey);
                                }
                              }}
                              onChange={(next) => {
                                if (plainEnterErrorKey === draftKey) setPlainEnterErrorKey(null);
                                setTextDraft(
                                  draftKey,
                                  next === baseline ? null : { value: next, format: effectiveFormat },
                                );
                              }}
                            />
                          </div>
                        </div>

                        {errorMessage && (
                          <div
                            className={styles.msBlockError}
                            role="alert"
                            data-testid={`block-error-${activeChapter.node_id}-${block.index}`}
                          >
                            {errorMessage}
                          </div>
                        )}

                        <div
                          className={styles.msEditBar}
                          data-testid={`block-edit-bar-${activeChapter.node_id}-${block.index}`}
                        >
                          {!isPreformatted && (
                            <div
                              className={styles.msEditBarGroup}
                              role="group"
                              aria-label={t('edit.formatGroupAria')}
                            >
                              <QButton
                                variant={effectiveFormat === 'plain' ? 'secondary' : 'ghost'}
                                size="xs"
                                pressed={effectiveFormat === 'plain'}
                                disabled={isDirty && effectiveFormat !== 'plain'}
                                title={
                                  isDirty && effectiveFormat !== 'plain'
                                    ? t('edit.formatSwitchDirtyTip')
                                    : t('edit.formatPlainTip')
                                }
                                testId={`block-format-plain-${activeChapter.node_id}-${block.index}`}
                                onClick={() => switchBlockFormat('plain')}
                              >
                                {t('edit.formatPlain')}
                              </QButton>
                              <QButton
                                variant={effectiveFormat === 'markup' ? 'secondary' : 'ghost'}
                                size="xs"
                                pressed={effectiveFormat === 'markup'}
                                disabled={isDirty && effectiveFormat !== 'markup'}
                                title={
                                  isDirty && effectiveFormat !== 'markup'
                                    ? t('edit.formatSwitchDirtyTip')
                                    : t('edit.formatMarkupTip')
                                }
                                testId={`block-format-markup-${activeChapter.node_id}-${block.index}`}
                                onClick={() => switchBlockFormat('markup')}
                              >
                                {t('edit.formatMarkup')}
                              </QButton>
                            </div>
                          )}

                          {!isPhone && (
                            <>
                              <div
                                className={`${styles.msEditBarGroup} ${styles.msFmtGroupDesktop}`}
                                role="group"
                                aria-label={t('edit.markupToolsAria')}
                              >
                                <MarkupFormatButtons
                                  tools={markupTools}
                                  effectiveFormat={effectiveFormat}
                                  isDirty={isDirty}
                                  hasActiveSelection={hasActiveSelection}
                                  dirtyTip={t('edit.formatSwitchDirtyTip')}
                                  rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                                  nodeId={activeChapter.node_id}
                                  blockIndex={block.index}
                                  onTrigger={triggerMarkupTool}
                                />
                              </div>

                              <div className={styles.msFmtGroupCompact}>
                                <QButton
                                  variant={mobileFormatOpenKey === draftKey ? 'secondary' : 'ghost'}
                                  size="xs"
                                  pressed={mobileFormatOpenKey === draftKey}
                                  onClick={() =>
                                    setMobileFormatOpenKey((cur) => (cur === draftKey ? null : draftKey))
                                  }
                                >
                                  {t('edit.markupToolsLabel')}
                                </QButton>
                              </div>
                            </>
                          )}

                          {!isPreformatted && (
                            <div
                              className={styles.msEditBarGroup}
                              role="group"
                              aria-label={t('edit.alignGroupAria')}
                            >
                              {alignOptions.map((opt) => (
                                <QButton
                                  key={opt.patch}
                                  variant={opt.active ? 'secondary' : 'ghost'}
                                  size="xs"
                                  pressed={opt.active}
                                  icon={opt.icon}
                                  ariaLabel={opt.icon ? opt.label : undefined}
                                  title={opt.label}
                                  testId={`block-align-${opt.patch}-${activeChapter.node_id}-${block.index}`}
                                  onClick={() => applyAlign(opt.patch)}
                                >
                                  {opt.icon ? undefined : opt.label}
                                </QButton>
                              ))}
                            </div>
                          )}

                          {touchedKinds.length > 0 && (
                            <span
                              className={styles.msTouchedWarn}
                              role="status"
                              data-testid={`block-touched-spans-${activeChapter.node_id}-${block.index}`}
                            >
                              <TriangleAlert size={12} aria-hidden="true" />
                              {t('edit.touchedSpans', {
                                kinds: formatFeatureList(touchedKinds, locale),
                              })}
                            </span>
                          )}

                          {!isPhone && (
                            <div className={styles.msEditBarActions}>
                              <QButton
                                variant="primary"
                                size="xs"
                                icon={<Check size={13} />}
                                disabled={!isDirty}
                                ariaLabel={t('edit.saveBlockAria', { index: block.index })}
                                title={isDirty ? t('edit.saveBlockTip') : t('edit.tip.nothingToSave')}
                                testId={`save-block-${activeChapter.node_id}-${block.index}`}
                                onClick={commitDraft}
                              >
                                {t('common.save')}
                              </QButton>
                              <span className={styles.msExitSlot}>
                                {(isDirty || !hasRemoveMe) && (
                                  <QButton
                                    variant="ghost"
                                    size="xs"
                                    icon={<X size={13} />}
                                    title={isDirty ? t('edit.discardBlockTip') : t('edit.closeBlockTip')}
                                    testId={`cancel-block-${activeChapter.node_id}-${block.index}`}
                                    onClick={() => closeEditor(true)}
                                  >
                                    {isDirty ? t('edit.discardBlock') : t('common.close')}
                                  </QButton>
                                )}
                              </span>
                            </div>
                          )}
                        </div>

                        {!isPhone && mobileFormatOpenKey === draftKey && (
                          <div className={styles.msFmtDrawer} role="group" aria-label={t('edit.markupToolsAria')}>
                            <MarkupFormatButtons
                              tools={markupTools}
                              effectiveFormat={effectiveFormat}
                              isDirty={isDirty}
                              hasActiveSelection={hasActiveSelection}
                              dirtyTip={t('edit.formatSwitchDirtyTip')}
                              rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                              nodeId={activeChapter.node_id}
                              blockIndex={block.index}
                              onTrigger={triggerMarkupTool}
                            />
                          </div>
                        )}

                        {isPhone &&
                          draftKey === phoneKeyBarKey &&
                          keyBarHost &&
                          createPortal(
                            <div
                              className={styles.phoneKeyBar}
                              role="toolbar"
                              aria-label={t('edit.markupToolsAria')}
                              data-testid="phone-key-bar"
                            >
                              <div
                                className={styles.phoneKeyBarScroll}
                                onPointerDown={(e) => e.preventDefault()}
                              >
                                <MarkupFormatButtons
                                  tools={markupTools}
                                  effectiveFormat={effectiveFormat}
                                  isDirty={isDirty}
                                  hasActiveSelection={hasActiveSelection}
                                  dirtyTip={t('edit.formatSwitchDirtyTip')}
                                  rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                                  nodeId={activeChapter.node_id}
                                  blockIndex={block.index}
                                  onTrigger={triggerMarkupTool}
                                />
                              </div>
                              <span className={styles.phoneKeyBarDiv} aria-hidden="true" />
                              <div className={styles.phoneKeyBarActions}>
                                <QButton
                                  variant="primary"
                                  size="xs"
                                  icon={<Check size={14} />}
                                  disabled={!isDirty}
                                  ariaLabel={t('edit.saveBlockAria', { index: block.index })}
                                  title={isDirty ? t('edit.saveBlockTip') : t('edit.tip.nothingToSave')}
                                  testId={`save-block-${activeChapter.node_id}-${block.index}`}
                                  onClick={commitDraft}
                                />
                                {(isDirty || !hasRemoveMe) && (
                                  <QButton
                                    variant="ghost"
                                    size="xs"
                                    icon={isDirty ? <Undo2 size={14} /> : <X size={14} />}
                                    ariaLabel={isDirty ? t('edit.discardBlock') : t('common.close')}
                                    title={isDirty ? t('edit.discardBlockTip') : t('edit.closeBlockTip')}
                                    testId={`cancel-block-${activeChapter.node_id}-${block.index}`}
                                    onClick={() => closeEditor(true)}
                                  />
                                )}
                              </div>
                            </div>,
                            keyBarHost,
                          )}
                      </div>
                    ) : (
                      <div
                        className={`${styles.msProse} ${
                          block.kind === 'heading' ? headingClass(block.heading_level) : ''
                        } ${isPreformatted ? styles.msPre : ''}`}
                        dir={bookDir}
                        data-align={alignAttr(block.align)}
                        data-testid={`block-prose-${activeChapter.node_id}-${block.index}`}
                        onClick={() => {
                          const sel = window.getSelection();
                          if (sel && !sel.isCollapsed && sel.toString().trim().length > 0) return;
                          openBlockEditor(activeChapter.node_id, block.index);
                        }}
                      >
                        <InlineRuns
                          inlines={block.inlines}
                          fallbackText={block.text}
                          footnoteLabel={footnoteLabel}
                          marks={blockMarks}
                          showAfter={showResult}
                          onClickMark={handleMarkClick}
                        />
                      </div>
                    )
                  ) : (
                    <ReadOnlyBlockContent
                      block={block}
                      bookDir={bookDir}
                      sceneBreakGlyph={sceneBreakGlyph}
                      footnoteLabel={footnoteLabel}
                    />
                  )}
                </div>
              );
            })}
          </div>

          {activeChapter.blocks.length < activeChapter.total_blocks && (
            <QButton variant="secondary" size="sm" testId="btn-load-more-blocks" onClick={loadMoreBlocks}>
              {t('edit.loadMoreBlocks')} ({activeChapter.blocks.length}/{activeChapter.total_blocks})
            </QButton>
          )}
        </div>
      </div>
    </div>
  );
}
