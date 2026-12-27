import { createPortal } from 'react-dom';
import { type ReactNode, type Ref, useEffect, useId, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { ruleAwaitsText } from '@/state/store/helpers';
import { type ProofingTool, useStudioSelector, useStudioShallow } from '@/state/studioStore';
import {
  QButton, type QDialogActions, QPendingSpinner, QScrollCue, QSegmentedControl, QWindowedList,
  type QWindowedListHandle, useVerticalScrollEdges,
} from '@/ui';
import { BookOpen, ChevronDown, ChevronUp, RefreshCw, SlidersHorizontal } from '@/ui/icons';
import { EditScope } from './EditScope';
import type { useReviewRules } from './proofingReviewHooks';
import styles from './EditReview.module.css';

export const proofingTools = {
  find: { title: 'edit.findReplace', id: 'find-replace-dialog', rescan: 'btn-replace-dry-run' },
  smart: { title: 'edit.smartTypography', id: 'smart-typography-dialog', rescan: 'btn-smart-dry-run' },
  words: { title: 'words.title', id: 'review-words-dialog', rescan: 'btn-words-rescan' },
  chapters: { title: 'chapterSplit.title', id: 'split-chapters-panel', rescan: 'btn-split-chapters-rescan' },
} as const;

export interface ProofingReviewBodyProps<T extends ProofingTool> {
  tool: T;
  slots: {
    compact: boolean;
    applying: boolean;
    setApplying: (pending: boolean) => void;
    dialog: QDialogActions;
    header: HTMLElement | null;
    footer: HTMLElement | null;
    mobileSwitcher: ReactNode;
  };
  onClose: () => void;
}

interface FrameProps extends Omit<ProofingReviewBodyProps<ProofingTool>, 'onClose'>, ReturnType<typeof useReviewRules> {
  refreshing: boolean;
  onRescan: () => void;
  intro?: ReactNode;
  scopeNote?: ReactNode;
  aboveRules?: ReactNode;
  dictionary?: { label: string; content: ReactNode };
  onHistory?: (forward: boolean) => void;
  rules: ReactNode;
  rulesSummary: string;
  primaryAction: ReactNode;
  preview: ReactNode;
  showingPreview: boolean;
  setPreview: (preview: boolean) => void;
  children: ReactNode;
}

export function ProofingRescanButton({ tool, refreshing, onRescan }: Pick<FrameProps, 'tool' | 'refreshing' | 'onRescan'>) {
  const { t } = useI18n();
  const disabled = useStudioSelector((s) => tool === 'chapters'
    ? ruleAwaitsText(s.splitTool.rule)
    : tool === 'find' && !s.editTool.findQuery);
  return (
    <QButton
      variant="ghost"
      size="xs"
      disabled={disabled}
      icon={<QPendingSpinner pending={refreshing} variant="compact" label={t('common.loading')} fallback={<RefreshCw size={14} />} />}
      ariaLabel={t('edit.dryRun')}
      title={t('edit.dryRun')}
      testId={proofingTools[tool].rescan}
      onClick={onRescan}
    />
  );
}

function useProofingKeys(
  tool: ProofingTool, slots: ProofingReviewBodyProps<ProofingTool>['slots'],
  setPreview: (show: boolean) => void,
  onHistory: FrameProps['onHistory'],
) {
  const { applying } = slots;
  const setProofingTool = useStudioSelector((s) => s.setProofingTool);
  const body = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const dialog = body.current?.closest<HTMLElement>('[role="dialog"]');
    if (!dialog) return;
    const find = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.isComposing || e.altKey) return;
      if (!(e.target instanceof Element) || e.target.closest('[role="dialog"],[role="alertdialog"]') !== dialog) return;
      const key = e.key.toLowerCase();
      // The dialog shell already prevents native undo outside fields. This pass owns book history.
      if (onHistory && (key === 'z' || key === 'y') && !e.target.closest('input,textarea,[contenteditable]')) {
        e.preventDefault();
        if (!applying) onHistory(key === 'y' || e.shiftKey);
        return;
      }
      if (key !== 'f' || e.defaultPrevented) return;
      e.preventDefault();
      if (applying) return;
      const showFind = () => {
        setPreview(false);
        setProofingTool('find');
        requestAnimationFrame(() => document.querySelector<HTMLInputElement>('#proofing-search')?.select());
      };
      if (tool === 'find') showFind();
      else slots.dialog.requestGuard(showFind);
    };
    dialog.addEventListener('keydown', find);
    return () => dialog.removeEventListener('keydown', find);
  }, [setProofingTool, setPreview, applying, tool, slots.dialog, onHistory]);
  return body;
}

