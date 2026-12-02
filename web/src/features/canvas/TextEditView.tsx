import { Check, Image as ImageIcon, Link2, PageFrame, Trash2 } from '@/ui/icons';
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { type MessageKey, useI18n } from '@/i18n';
import { findNodeSummary } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QCheckbox, QTextarea, scrollElementIntoContainer } from '@/ui';
import studioStyles from '@/components/studio.module.css';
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

/** Computes the scroll offset placing `blockIndex` near the top of `stage`, or null if unloaded. */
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
    tourStep,
    setTextDraft,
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
    tourStep: s.tourStep,
    setTextDraft: s.setTextDraft,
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
  // One delete at a time: block indices shift after a delete, so a second click that lands before
  // the re-render would remove the paragraph that moved into place. The ref closes that window;
  // the state disables the buttons.
  const [deleting, setDeleting] = useState(false);
  const deletingRef = useRef(false);
  const runDelete = async (remove: () => Promise<unknown>) => {
    if (deletingRef.current) return;
    deletingRef.current = true;
    setDeleting(true);
    try {
      await remove();
    } finally {
      deletingRef.current = false;
      setDeleting(false);
    }
  };
  const stageRef = useRef<HTMLDivElement | null>(null);
  const textDraftsRef = useRef(textDrafts);
  useEffect(() => {
    textDraftsRef.current = textDrafts;
  }, [textDrafts]);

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
        <div className={styles.editorHeader}>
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

          {selectedIndices.size > 0 && (
            <QButton
              variant="danger"
              size="xs"
              icon={<Trash2 size={13} />}
              disabled={deleting}
              testId="btn-delete-selected-blocks"
              onClick={() =>
                void runDelete(() => deleteBlocks(activeChapter.node_id, Array.from(selectedIndices)))
              }
            >
              {t('edit.deleteSelectedBlocks')} ({selectedIndices.size})
            </QButton>
          )}
        </div>

        <div className={styles.manuscriptSheet}>
          {activeChapter.blocks.map((block) => {
            const draftKey = `${activeChapter.node_id}:${block.index}`;
            const isEditable = EDITABLE_KINDS.has(block.kind);
            const draftValue = textDrafts[draftKey] ?? block.text;
            const isDirty = draftValue !== block.text;
            const hasRemoveMe = tourStep !== null && draftValue.includes('REMOVE ME');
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

            const commitDraft = async () => {
              if (!isDirty) return;
              const submitted = draftValue;
              const res = await editBlock(activeChapter.node_id, block.index, submitted);
              if (res !== null && textDraftsRef.current[draftKey] === submitted) {
                setTextDraft(draftKey, null);
              }
            };

            return (
              <div
                key={block.index}
                className={`${styles.msBlock} ${isDirty ? styles.msBlockDirty : ''} ${
                  hasRemoveMe ? styles.msBlockMarker : ''
                } ${isFocused ? styles.msBlockFocused : ''} ${
                  keptWithNext ? styles.msBlockKeepWithNext : ''
                } ${
                  selectedIndices.has(block.index) ? styles.msBlockSelected : ''
                }`}
                data-block-index={block.index}
                data-testid={`block-card-${activeChapter.node_id}-${block.index}`}
                onKeyDown={(e) => {
                  if (isDirty && (e.ctrlKey || e.metaKey) && (e.key === 's' || e.key === 'Enter')) {
                    e.preventDefault();
                    void commitDraft();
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
                  {isEditable && isDirty && (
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
                  {KEEP_WITH_NEXT_KINDS.has(block.kind) && (
                    <QButton
                      variant={keptWithNext ? 'secondary' : 'ghost'}
                      size="xs"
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
                    onClick={() => void runDelete(() => deleteBlock(activeChapter.node_id, block.index))}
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
                  <QTextarea
                    value={draftValue}
                    rows={Math.min(7, Math.max(2, Math.ceil(draftValue.length / 95)))}
                    dir={bookDir}
                    ariaLabel={t('edit.blockEditorAria', {
                      index: block.index,
                      kind: BLOCK_KIND_KEYS[block.kind] ? t(BLOCK_KIND_KEYS[block.kind]) : block.kind,
                    })}
                    testId={`block-editor-${activeChapter.node_id}-${block.index}`}
                    onChange={(next) => setTextDraft(draftKey, next === block.text ? null : next)}
                  />
                ) : (
                  <div className={styles.blockTextReadonly} dir={bookDir}>
                    {block.text}
                  </div>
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
