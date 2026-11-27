import { Check, Image as ImageIcon, Link2, Sparkles, Trash2 } from '@/ui/icons';
import { useEffect, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { findNodeSummary } from '@/state/structureTree';
import { useStudio } from '@/state/studioStore';
import { QButton, QCheckbox, QTextarea, scrollElementIntoContainer } from '@/ui';
import styles from '@/components/studio.module.css';

const EDITABLE_KINDS = new Set(['paragraph', 'heading']);
const KEEP_WITH_NEXT_KINDS = new Set(['paragraph', 'heading', 'scene_break']);

function parseImageBlockText(text: string): { assetId: string | null; caption: string | null } {
  const m = /^\[Image:\s*([^\]]+)\](?:\s*(?:—|-)\s*(.*)|\s*\(alt:\s*(.*)\))?$/s.exec(text.trim());
  if (!m) return { assetId: null, caption: text };
  return {
    assetId: m[1].trim() || null,
    caption: (m[2] ?? m[3] ?? '').trim() || null,
  };
}

export function TextEditView() {
  const { t, formatNumber } = useI18n();
  const {
    structure,
    selectedNodeId,
    activeChapter,
    volumeSettings,
    focusedBlock,
    textDrafts,
    setTextDraft,
    setImagesModalOpen,
    setPageDesignTarget,
    editBlock,
    deleteBlock,
    deleteBlocks,
    toggleKeepWithNext,
    loadMoreBlocks,
  } = useStudio();

  const selectedContainer = useMemo(() => {
    if (!structure || selectedNodeId === null) return null;
    const node = findNodeSummary(structure.tree, selectedNodeId);
    return node && node.children.length > 0 ? node : null;
  }, [structure, selectedNodeId]);

  const [selectedIndices, setSelectedIndices] = useState<Set<number>>(new Set());
  const stageRef = useRef<HTMLDivElement | null>(null);
  const textDraftsRef = useRef(textDrafts);
  useEffect(() => {
    textDraftsRef.current = textDrafts;
  }, [textDrafts]);

  useEffect(() => {
    if (!focusedBlock || !activeChapter || activeChapter.node_id !== focusedBlock.nodeId) return;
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
    });
    return () => window.cancelAnimationFrame(id);
  }, [focusedBlock, activeChapter]);

  if (!activeChapter) {
    return (
      <div className={styles.canvasStage}>
        <p style={{ color: 'var(--q-ink-muted)' }}>{t('edit.selectChapterPrompt')}</p>
      </div>
    );
  }

  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  const keepWithNextSet = new Set(
    volumeSettings?.layout.keep_with_next_blocks?.[String(activeChapter.node_id)] ?? [],
  );

  const toggleSelect = (idx: number, checked: boolean) => {
    setSelectedIndices((prev) => {
      const next = new Set(prev);
      if (checked) next.add(idx);
      else next.delete(idx);
      return next;
    });
  };

  return (
    <div
      ref={stageRef}
      className={`${styles.canvasStage} ${styles.manuscriptStage}`}
      data-testid="text-edit-view"
    >
      <div className={styles.editorContainer}>
        {selectedContainer && (
          <div className={`${styles.banner} ${styles.inlineBanner}`} style={{ marginBottom: 10 }}>
            <span>
              <strong>{selectedContainer.title}</strong> prints as a half-title divider page (showing
              its first chapter below).
            </span>
            <QButton
              variant="secondary"
              size="xs"
              icon={<Sparkles size={12} />}
              onClick={() =>
                setPageDesignTarget({
                  kind: 'divider_page',
                  nodeId: selectedContainer.id,
                  title: selectedContainer.title,
                })
              }
            >
              Customize Divider…
            </QButton>
          </div>
        )}
        <div className={styles.editorHeader}>
          <h2 className={styles.editorTitle} title={activeChapter.title}>
            {activeChapter.title}
          </h2>
          <span className={styles.editorMeta}>
            #{activeChapter.node_id} · {activeChapter.kind} ·{' '}
            {formatNumber(activeChapter.word_count, 0)} words
          </span>

          {selectedIndices.size > 0 && (
            <QButton
              variant="danger"
              size="xs"
              icon={<Trash2 size={13} />}
              testId="btn-delete-selected-blocks"
              onClick={async () => {
                await deleteBlocks(activeChapter.node_id, Array.from(selectedIndices));
                setSelectedIndices(new Set());
              }}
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
            const hasRemoveMe = draftValue.includes('REMOVE ME');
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
                  keepWithNextSet.has(block.index) ? styles.msBlockKeepWithNext : ''
                } ${
                  selectedIndices.has(block.index) ? styles.msBlockSelected : ''
                }`}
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
                    label={`Select block ${block.index}`}
                    hideLabel
                    checked={selectedIndices.has(block.index)}
                    onChange={(c) => toggleSelect(block.index, c)}
                  />
                </div>
                <div className={styles.msTools}>
                  {isEditable && isDirty && (
                    <QButton
                      variant="primary"
                      size="xs"
                      icon={<Check size={13} />}
                      ariaLabel={`Save block ${block.index}`}
                      title={`${t('edit.saveBlock')} (Ctrl+S)`}
                      testId={`save-block-${activeChapter.node_id}-${block.index}`}
                      onClick={commitDraft}
                    >
                      {t('common.save')}
                    </QButton>
                  )}
                  {KEEP_WITH_NEXT_KINDS.has(block.kind) && (
                    <QButton
                      variant={keepWithNextSet.has(block.index) ? 'secondary' : 'ghost'}
                      size="xs"
                      icon={<Link2 size={13} />}
                      ariaLabel={t('edit.keepWithNextAria', { index: block.index })}
                      title={
                        keepWithNextSet.has(block.index)
                          ? t('edit.keepWithNextOnTip')
                          : t('edit.keepWithNextOffTip')
                      }
                      testId={`keep-with-next-${activeChapter.node_id}-${block.index}`}
                      onClick={() => void toggleKeepWithNext(activeChapter.node_id, block.index)}
                    />
                  )}
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Trash2 size={13} />}
                    ariaLabel={`Delete block ${block.index}`}
                    title={t('common.delete')}
                    testId={`delete-block-${activeChapter.node_id}-${block.index}`}
                    onClick={() => void deleteBlock(activeChapter.node_id, block.index)}
                  />
                </div>
                {hasRemoveMe && (
                  <div className={styles.msMarkerTag}>
                    Delete <strong>REMOVE ME</strong> then click Save
                  </div>
                )}
                {block.kind === 'image' ? (() => {
                  const parsed = parseImageBlockText(block.text);
                  return (
                    <div className={styles.msImageCard} data-testid={`image-block-card-${activeChapter.node_id}-${block.index}`}>
                      <div className={styles.msImageCardHead}>
                        <div className={styles.msFigureLabel}>
                          <ImageIcon size={15} aria-hidden="true" />
                          <span>{parsed.assetId ?? t('edit.figureBlock')}</span>
                        </div>
                        <QButton
                          variant="secondary"
                          size="xs"
                          testId={`open-image-block-${activeChapter.node_id}-${block.index}`}
                          onClick={() => setImagesModalOpen(true, parsed.assetId)}
                        >
                          {t('images.openGallery')}…
                        </QButton>
                      </div>
                      {parsed.caption && (
                        <div className={styles.msImageCaption} dir={bookDir}>
                          {parsed.caption}
                        </div>
                      )}
                    </div>
                  );
                })() : isEditable ? (
                  <QTextarea
                    value={draftValue}
                    rows={Math.min(7, Math.max(2, Math.ceil(draftValue.length / 95)))}
                    dir={bookDir}
                    ariaLabel={`Block ${block.index} (${block.kind})`}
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
