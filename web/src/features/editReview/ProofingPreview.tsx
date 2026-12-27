import { type ReactNode, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { QuireError, type ChapterBreakCandidate, type ChapterView } from '@/client/types';
import { humanizeError } from '@/client/humanizeError';
import { openTextCanvas } from '@/features/canvas/openTextCanvas';
import { InlineRuns } from '@/features/canvas/InlineRuns';
import { alignAttr, headingClass, ReadOnlyBlockContent } from '@/features/canvas/ReadOnlyBlockContent';
import paper from '@/features/canvas/TextEditView.module.css';
import { ChapterBreakDivider } from '@/features/splitChapters/ChapterBreakDivider';
import { useI18n } from '@/i18n';
import { readChapterBlocks } from '@/state/store/chapterWindow';
import { splitCandidateKey } from '@/state/store/helpers';
import type { EditToolState } from '@/state/store/types';
import { nodeDisplayTitle } from '@/state/structureTree';
import { useStudioSelector, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, type QDialogActions, QPendingSpinner, QSegmentedControl, scrollElementIntoContainer } from '@/ui';
import { ChevronLeft, ChevronRight } from '@/ui/icons';
import styles from './EditReview.module.css';

const ARROW_CONTROLS = [
  'input', 'textarea', 'select', '[contenteditable]:not([contenteditable="false"])', '[role="radiogroup"]', '[role="tablist"]',
  '[role="menu"]', '[role="listbox"]', '[role="slider"]', '[role="treeitem"][aria-expanded]', '[data-proof-group]',
].join(',');

interface Hit {
  key: string;
  nodeId: number;
  blockIndex: number | null;
}

interface PreviewProps {
  dialog: QDialogActions;
  hit?: Hit;
  /** The state version of the scan behind this preview. Without one, no scan has an answer. */
  version?: number;
  pulseToken: number;
  position: number;
  total: number;
  visible: boolean;
  pending: boolean;
  /** Why the scan behind this preview failed, when it did. */
  fault?: string;
  busy: boolean;
  excluded?: ReadonlySet<string>;
  marks?: EditToolState['activeChapterMarks'];
  /** How many changes of each block have no result here, by block index. */
  undrawn?: ReadonlyMap<number | null | undefined, number>;
  candidates?: ChapterBreakCandidate[];
  /** A word fix can select After directly. With no replacement, only Now is meaningful. */
  resultView?: { value: 'now' | 'after'; onChange: (view: 'now' | 'after') => void } | null;
  actionBar?: ReactNode;
  onPick: (key: string) => void;
  onToggle?: (key: string, checked: boolean) => void;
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
    void readChapterBlocks(client, nodeId, 80, offset, false).then((chapter) => {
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
  dialog, hit, version, pulseToken, position, total, visible, pending, fault, busy,
  excluded, marks, undrawn, candidates, resultView, actionBar, onPick, onToggle, onStep,
}: PreviewProps) {
  const { t, formatNumber } = useI18n();
  const store = useStudioStoreApi();
  const layout = useStudioSelector((s) => s.volumeSettings?.layout);
  const [localView, setView] = useState<'now' | 'after'>('now');
  const view = resultView === null ? 'now' : resultView?.value ?? localView;
  const stage = useRef<HTMLDivElement>(null);
  const lastPulse = useRef(0);
  const result = usePreviewChapter(visible ? hit : undefined, version);
  const chapter = result?.chapter;
  const breaks = useMemo(() => new Map(candidates?.map((c) => [c.block_index, c])), [candidates]);
  const key = hit?.key;
  const block = hit?.blockIndex;
  const marked = marks?.[block ?? 'title']?.some((mark) => mark.current);
  const step = useRef(onStep);
  useLayoutEffect(() => { step.current = onStep; }, [onStep]);
  useEffect(() => {
    if (!visible) return;
    const panel = stage.current?.closest<HTMLElement>('[role="dialog"]');
    if (!panel || !key || total < 2 || busy) return;
    const navigate = (event: KeyboardEvent) => {
      if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
      if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing || event.defaultPrevented) return;
      const target = event.target;
      if (!(target instanceof Element) || target.closest('[role="dialog"],[role="alertdialog"]') !== panel) return;
      if (panel.querySelector('[data-q-confirm="true"]')) return;
      if (target.closest(ARROW_CONTROLS) || document.activeElement?.closest(ARROW_CONTROLS)) return;
      event.preventDefault();
      step.current(event.key === 'ArrowRight' ? 1 : -1);
    };
    panel.addEventListener('keydown', navigate);
    return () => panel.removeEventListener('keydown', navigate);
  }, [visible, key, total, busy]);

  useLayoutEffect(() => {
    const container = stage.current;
    if (!visible || !container || !chapter || !key) return;
    const target = container.querySelector<HTMLElement>('mark[aria-current=true], [data-active-break]') ??
      container.querySelector<HTMLElement>('[data-proof-block="' + block + '"]');
    if (!target) {
      container.scrollTop = 0;
      return;
    }
    scrollElementIntoContainer(target, { container, block: 'center', behavior: 'instant' });
    if (lastPulse.current === pulseToken) return;
    lastPulse.current = pulseToken;
    const arrival = target.querySelector('button') ?? target;
    arrival.setAttribute('data-proof-arrival', '');
    return () => arrival.removeAttribute('data-proof-arrival');
  }, [visible, chapter, key, block, view, pulseToken, marked]);

  if (!hit || !chapter) {
    return (
      <div ref={stage} className={styles.emptyPreview} data-agent-watch="">
        {result?.error ? humanizeError(result.error, t).message : hit
          ? <QPendingSpinner pending variant="inline" label={t('common.loading')} />
          : fault ?? (!pending && version !== undefined && t('edit.noChanges'))}
      </div>
    );
  }

  const skipped = !!excluded?.has(hit.key);
  const unavailable = hit.blockIndex != null && breaks.get(hit.blockIndex)?.unavailable;
  const bookDir = layout?.text_direction ?? 'ltr';
  const review = { showAfter: view === 'after', footnoteLabel: t('edit.footnoteBadge'), onClickMark: onPick };
  const title = nodeDisplayTitle(chapter);
  return (
    <div className={styles.proof} data-agent-watch="" data-q-tip-outside="">
      <div className={styles.previewBar}>
        <strong className={styles.previewTitle} title={title} data-q-user-text="">{title}</strong>
        {total > 1 && (
          <div className={styles.stepper}>
            <QButton variant="ghost" size="xs" icon={<ChevronLeft />} ariaLabel={t('edit.previousHit')} title={t('edit.previousHit')} tipAbove
              testId="proof-prev" disabled={busy} onClick={() => onStep(-1)} />
            <span data-testid="proof-position">{formatNumber(position, 0)} / {formatNumber(total, 0)}</span>
            <QButton variant="ghost" size="xs" icon={<ChevronRight />} ariaLabel={t('edit.nextHit')} title={t('edit.nextHit')} tipAbove
              testId="proof-next" disabled={busy} onClick={() => onStep(1)} />
          </div>
        )}
        {!candidates && resultView !== null && (
          <span data-q-tip={t('edit.resultViewTip')} data-q-tip-place="above">
            <QSegmentedControl
              value={view}
              onChange={resultView?.onChange ?? setView}
              options={[
                { value: 'now', label: t('edit.resultViewNow') },
                { value: 'after', label: t('edit.resultViewAfter') },
              ]}
              ariaLabel={t('edit.resultView')}
              testId="text-result-view"
            />
          </span>
        )}
        {onToggle && (
          <QButton variant="secondary" size="xs" disabled={busy || Boolean(unavailable)} testId="proof-skip"
            onClick={() => onToggle(hit.key, skipped)}>
            {t(skipped ? 'edit.restore' : 'edit.skip')}
          </QButton>
        )}
        <QButton variant="secondary" size="xs" testId="proof-open-text" disabled={busy} title={t('edit.openTextTip')} tipAbove
          onClick={() => dialog.requestCloseAnd(() => void openTextCanvas(store, hit.nodeId, hit.blockIndex ?? 0))}>
          {t('edit.openText')}
        </QButton>
      </div>
      {actionBar}
      <div ref={stage} className={styles.previewStage} data-testid="proofing-paper">
        <article className={paper.proofingPaper} dir={bookDir}>
          {chapter.blocks[0]?.index === 0 || !chapter.blocks.length ? (
            <h2><InlineRuns {...review} fallbackText={marks?.title ? chapter.title : title} marks={marks?.title} /></h2>
          ) : null}
          {chapter.blocks.map((b) => {
            const candidate = breaks.get(b.index);
            const breakKey = candidate && splitCandidateKey(candidate);
            const missing = undrawn?.get(b.index);
            return (
              <div key={b.index} data-proof-block={b.index} data-active-break={breakKey === hit.key ? '' : undefined}>
                {candidate && breakKey && (
                  <ChapterBreakDivider
                    candidate={candidate}
                    active={hit.key === breakKey}
                    checked={!candidate.unavailable && !excluded?.has(breakKey)}
                    onToggle={busy || candidate.unavailable || !onToggle ? undefined : () => {
                      onPick(breakKey);
                      onToggle(breakKey, !!excluded?.has(breakKey));
                    }}
                  />
                )}
                <div className={[paper.msProse,
                  b.kind === 'heading' ? headingClass(b.heading_level) : b.kind === 'preformatted' ? paper.msPre : '',
                ].join(' ')} data-align={alignAttr(b.align)}>
                  <ReadOnlyBlockContent
                    {...review}
                    block={b}
                    bookDir={bookDir}
                    sceneBreakGlyph={layout?.scene_break_glyph ?? '* * *'}
                    marks={marks?.[b.index]}
                  />
                </div>
                {!!missing && (
                  <p className={styles.unlisted}>
                    {t('replaceSource.moreOmitted', { count: formatNumber(missing, 0) })}
                  </p>
                )}
              </div>
            );
          })}
        </article>
      </div>
    </div>
  );
}
