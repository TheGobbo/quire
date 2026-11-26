import { RefreshCw, Replace, Sparkles, X } from '@/ui/icons';
import { useEffect, useMemo, useState } from 'react';
import type { ReplaceReport, TypographyCleanReport, TypographyDiffSample } from '@/client/types';
import { findNodeSummary } from '@/state/structureTree';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QCheckbox, QInput } from '@/ui';
import styles from '@/components/studio.module.css';

interface DiffSeg {
  kind: 'same' | 'change';
  before: string;
  after: string;
}

/**
 * Character-level diff using a compact LCS on short snippets (<= 220 chars) so multiple
 * straight quotes or dashes in the same paragraph each get their own distinct badge instead
 * of highlighting the whole sentence between the first and last quote.
 */
function computeGlyphDiff(before: string, after: string): DiffSeg[] {
  const a = Array.from(before);
  const b = Array.from(after);
  if (a.length * b.length > 50_000) {
    // Safety fallback for unusually huge snippets.
    let s = 0;
    while (s < a.length && s < b.length && a[s] === b[s]) s++;
    let ea = a.length;
    let eb = b.length;
    while (ea > s && eb > s && a[ea - 1] === b[eb - 1]) {
      ea--;
      eb--;
    }
    const out: DiffSeg[] = [];
    if (s > 0) out.push({ kind: 'same', before: a.slice(0, s).join(''), after: b.slice(0, s).join('') });
    if (ea > s || eb > s) {
      out.push({ kind: 'change', before: a.slice(s, ea).join(''), after: b.slice(s, eb).join('') });
    }
    if (ea < a.length) out.push({ kind: 'same', before: a.slice(ea).join(''), after: b.slice(eb).join('') });
    return out;
  }

  const m = a.length;
  const n = b.length;
  const dp = new Uint16Array((m + 1) * (n + 1));
  const stride = n + 1;
  for (let i = m - 1; i >= 0; i--) {
    for (let j = n - 1; j >= 0; j--) {
      dp[i * stride + j] =
        a[i] === b[j]
          ? dp[(i + 1) * stride + (j + 1)] + 1
          : Math.max(dp[(i + 1) * stride + j], dp[i * stride + (j + 1)]);
    }
  }

  const segs: DiffSeg[] = [];
  let i = 0;
  let j = 0;
  const push = (kind: 'same' | 'change', chB: string, chA: string) => {
    const prev = segs[segs.length - 1];
    if (prev && prev.kind === kind) {
      prev.before += chB;
      prev.after += chA;
    } else {
      segs.push({ kind, before: chB, after: chA });
    }
  };

  while (i < m && j < n) {
    if (a[i] === b[j]) {
      push('same', a[i], b[j]);
      i++;
      j++;
    } else if (dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)]) {
      push('change', a[i], '');
      i++;
    } else {
      push('change', '', b[j]);
      j++;
    }
  }
  while (i < m) {
    push('change', a[i++], '');
  }
  while (j < n) {
    push('change', '', b[j++]);
  }
  return segs;
}

function summarizeChanges(segs: DiffSeg[]): Array<{ pair: string; count: number }> {
  const counts = new Map<string, number>();
  for (const s of segs) {
    if (s.kind !== 'change') continue;
    const label = `${s.before || '∅'} → ${s.after || '∅'}`;
    counts.set(label, (counts.get(label) ?? 0) + 1);
  }
  return Array.from(counts.entries())
    .slice(0, 4)
    .map(([pair, count]) => ({ pair, count }));
}

