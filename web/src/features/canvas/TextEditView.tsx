import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  Check,
  Code2,
  Image as ImageIcon,
  Link2,
  PageFrame,
  Pencil,
  Trash2,
  X,
} from '@/ui/icons';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { humanizeMarkupError } from '@/client/humanizeError';
import type { BlockAlignPatch, ReadableBlock, TextAlign, TextFormat } from '@/client/types';
import { type MessageKey, useI18n } from '@/i18n';
import { findNodeSummary } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QTextarea, scrollElementIntoContainer } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import { InlineRuns } from './InlineRuns';
import styles from './TextEditView.module.css';

const EDITABLE_KINDS = new Set(['paragraph', 'heading']);
// Headings are left out: the engine already keeps every subheading with the text below it.
const KEEP_WITH_NEXT_KINDS = new Set(['paragraph', 'scene_break', 'image']);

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
};

/** Computes the scroll offset placing `blockIndex` cleanly below any sticky header, or null if unloaded. */
function computeSyncedBlockTop(stage: HTMLDivElement, blockIndex: number): number | null {
  if (blockIndex <= 0) return 0;
  const el = stage.querySelector<HTMLElement>(`[data-block-index="${blockIndex}"]`);
  if (!el) return null;
  const stageRect = stage.getBoundingClientRect();
  const elRect = el.getBoundingClientRect();
  const header = stage.querySelector<HTMLElement>(`.${styles.editorHeader}`);
  const headerClearance =
    header && window.getComputedStyle(header).position === 'sticky'
      ? Math.ceil(header.getBoundingClientRect().height) + 14
      : 16;
  return Math.max(0, elRect.top - stageRect.top + stage.scrollTop - headerClearance);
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

function alignAttr(align?: TextAlign | null): 'left' | 'center' | 'right' | 'inherit' {
  return align ?? 'inherit';
}

function headingClass(level?: number | null): string {
  const clamped = Math.min(6, Math.max(1, level ?? 2));
  if (clamped <= 2) return styles.msHeadingMajor;
  if (clamped === 3) return styles.msHeadingSub;
  return styles.msHeadingMinor;
}

function ReadOnlyBlockContent({
  block,
  bookDir,
  sceneBreakGlyph,
  footnoteLabel,
}: {
  block: ReadableBlock;
  bookDir: 'ltr' | 'rtl';
  sceneBreakGlyph: string;
  footnoteLabel: string;
}) {
  if (block.kind === 'scene_break') {
    return (
      <div className={styles.msSceneBreak} aria-label={block.text}>
        {sceneBreakGlyph || block.text}
      </div>
    );
  }
  if (block.kind === 'blockquote') {
    if (block.children && block.children.length > 0) {
      return (
        <blockquote className={styles.msBlockQuote} dir={bookDir}>
          {block.children.map((child) => (
            <div
              key={child.index}
              className={
                child.kind === 'heading'
                  ? `${styles.msQuoteItem} ${headingClass(child.heading_level)}`
                  : styles.msQuoteItem
              }
              data-align={alignAttr(child.align)}
            >
              {child.kind === 'paragraph' || child.kind === 'heading' ? (
                <InlineRuns
                  inlines={child.inlines}
                  fallbackText={child.text}
                  footnoteLabel={footnoteLabel}
                />
              ) : (
                <ReadOnlyBlockContent
                  block={child}
                  bookDir={bookDir}
                  sceneBreakGlyph={sceneBreakGlyph}
                  footnoteLabel={footnoteLabel}
                />
              )}
            </div>
          ))}
        </blockquote>
      );
    }
    return (
      <blockquote className={styles.msBlockQuote} dir={bookDir}>
        <div className={styles.blockTextReadonly}>{block.text}</div>
      </blockquote>
    );
  }
  if (block.kind === 'ordered_list' || block.kind === 'unordered_list') {
    if (block.list_items && block.list_items.length > 0) {
      const ListTag = block.kind === 'ordered_list' ? 'ol' : 'ul';
      return (
        <ListTag className={styles.msList} dir={bookDir}>
          {block.list_items.map((item, idx) => (
            <li key={idx}>
              <InlineRuns inlines={item} fallbackText="" footnoteLabel={footnoteLabel} />
            </li>
          ))}
        </ListTag>
      );
    }
    return (
      <div className={styles.blockTextReadonly} dir={bookDir}>
        {block.text}
      </div>
    );
  }
  if (block.kind === 'table') {
    const hasHeaders = Boolean(block.table_headers && block.table_headers.length > 0);
    const hasRows = Boolean(block.table_rows && block.table_rows.length > 0);
    if (hasHeaders || hasRows) {
      return (
        <div className={styles.msTableWrap} dir={bookDir}>
          <table className={styles.msTable}>
            {hasHeaders && (
              <thead>
                <tr>
                  {block.table_headers!.map((cell, ci) => (
                    <th key={ci}>
                      <InlineRuns inlines={cell} fallbackText="" footnoteLabel={footnoteLabel} />
                    </th>
                  ))}
                </tr>
              </thead>
            )}
            {hasRows && (
              <tbody>
                {block.table_rows!.map((row, ri) => (
                  <tr key={ri}>
                    {row.map((cell, ci) => (
                      <td key={ci}>
                        <InlineRuns inlines={cell} fallbackText="" footnoteLabel={footnoteLabel} />
                      </td>
                    ))}
                  </tr>
                ))}
              </tbody>
            )}
          </table>
        </div>
      );
    }
  }
  return (
    <div className={styles.blockTextReadonly} dir={bookDir}>
      {block.text}
    </div>
  );
}

export function TextEditView() {
  const { t, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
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
    tourStep,
    setTextDraft,
    setTextEditFormat,
    clearTextBlockError,
    setTextScrollTop,
    setTextReadingBlock,
    clearPendingTextScroll,
    setTextSelection,
    markFocusedBlockScrolled,
    setImagesModalOpen,
    setPageDesignTarget,
    editBlock,
    deleteBlock,
    deleteBlocks,
    toggleKeepWithNext,
    loadMoreBlocks,
    images,
  } = useStudioShallow((s) => ({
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
    tourStep: s.tourStep,
    setTextDraft: s.setTextDraft,
    setTextEditFormat: s.setTextEditFormat,
    clearTextBlockError: s.clearTextBlockError,
    setTextScrollTop: s.setTextScrollTop,
    setTextReadingBlock: s.setTextReadingBlock,
    clearPendingTextScroll: s.clearPendingTextScroll,
    setTextSelection: s.setTextSelection,
    markFocusedBlockScrolled: s.markFocusedBlockScrolled,
    setImagesModalOpen: s.setImagesModalOpen,
    setPageDesignTarget: s.setPageDesignTarget,
    editBlock: s.editBlock,
    deleteBlock: s.deleteBlock,
    deleteBlocks: s.deleteBlocks,
    toggleKeepWithNext: s.toggleKeepWithNext,
    loadMoreBlocks: s.loadMoreBlocks,
    images: s.images,
  }));

  const selectedContainer = useMemo(() => {
    if (!structure || selectedNodeId === null) return null;
    const node = findNodeSummary(structure.tree, selectedNodeId);
    return node && node.children.length > 0 ? node : null;
  }, [structure, selectedNodeId]);

  // Block selection belongs to one chapter: switching chapters drops it, so a bulk delete can
  // never act on indices picked in another chapter.
  const chapterNodeId = activeChapter?.node_id ?? null;
  const selectedIndices = useMemo(
    () =>
      new Set(textSelection && textSelection.nodeId === chapterNodeId ? textSelection.indices : []),
    [textSelection, chapterNodeId],
  );
  const [activeBlockKey, setActiveBlockKey] = useState<string | null>(null);
  const [blockFormatOverrides, setBlockFormatOverrides] = useState<Record<string, TextFormat>>({});

  // One delete at a time: block indices shift after a delete, so a second click that lands before
  // the re-render would remove the paragraph that moved into place. The ref closes that window;
  // the state disables the buttons. Remapping runs synchronously in useLayoutEffect the instant
  // `activeChapter` swaps so a clean open editor never flashes onto the shifted neighbor block.
  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const pendingDeleteRemapRef = useRef<{
    nodeId: number;
    deletedIndices: number[];
    prevChapter: typeof activeChapter;
  } | null>(null);

  const applyDeleteRemap = useCallback((deletedNodeId: number, deletedIndices: number[]) => {
    const prefix = `${deletedNodeId}:`;
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const remapKey = (key: string): string | null => {
      if (!key.startsWith(prefix)) return key;
      const idx = Number(key.slice(prefix.length));
      if (!Number.isInteger(idx) || idx < 0 || deletedSet.has(idx)) return null;
      let shift = 0;
      for (const d of sortedDeleted) {
        if (d < idx) shift += 1;
        else break;
      }
      return `${deletedNodeId}:${idx - shift}`;
    };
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
      if (pendingDeleteRemapRef.current) {
        const leftover = pendingDeleteRemapRef.current;
        pendingDeleteRemapRef.current = null;
        applyDeleteRemap(leftover.nodeId, leftover.deletedIndices);
      } else if (deletedNodeId === null) {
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
    window.requestAnimationFrame(() => {
      const ta = stageRef.current?.querySelector<HTMLTextAreaElement>(
        `[data-testid="block-editor-${nodeId}-${blockIndex}"]`,
      );
      ta?.focus();
    });
  }, []);

  // Tracked on scroll because stageRef is detached by the time cleanup runs.
  // Read the latest saved offset imperatively so unmounting/remounting TextEditView in one commit
  // (e.g. toggling the docked left pane) restores the offset written by the old instance's cleanup
  // without re-triggering this effect in a loop.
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
  };

  return (
    <div
      ref={stageRef}
      className={`${studioStyles.canvasStage} ${styles.manuscriptStage}`}
      data-testid="text-edit-view"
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
      <div className={styles.editorContainer}>
        {selectedContainer && (
          <div className={`${studioStyles.banner} ${studioStyles.inlineBanner}`} style={{ marginBottom: 10 }}>
            <span>{withStrong(t('edit.dividerBanner'), 'title', selectedContainer.title)}</span>
            <QButton
              variant="secondary"
              size="xs"
              icon={<PageFrame size={12} />}
              onClick={() =>
                setPageDesignTarget({
                  kind: 'divider_page',
                  nodeId: selectedContainer.id,
                  title: selectedContainer.title,
                })
              }
            >
              {t('edit.customizeDivider')}
            </QButton>
          </div>
        )}
        <div className={styles.editorHeader} data-sticky-header="">
          <h2 className={styles.editorTitle} title={activeChapter.title}>
            {activeChapter.title}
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

        <div className={styles.manuscriptSheet}>
          {activeChapter.blocks.map((block) => {
            const draftKey = `${activeChapter.node_id}:${block.index}`;
            const isEditable = EDITABLE_KINDS.has(block.kind);
            const draft = textDrafts[draftKey];
            const blockError = textBlockErrors[draftKey] ?? null;
            const effectiveFormat: TextFormat =
              draft?.format ?? blockFormatOverrides[draftKey] ?? textEditFormat;
            const baseline =
              effectiveFormat === 'markup' ? (block.markup ?? block.text) : block.text;
            const draftValue = draft ? draft.value : baseline;
            const isDirty = draft !== undefined && draft.value !== baseline;
            const hasRemoveMe = tourStep !== null && draftValue.includes('REMOVE ME');
            const isActive =
              isEditable && (activeBlockKey === draftKey || isDirty || blockError !== null || hasRemoveMe);

            const assetId = block.kind === 'image' ? block.asset_id?.trim() || null : null;
            const imageItem = assetId ? imageByAsset.get(assetId) : undefined;
            // Don't fall back to alt when a caption override explicitly hid the caption.
            const parsedImage =
              block.kind === 'image'
                ? {
                    assetId,
                    caption:
                      block.caption?.trim() ||
                      ((imageItem?.caption_override ?? null) === null ? block.alt?.trim() : null) ||
                      null,
                  }
                : null;
            const imagePlacement = imageItem?.placement ?? 'inline';
            // Keep with next acts only on an image in the text flow.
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
              const hadFocusInside = Boolean(card && card.contains(document.activeElement));
              if (discardDraft) {
                setTextDraft(draftKey, null);
              }
              clearTextBlockError(draftKey);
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
              const hadFocusInside = Boolean(card && card.contains(document.activeElement));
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
              setBlockFormatOverrides((prev) => ({ ...prev, [draftKey]: nextFormat }));
            };

            const wrapSelectionTag = (el: HTMLTextAreaElement, tag: 'b' | 'i') => {
              const start = el.selectionStart ?? 0;
              const end = el.selectionEnd ?? start;
              const selected = el.value.slice(start, end);
              const wrapped = `<${tag}>${selected}</${tag}>`;
              const expected = `${el.value.slice(0, start)}${wrapped}${el.value.slice(end)}`;
              const offset = tag.length + 2;
              el.focus();
              el.setSelectionRange(start, end);
              // Prefer execCommand('insertText') so Chromium/Firefox/WebKit preserve the native
              // Ctrl+Z undo stack inside the textarea; fall back to controlled state update if unavailable.
              const inserted =
                typeof document.execCommand === 'function' &&
                document.execCommand('insertText', false, wrapped);
              const synced =
                inserted &&
                el.value === expected &&
                (expected === baseline
                  ? storeApi.getState().textDrafts[draftKey] === undefined
                  : storeApi.getState().textDrafts[draftKey]?.value === expected);
              if (!synced) {
                setTextDraft(
                  draftKey,
                  expected === baseline ? null : { value: expected, format: 'markup' },
                );
              }
              window.requestAnimationFrame(() => {
                el.focus();
                el.setSelectionRange(start + offset, end + offset);
              });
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
                data-block-align={alignAttr(block.align)}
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
                    wrapSelectionTag(e.target, e.key.toLowerCase() as 'b' | 'i');
                    return;
                  }
                  if (e.key === 'Escape' && isActive && !isDirty && !blockError && !hasRemoveMe) {
                    e.preventDefault();
                    closeEditor(false);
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
                    {withStrong(t('edit.removeMeHint'), 'marker', 'REMOVE ME')}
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
                      }`}
                      data-align={effectiveFormat === 'plain' ? alignAttr(block.align) : 'inherit'}
                    >
                      <QTextarea
                        value={draftValue}
                        rows={Math.min(8, Math.max(2, Math.ceil(draftValue.length / 88)))}
                        dir={bookDir}
                        ariaLabel={t('edit.blockEditorAria', {
                          index: block.index,
                          kind: BLOCK_KIND_KEYS[block.kind] ? t(BLOCK_KIND_KEYS[block.kind]) : block.kind,
                        })}
                        testId={`block-editor-${activeChapter.node_id}-${block.index}`}
                        onChange={(next) =>
                          setTextDraft(
                            draftKey,
                            next === baseline ? null : { value: next, format: effectiveFormat },
                          )
                        }
                      />
                      {blockError && (
                        <div
                          className={styles.msBlockError}
                          role="alert"
                          data-testid={`block-error-${activeChapter.node_id}-${block.index}`}
                        >
                          {humanizeMarkupError(blockError, t)}
                        </div>
                      )}
                      <div
                        className={styles.msEditBar}
                        data-testid={`block-edit-bar-${activeChapter.node_id}-${block.index}`}
                      >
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
                            title={isDirty && effectiveFormat !== 'plain' ? t('edit.formatSwitchDirtyTip') : t('edit.formatPlainTip')}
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
                            title={isDirty && effectiveFormat !== 'markup' ? t('edit.formatSwitchDirtyTip') : t('edit.formatMarkupTip')}
                            testId={`block-format-markup-${activeChapter.node_id}-${block.index}`}
                            onClick={() => switchBlockFormat('markup')}
                          >
                            {t('edit.formatMarkup')}
                          </QButton>
                        </div>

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

                        <div className={styles.msEditBarActions}>
                          {isDirty && (
                            <QButton
                              variant="primary"
                              size="xs"
                              icon={<Check size={13} />}
                              ariaLabel={t('edit.saveBlockAria', { index: block.index })}
                              title={`${t('edit.saveBlock')} (Ctrl+S)`}
                              testId={`save-block-${activeChapter.node_id}-${block.index}`}
                              onClick={commitDraft}
                            >
                              {t('common.save')}
                            </QButton>
                          )}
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
                        </div>
                      </div>
                      {effectiveFormat === 'markup' && (
                        <div className={styles.msMarkupHint}>{t('edit.markupHint')}</div>
                      )}
                    </div>
                  ) : (
                    <div
                      className={`${styles.msProse} ${
                        block.kind === 'heading' ? headingClass(block.heading_level) : ''
                      }`}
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
  );
}