export function ProofingReviewFrame({
  tool, panel, setPanel, slots, refreshing, onRescan, intro, scopeNote, aboveRules,
  dictionary, rules, rulesSummary, onHistory,
  primaryAction, children, preview, showingPreview, setPreview,
}: FrameProps) {
  const { t } = useI18n();
  const { compact, header, footer, mobileSwitcher, dialog, applying } = slots;
  const body = useProofingKeys(tool, slots, setPreview, onHistory);
  const settings = useRef<HTMLDivElement>(null);
  const panelId = useId();
  const trigger = useRef<HTMLButtonElement | null>(null);
  const { canScrollBottom } = useVerticalScrollEdges(settings);
  const sidebarVisible = !compact || !showingPreview;

  // The first Escape belongs to the innermost popup, then the disclosure, then the dialog.
  useEffect(() => {
    const owner = body.current?.closest<HTMLElement>('[role="dialog"]');
    if (!owner || !panel || !sidebarVisible) return;
    const escape = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;
      if (!(event.target instanceof Element) || event.target.closest('[role="dialog"],[role="alertdialog"]') !== owner) return;
      if (owner.querySelector('[data-q-confirm="true"], [aria-haspopup][aria-expanded="true"], [role="combobox"][aria-expanded="true"]')) return;
      event.preventDefault();
      event.stopPropagation();
      trigger.current?.focus();
      setPanel(null);
    };
    owner.addEventListener('keydown', escape);
    return () => owner.removeEventListener('keydown', escape);
  }, [panel, setPanel, body, sidebarVisible]);

  const disclosure = (kind: 'rules' | 'dictionary', label: string) => {
    const open = panel === kind;
    const isRules = kind === 'rules';
    const Icon = isRules ? SlidersHorizontal : BookOpen;
    const Chevron = open ? ChevronUp : ChevronDown;
    return (
      <button type="button" className={styles.reviewRuleLineBtn}
        data-testid={isRules ? 'btn-edit-open-rules' : 'word-dictionary'}
        aria-expanded={open} aria-controls={open ? panelId : undefined}
        ref={open ? trigger : undefined}
        onClick={() => setPanel(open ? null : kind)}>
        <Icon size={14} aria-hidden="true" />
        <span className={styles.reviewRuleHeading} title={label}>{label}</span>
        {isRules && <span className={styles.reviewRuleSummary} title={rulesSummary}>{rulesSummary}</span>}
        <Chevron size={14} aria-hidden="true" />
      </button>
    );
  };

  return (
    <>
      {header && createPortal(
        <ProofingRescanButton tool={tool} refreshing={refreshing} onRescan={onRescan} />,
        header,
      )}
      {footer && createPortal(
        <>
          <QButton variant="secondary" size="sm" dialogDismiss testId="btn-edit-review-close" disabled={applying} onClick={dialog.requestClose}>
            {t(tool === 'words' ? 'common.close' : 'common.cancel')}
          </QButton>
          {primaryAction}
        </>,
        footer,
      )}
      <div ref={body} className={styles.studio}>
        {compact && (
          <div className={styles.toolbar}>
            {mobileSwitcher}
            <QSegmentedControl
              value={showingPreview ? 'preview' : 'hits'}
              onChange={(tab) => setPreview(tab === 'preview')}
              ariaLabel={t('edit.preview')}
              options={[
                { value: 'hits', label: t('edit.hits'), testId: 'proofing-hits' },
                { value: 'preview', label: t('edit.preview'), testId: 'proofing-preview' },
              ]}
            />
          </div>
        )}
        <div className={styles.columns}>
          <div className={styles.reviewBody} hidden={!sidebarVisible}>
            <div className={styles.settings}>
              <div ref={settings} className={styles.settingsScroll} data-testid="proofing-settings">
                <div className={styles.scopeRow}>
                  <EditScope />
                  {scopeNote}
                </div>
                {aboveRules}
                <div className={styles.disclosures}>
                  {disclosure('rules', t('edit.rulesHeading'))}
                  {dictionary && disclosure('dictionary', dictionary.label)}
                </div>
                {panel && (
                  <div id={panelId} role="region" aria-label={t(panel === 'rules' ? 'edit.rulesHeading' : 'words.dictionary')}>
                    {panel === 'rules' ? <>{intro}{rules}</> : dictionary?.content}
                  </div>
                )}
              </div>
              <QScrollCue visible={canScrollBottom} />
            </div>
            {children}
          </div>
          <div className={styles.preview} hidden={compact && !showingPreview}>
            {preview}
          </div>
        </div>
      </div>
    </>
  );
}