function DiffCard({
  sample,
  chapterTitle,
  pageRange,
  onJump,
}: {
  sample: TypographyDiffSample;
  chapterTitle: string;
  pageRange: string | null;
  onJump: () => void;
}) {
  const segs = useMemo(() => computeGlyphDiff(sample.before, sample.after), [sample.before, sample.after]);
  const badges = useMemo(() => summarizeChanges(segs), [segs]);

  return (
    <button
      type="button"
      className={styles.diffCardBtn}
      data-testid={`diff-card-${sample.node_id}-${sample.block_index ?? 'title'}`}
      data-q-tip="Jump to this paragraph in Text view"
      onClick={onJump}
    >
      <div className={styles.diffCardHead}>
        <span className={styles.diffLoc} title={chapterTitle}>
          {chapterTitle}
          {sample.block_index !== null && sample.block_index !== undefined
            ? ` · ¶ ${sample.block_index + 1}`
            : ' · Title'}
        </span>
        {pageRange && <span className={styles.diffPage}>{pageRange}</span>}
      </div>

      {badges.length > 0 && (
        <div className={styles.diffChangeChips}>
          {badges.map((b) => (
            <span key={b.pair} className={styles.diffGlyphChip}>
              {b.pair}
              {b.count > 1 ? ` ×${b.count}` : ''}
            </span>
          ))}
        </div>
      )}

      <div className={styles.diffRows}>
        <div className={styles.diffRowBefore}>
          <span className={styles.diffRowTag}>Now</span>
          <span className={styles.diffRowText}>
            {segs.map((seg, i) =>
              seg.kind === 'same' ? (
                <span key={i}>{seg.before}</span>
              ) : seg.before ? (
                <mark key={i} className={styles.diffMarkDel}>
                  {seg.before}
                </mark>
              ) : null,
            )}
          </span>
        </div>
        <div className={styles.diffRowAfter}>
          <span className={styles.diffRowTag}>New</span>
          <span className={styles.diffRowText}>
            {segs.map((seg, i) =>
              seg.kind === 'same' ? (
                <span key={i}>{seg.after}</span>
              ) : seg.after ? (
                <mark key={i} className={styles.diffMarkIns}>
                  {seg.after}
                </mark>
              ) : null,
            )}
          </span>
        </div>
      </div>
    </button>
  );
}

/**
 * Side-by-side docked right panel for Smart Typography and Find & Replace.
 * Keeps the manuscript/spread visible and unblurred, auto-computes live diffs,
 * shows exact character replacements + chapter/paragraph/page location, and jumps on click.
 */
