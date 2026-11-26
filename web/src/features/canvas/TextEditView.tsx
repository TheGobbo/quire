import { Check, Image as ImageIcon, Trash2 } from '@/ui/icons';
import { useState } from 'react';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QCheckbox, QTextarea } from '@/ui';
import styles from '@/components/studio.module.css';

const EDITABLE_KINDS = new Set(['paragraph', 'heading', 'image']);

export function TextEditView() {
  const { t, formatNumber } = useI18n();
  const {
    activeChapter,
    volumeSettings,
    editBlock,
    deleteBlock,
    deleteBlocks,
    loadMoreBlocks,
  } = useStudio();

  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [selectedIndices, setSelectedIndices] = useState<Set<number>>(new Set());

  if (!activeChapter) {
    return (
      <div className={styles.canvasStage}>
        <p style={{ color: 'var(--q-ink-muted)' }}>{t('edit.selectChapterPrompt')}</p>
      </div>
    );
  }

  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';

  const toggleSelect = (idx: number, checked: boolean) => {
    setSelectedIndices((prev) => {
      const next = new Set(prev);
      if (checked) next.add(idx);
      else next.delete(idx);
      return next;
    });
  };

  return (
    <div className={`${styles.canvasStage} ${styles.manuscriptStage}`} data-testid="text-edit-view">
      <div className={styles.editorContainer}>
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
            const draftValue = drafts[draftKey] ?? block.text;
            const isDirty = draftValue !== block.text;

            return (
              <div
                key={block.index}
                className={`${styles.msBlock} ${isDirty ? styles.msBlockDirty : ''} ${
                  selectedIndices.has(block.index) ? styles.msBlockSelected : ''
                }`}
                data-testid={`block-card-${activeChapter.node_id}-${block.index}`}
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
                      title={t('edit.saveBlock')}
                      testId={`save-block-${activeChapter.node_id}-${block.index}`}
                      onClick={async () => {
                        await editBlock(activeChapter.node_id, block.index, draftValue);
                        setDrafts((prev) => {
                          const copy = { ...prev };
                          delete copy[draftKey];
                          return copy;
                        });
                      }}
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
                {block.kind === 'image' && (
                  <div className={styles.msFigureLabel}>
                    <ImageIcon size={15} aria-hidden="true" />
                    {t('edit.figureBlock')}
                  </div>
                )}

                {isEditable ? (
                  <QTextarea
                    value={draftValue}
                    rows={Math.min(7, Math.max(2, Math.ceil(draftValue.length / 95)))}
                    dir={bookDir}
                    ariaLabel={`Block ${block.index} (${block.kind})`}
                    testId={`block-editor-${activeChapter.node_id}-${block.index}`}
                    onChange={(next) => setDrafts((prev) => ({ ...prev, [draftKey]: next }))}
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