export function ProofingDraftsNote({ dialog }: { dialog: QDialogActions }) {
  const { tp } = useI18n();
  const { textDraftCount, jumpToTextDraft, patchEditTool } = useStudioShallow((s) => ({
    textDraftCount: Object.keys(s.textDrafts).length,
    jumpToTextDraft: s.jumpToTextDraft,
    patchEditTool: s.patchEditTool,
  }));
  if (textDraftCount === 0) return null;
  return (
    <QButton
      variant="ghost"
      size="xs"
      className={styles.reviewNoticeBtn}
      testId="edit-panel-drafts-note"
      onClick={() => dialog.requestCloseAnd(() => {
        patchEditTool({ findQuery: '' });
        jumpToTextDraft();
      })}
    >
      {tp('edit.unsavedDraftsShort', textDraftCount)}
    </QButton>
  );
}

interface ProofingReviewListProps<T> {
  listRef: Ref<QWindowedListHandle>;
  rows: readonly T[];
  rowHeight: number;
  getRowHeight?: (row: T) => number;
  itemKey: (row: T) => string;
  renderRow: (row: T) => ReactNode;
  role: 'tree' | 'list';
  ariaLabel: string;
  testId: string;
  /** Shown in place of the list while it has no rows. */
  empty: ReactNode;
  /** Group rows stick to the top while the reader scrolls through their children. */
  isGroupRow?: (row: T) => boolean;
  renderStickyGroup?: (row: T) => ReactNode;
}

/** Windowed review list with an empty state and an optional sticky group header. */
export function ProofingReviewList<T>({
  listRef,
  rows,
  rowHeight,
  getRowHeight,
  itemKey,
  renderRow,
  role,
  ariaLabel,
  testId,
  empty,
  isGroupRow,
  renderStickyGroup,
}: ProofingReviewListProps<T>) {
  const [visibleFirst, setVisibleFirst] = useState(0);

  // Sticky group header when scrolled inside an expanded group.
  const stickyGroup = useMemo(() => {
    if (!isGroupRow || visibleFirst <= 0 || rows.length === 0) return null;
    const firstRow = rows[Math.min(visibleFirst, rows.length - 1)];
    if (!firstRow || isGroupRow(firstRow)) return null;
    for (let i = Math.min(visibleFirst, rows.length - 1); i >= 0; i--) {
      if (isGroupRow(rows[i])) return rows[i];
    }
    return null;
  }, [rows, visibleFirst, isGroupRow]);

  return (
    <div className={styles.reviewListHost}>
      {stickyGroup && renderStickyGroup && (
        <div className={styles.reviewStickyHead} data-proof-group="">{renderStickyGroup(stickyGroup)}</div>
      )}

      {rows.length === 0 ? (
        <div className={styles.reviewEmpty}>{empty}</div>
      ) : (
        <QWindowedList
          listRef={listRef}
          items={rows}
          rowHeight={rowHeight}
          getRowHeight={getRowHeight}
          overscan={4}
          role={role}
          ariaLabel={ariaLabel}
          className={styles.reviewTree}
          testId={testId}
          itemKey={itemKey}
          onVisibleRangeChange={({ first }) => setVisibleFirst(first)}
          renderItem={renderRow}
        />
      )}
    </div>
  );
}