export function EditToolPanel() {
  const { t, tp } = useI18n();
  const {
    rightToolPanel,
    setRightToolPanel,
    structure,
    diagnostics,
    selectedNodeId,
    jumpToBlock,
    replaceText,
    applySmartTypography,
  } = useStudio();

  const [findStr, setFindStr] = useState('');
  const [replaceStr, setReplaceStr] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(true);
  const [includeTitles, setIncludeTitles] = useState(false);
  const [findScopeCurrent, setFindScopeCurrent] = useState(false);
  const [replacePreview, setReplacePreview] = useState<ReplaceReport | null>(null);

  const [smartScopeCurrent, setSmartScopeCurrent] = useState(false);
  const [smartPreview, setSmartPreview] = useState<TypographyCleanReport | null>(null);
  const [scanning, setScanning] = useState(false);

  // Auto-run Smart Typography dry-run on open and whenever chapter scope changes.
  useEffect(() => {
    if (rightToolPanel !== 'smart' || !structure) return;
    let cancelled = false;
    const id = window.setTimeout(() => {
      setScanning(true);
      void applySmartTypography({
        scopeNodeIds: smartScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
        dryRun: true,
      }).then((res) => {
        if (!cancelled) {
          setSmartPreview(res);
          setScanning(false);
        }
      });
    }, 0);
    return () => {
      cancelled = true;
      window.clearTimeout(id);
    };
  }, [rightToolPanel, structure, smartScopeCurrent, selectedNodeId, applySmartTypography]);

  // Auto-run Find & Replace dry-run (debounced) as query/options change.
  useEffect(() => {
    if (rightToolPanel !== 'find' || !structure) return;
    if (!findStr) {
      const clearId = window.setTimeout(() => setReplacePreview(null), 0);
      return () => window.clearTimeout(clearId);
    }
    let cancelled = false;
    const id = window.setTimeout(() => {
      setScanning(true);
      void replaceText({
        scopeNodeIds: findScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
        find: findStr,
        replace: replaceStr,
        caseSensitive,
        dryRun: true,
        includeTitles,
      }).then((res) => {
        if (!cancelled) {
          setReplacePreview(res);
          setScanning(false);
        }
      });
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(id);
    };
  }, [
    rightToolPanel,
    structure,
    findStr,
    replaceStr,
    caseSensitive,
    includeTitles,
    findScopeCurrent,
    selectedNodeId,
    replaceText,
  ]);

  if (!rightToolPanel || !structure) return null;

  const describeNode = (nodeId: number) => {
    const node = findNodeSummary(structure.tree, nodeId);
    const title = node?.title ?? `Chapter #${nodeId}`;
    const metric = diagnostics?.chapters.find((c) => c.node_id === nodeId);
    const pageRange = metric
      ? metric.start_page === metric.end_page
        ? `p. ${metric.start_page}`
        : `pp. ${metric.start_page}–${metric.end_page}`
      : null;
    return { title, pageRange };
  };

  if (rightToolPanel === 'smart') {
    const totalChanges =
      (smartPreview?.blocks_modified ?? 0) + (smartPreview?.titles_modified ?? 0);

    return (
      <aside
        className={styles.rightToolPanel}
        aria-label={t('edit.smartTypography')}
        data-testid="smart-typography-dialog"
      >
        <div className={styles.rightPanelHeader}>
          <div className={styles.ribbonRow}>
            <Sparkles size={15} aria-hidden="true" />
            <strong>{t('edit.smartTypography')}</strong>
          </div>
          <QButton
            variant="ghost"
            size="xs"
            icon={<X size={14} />}
            ariaLabel={t('common.close')}
            onClick={() => setRightToolPanel(null)}
          />
        </div>

        <div className={styles.rightPanelControls}>
          <div className={styles.blockCardHeader}>
            <QCheckbox
              label={t('edit.scopeCurrentChapter')}
              checked={smartScopeCurrent}
              disabled={selectedNodeId === null}
              testId="smart-scope-current"
              onChange={setSmartScopeCurrent}
            />
            <QButton
              variant="ghost"
              size="xs"
              icon={<RefreshCw size={12} />}
              ariaLabel={t('edit.dryRun')}
              title={t('edit.dryRun')}
              testId="btn-smart-dry-run"
              onClick={async () => {
                setScanning(true);
                const res = await applySmartTypography({
                  scopeNodeIds:
                    smartScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                  dryRun: true,
                });
                setSmartPreview(res);
                setScanning(false);
              }}
            />
          </div>
          <div className={styles.rightPanelSummary}>
            {scanning ? (
              <span>{t('common.loading')}</span>
            ) : smartPreview ? (
              totalChanges === 0 ? (
                <span>{t('edit.noChanges')}</span>
              ) : (
                <>
                  <QBadge tone="accent">{tp('edit.matchesSummary', totalChanges)}</QBadge>
                  <span className={styles.diffHintClick}>{t('edit.clickToJump')}</span>
                </>
              )
            ) : null}
          </div>
        </div>

        <div className={styles.rightPanelList}>
          {smartPreview && smartPreview.samples.length > 0 && (
            <div className={styles.diffListFull}>
              {smartPreview.samples.map((s, idx) => {
                const { title, pageRange } = describeNode(s.node_id);
                return (
                  <DiffCard
                    key={`${s.node_id}-${s.block_index ?? 't'}-${idx}`}
                    sample={s}
                    chapterTitle={title}
                    pageRange={pageRange}
                    onJump={() => void jumpToBlock(s.node_id, s.block_index ?? 0)}
                  />
                );
              })}
            </div>
          )}
        </div>

        <div className={styles.rightPanelFooter}>
          <QButton variant="secondary" size="sm" onClick={() => setRightToolPanel(null)}>
            {t('common.close')}
          </QButton>
          <QButton
            variant="primary"
            size="sm"
            disabled={totalChanges === 0}
            testId="btn-smart-apply"
            onClick={async () => {
              await applySmartTypography({
                scopeNodeIds:
                  smartScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                dryRun: false,
              });
              setRightToolPanel(null);
            }}
          >
            {t('edit.applySmart')}
          </QButton>
        </div>
      </aside>
    );
  }

  const totalMatches = replacePreview?.replacements ?? 0;

  return (
    <aside
      className={styles.rightToolPanel}
      aria-label={t('edit.findReplace')}
      data-testid="find-replace-dialog"
    >
      <div className={styles.rightPanelHeader}>
        <div className={styles.ribbonRow}>
          <Replace size={15} aria-hidden="true" />
          <strong>{t('edit.findReplace')}</strong>
        </div>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={14} />}
          ariaLabel={t('common.close')}
          onClick={() => setRightToolPanel(null)}
        />
      </div>

      <div className={styles.rightPanelControls}>
        <QInput
          label={t('edit.findLabel')}
          value={findStr}
          testId="input-find-text"
          onChange={setFindStr}
        />
        <QInput
          label={t('edit.replaceLabel')}
          value={replaceStr}
          testId="input-replace-text"
          onChange={setReplaceStr}
        />
        <div className={styles.formRow}>
          <QCheckbox
            label={t('edit.caseSensitive')}
            checked={caseSensitive}
            onChange={setCaseSensitive}
          />
          <QCheckbox
            label={t('edit.includeTitles')}
            checked={includeTitles}
            onChange={setIncludeTitles}
          />
          <QCheckbox
            label={t('edit.scopeCurrentChapter')}
            checked={findScopeCurrent}
            disabled={selectedNodeId === null}
            onChange={setFindScopeCurrent}
          />
        </div>
        <div className={styles.blockCardHeader}>
          <div className={styles.rightPanelSummary}>
            {scanning ? (
              <span>{t('common.loading')}</span>
            ) : replacePreview ? (
              totalMatches === 0 ? (
                <span>{t('edit.noChanges')}</span>
              ) : (
                <>
                  <QBadge tone="accent">{tp('edit.matchesSummary', totalMatches)}</QBadge>
                  <span className={styles.diffHintClick}>{t('edit.clickToJump')}</span>
                </>
              )
            ) : null}
          </div>
          <QButton
            variant="ghost"
            size="xs"
            disabled={!findStr}
            icon={<RefreshCw size={12} />}
            ariaLabel={t('edit.dryRun')}
            title={t('edit.dryRun')}
            testId="btn-replace-dry-run"
            onClick={async () => {
              if (!findStr) return;
              setScanning(true);
              const res = await replaceText({
                scopeNodeIds:
                  findScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                find: findStr,
                replace: replaceStr,
                caseSensitive,
                dryRun: true,
                includeTitles,
              });
              setReplacePreview(res);
              setScanning(false);
            }}
          />
        </div>
      </div>

      <div className={styles.rightPanelList}>
        {replacePreview && replacePreview.samples.length > 0 && (
          <div className={styles.diffListFull}>
            {replacePreview.samples.map((s, idx) => {
              const { title, pageRange } = describeNode(s.node_id);
              return (
                <DiffCard
                  key={`${s.node_id}-${s.block_index ?? 't'}-${idx}`}
                  sample={s}
                  chapterTitle={title}
                  pageRange={pageRange}
                  onJump={() => void jumpToBlock(s.node_id, s.block_index ?? 0)}
                />
              );
            })}
          </div>
        )}
      </div>

      <div className={styles.rightPanelFooter}>
        <QButton variant="secondary" size="sm" onClick={() => setRightToolPanel(null)}>
          {t('common.close')}
        </QButton>
        <QButton
          variant="primary"
          size="sm"
          disabled={!findStr || totalMatches === 0}
          testId="btn-replace-apply"
          onClick={async () => {
            if (!findStr) return;
            await replaceText({
              scopeNodeIds:
                findScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
              find: findStr,
              replace: replaceStr,
              caseSensitive,
              dryRun: false,
              includeTitles,
            });
            setReplacePreview(null);
            setRightToolPanel(null);
          }}
        >
          {t('edit.applyReplace')}
        </QButton>
      </div>
    </aside>
  );
}
