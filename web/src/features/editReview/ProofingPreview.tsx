import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { QuireError, type ChapterBreakCandidate, type ChapterView } from '@/client/types';
import { humanizeError } from '@/client/humanizeError';
import { InlineRuns } from '@/features/canvas/InlineRuns';
import { alignAttr, headingClass, ReadOnlyBlockContent } from '@/features/canvas/ReadOnlyBlockContent';
import paper from '@/features/canvas/TextEditView.module.css';
import { ChapterBreakDivider } from '@/features/splitChapters/ChapterBreakDivider';
import { useI18n } from '@/i18n';
import { readChapterBlocks } from '@/state/store/chapterWindow';
import { splitCandidateKey } from '@/state/store/helpers';
import type { EditToolState } from '@/state/store/types';
import { nodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QPendingSpinner, QSegmentedControl, scrollElementIntoContainer } from '@/ui';
import { ChevronLeft, ChevronRight } from '@/ui/icons';
import styles from './EditReview.module.css';

interface Hit {
  key: string;
  nodeId: number;
  blockIndex: number | null;
}

interface PreviewProps {
  hit?: Hit;
  version?: number;
  position: number;
  total: number;
  visible: boolean;
  pending: boolean;
  busy: boolean;
  excluded: ReadonlySet<string>;
  marks?: EditToolState['activeChapterMarks'];
  candidates?: ChapterBreakCandidate[];
  onPick: (key: string) => void;
  onToggle: (key: string, checked: boolean) => void;
  onStep: (delta: 1 | -1) => void;
}

function usePreviewChapter(hit: Hit | undefined, version: number | undefined) {
  const store = useStudioStoreApi();
  const { client, projectGen } = useStudioShallow((s) => ({ client: s.client, projectGen: s.projectGen }));
  const nodeId = hit?.nodeId;
  // Keep a margin on both sides of a group of nearby hits so stepping reuses the same read.
  const offset = Math.max(0, Math.floor((hit?.blockIndex ?? 0) / 40) * 40 - 20);
  const request = useMemo(() => ({ nodeId, offset, version, projectGen }), [nodeId, offset, version, projectGen]);
  const [result, setResult] = useState<{ request: typeof request; chapter?: ChapterView; error?: unknown }>();
  useEffect(() => {
    if (!client || nodeId === undefined) return;
    let cancelled = false;
    const current = () => !cancelled && store.getState().projectGen === projectGen;
    void readChapterBlocks(client, nodeId, 80, offset).then((chapter) => {
      if (!current() || chapter.node_id !== nodeId) return;
      if (chapter.state_version != null && version != null && chapter.state_version !== version) {
        setResult({ request, error: new QuireError('Chapter changed', 'stale_preview') });
        return;
      }
      setResult({ request, chapter });
    }, (error: unknown) => {
      if (current()) setResult({ request, error });
    });
    return () => { cancelled = true; };
  }, [client, store, nodeId, offset, version, projectGen, request]);
  // A request can change before effect cleanup. Never render the previous chapter in that frame.
  return result?.request === request ? result : undefined;
}

export function ProofingPreview({
  hit, version, position, total, visible, pending, busy, excluded, marks, candidates, onPick, onToggle, onStep,
}: PreviewProps) {
  const { t, formatNumber } = useI18n();
  const { layout, jumpToBlock, patchEditTool, setProofingTool } = useStudioShallow((s) => ({
    layout: s.volumeSettings?.layout,
    jumpToBlock: s.jumpToBlock,
    patchEditTool: s.patchEditTool,
    setProofingTool: s.setProofingTool,
  }));
  const [view, setView] = useState<'now' | 'after'>('now');
  const stage = useRef<HTMLDivElement>(null);
  const result = usePreviewChapter(visible ? hit : undefined, version);
  const chapter = result?.chapter;
  const breaks = useMemo(() => new Map(candidates?.map((c) => [c.block_index, c])), [candidates]);
  const key = hit?.key;
  const block = hit?.blockIndex;
  useLayoutEffect(() => {
    const container = stage.current;
    if (!visible || !container || !chapter || !key) return;
    const target = container.querySelector<HTMLElement>('mark[aria-current=true], [data-active-break]') ??
      container.querySelector<HTMLElement>('[data-proof-block="' + block + '"]');
    if (target) scrollElementIntoContainer(target, { container, block: 'center', behavior: 'instant' });
    else container.scrollTop = 0;
  }, [visible, chapter, key, block, view]);

  if (!hit || !chapter) {
    return (
      <div className={styles.emptyPreview}>
        {result?.error ? humanizeError(result.error, t).message : hit
          ? <QPendingSpinner pending variant="inline" label={t('common.loading')} />
          : !pending && t('edit.noChanges')}
      </div>
    );
  }

  const skipped = excluded.has(hit.key);
  const unavailable = hit.blockIndex != null && breaks.get(hit.blockIndex)?.unavailable;
  const bookDir = layout?.text_direction ?? 'ltr';
  const review = { showAfter: view === 'after', footnoteLabel: t('edit.footnoteBadge'), onClickMark: onPick };
  const title = nodeDisplayTitle(chapter);
  return (
    <>
      <div className={styles.previewBar}>
        <strong className={styles.previewTitle} title={title} data-q-user-text="">{title}</strong>
        <div className={styles.stepper}>
          <QButton variant="ghost" size="xs" icon={<ChevronLeft />} ariaLabel={t('edit.findPrev')}
            disabled={total < 2} testId="proof-prev" onClick={() => onStep(-1)} />
          <span data-testid="proof-position">{formatNumber(position, 0)} / {formatNumber(total, 0)}</span>
          <QButton variant="ghost" size="xs" icon={<ChevronRight />} ariaLabel={t('edit.findNext')}
            disabled={total < 2} testId="proof-next" onClick={() => onStep(1)} />
        </div>
        {!candidates && (
          <span data-q-tip={t('edit.resultViewTip')}>
            <QSegmentedControl
              value={view}
              onChange={setView}
              options={[
                { value: 'now', label: t('edit.resultViewNow') },
                { value: 'after', label: t('edit.resultViewAfter') },
              ]}
              ariaLabel={t('edit.resultView')}
              testId="text-result-view"
            />
          </span>
        )}
        <QButton variant="secondary" size="xs" disabled={busy || Boolean(unavailable)} testId="proof-skip"
          onClick={() => onToggle(hit.key, skipped)}>
          {t(skipped ? 'edit.restore' : 'edit.skip')}
        </QButton>
        <QButton variant="secondary" size="xs" testId="proof-open-text" disabled={busy} onClick={() => {
          // The explicit destination takes precedence over the ribbon's first match.
          patchEditTool({ findQuery: '' });
          setProofingTool(null);
          void jumpToBlock(hit.nodeId, hit.blockIndex ?? 0);
        }}>
          {t('edit.openText')}
        </QButton>
      </div>
      <div ref={stage} className={styles.previewStage} data-testid="proofing-paper">
        <article className={paper.proofingPaper} dir={bookDir}>
          {chapter.blocks[0]?.index === 0 || !chapter.blocks.length ? (
            <h2><InlineRuns {...review} fallbackText={marks?.title ? chapter.title : title} marks={marks?.title} /></h2>
          ) : null}
          {chapter.blocks.map((b) => {
            const candidate = breaks.get(b.index);
            const breakKey = candidate && splitCandidateKey(candidate);
            return (
              <div key={b.index} data-proof-block={b.index} data-active-break={breakKey === hit.key ? '' : undefined}>
                {candidate && breakKey && (
                  <ChapterBreakDivider
                    candidate={candidate}
                    active={hit.key === breakKey}
                    checked={!candidate.unavailable && !excluded.has(breakKey)}
                    onToggle={busy || candidate.unavailable ? undefined : () => {
                      onPick(breakKey);
                      onToggle(breakKey, excluded.has(breakKey));
                    }}
                  />
                )}
                <div className={b.kind === 'heading' ? paper.msProse + ' ' + headingClass(b.heading_level) : paper.msProse} data-align={alignAttr(b.align)}>
                  <ReadOnlyBlockContent
                    {...review}
                    block={b}
                    bookDir={bookDir}
                    sceneBreakGlyph={layout?.scene_break_glyph ?? '* * *'}
                    marks={marks?.[b.index]}
                  />
                </div>
              </div>
            );
          })}
        </article>
      </div>
    </>
  );
}
