import { useEffect, useMemo, useRef, useState } from 'react';
import type { StructureReport } from '@/client/types';
import { formatStructuredWarning, humanizeError } from '@/client/humanizeError';
import { useDirtyGuard, useDirtyState, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { activeModalOf, useStudioShallow } from '@/state/studioStore';
import {
  BUSY_CARD_DELAY_MS,
  QBadge,
  QBusyCard,
  QButton,
  QDialog,
  QOptionsDialog,
  useDelayedPending,
  usePhoneLayout,
} from '@/ui';
import { TriangleAlert } from '@/ui/icons';
import {
  buildSplitsSections,
  type SplitsFormValues,
  type SplitsPart,
  type SplitsView,
} from './splits.options';
import { SplitsList } from './SplitsList';
import { useSplitsEditor } from './useSplitsEditor';
import { VolumeBar } from './VolumeBar';
import styles from './Splits.module.css';

// The shell's stage needs the xl frame's definite height to give the chapter list its room.
const DIALOG_SIZE = 'xl';

/** Shown while the dialog reads the complete literary tree, or why it could not. */
function SplitBooksLoading({ error, onClose }: { error: unknown; onClose: () => void }) {
  const { t } = useI18n();
  const visible = useDelayedPending(!error, BUSY_CARD_DELAY_MS);
  return (
    <QDialog
      bodyLayout="fill"
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={t('structure.explicitTitle')}
      size={DIALOG_SIZE}
      testId="split-books-dialog"
    >
      {error ? (
        <div className={styles.statusError} role="alert" data-testid="split-books-load-error">
          <TriangleAlert size={13} aria-hidden="true" />
          <span>{humanizeError(error, t).message}</span>
        </div>
      ) : (
        <div className={styles.loadingStage} data-testid="split-books-loading">
          {visible && <QBusyCard label={t('pane.loadingChapters')} timed />}
        </div>
      )}
    </QDialog>
  );
}

interface SplitBooksEditorProps {
  structure: StructureReport;
  initialTargetPages?: number;
  onClose: () => void;
}

/**
 * Split into Books on the options shell without a rail: the settings beside the to-scale volume
 * bar, the chapter list under the bar (after the settings on a phone), and Cancel / Apply.
 */
function SplitBooksEditor({ structure, initialTargetPages, onClose }: SplitBooksEditorProps) {
  const i18n = useI18n();
  const { t } = i18n;
  const phone = usePhoneLayout();
  const editor = useSplitsEditor({ structure, initialTargetPages, onApplied: onClose });
  const { applying } = editor;

  const [dirty, setDirty, isDirty] = useDirtyState(false);
  useReportDirty(editor.isDirty, setDirty);
  const dirtyGuard = useDirtyGuard(
    dirty,
    () => {
      editor.cancelEditing();
      setDirty(false);
    },
    isDirty,
  );

  // Focus on open: the first handle when the book is split and the bar is to scale, else the target.
  useEffect(() => {
    window.requestAnimationFrame(() => {
      const handle = editor.firstHandleRef.current;
      if (editor.draft.splitIndices.length > 0 && !editor.overview && handle) {
        handle.focus();
      } else {
        document
          .querySelector<HTMLInputElement>(
            '[data-testid="split-books-dialog"] [data-testid="split-target-pages"]',
          )
          ?.focus();
      }
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const values = useMemo<SplitsFormValues>(
    () => ({
      targetPages: editor.targetPages,
      keepGroups: editor.keepGroups,
      subtitlePattern: editor.draft.subtitlePattern,
    }),
    [editor.targetPages, editor.keepGroups, editor.draft.subtitlePattern],
  );

  const onChange = (patch: Partial<SplitsFormValues>) => {
    if (patch.targetPages !== undefined) editor.setTargetPages(patch.targetPages);
    if (patch.keepGroups !== undefined) editor.setKeepGroups(patch.keepGroups);
    if (patch.subtitlePattern !== undefined) editor.setSubtitlePattern(patch.subtitlePattern);
  };

  const sections = buildSplitsSections({
    i18n,
    applying,
    suggestion: editor.suggestion
      ? {
          books: editor.suggestion.volumes.length,
          largestPages: editor.sugLargestPages,
          overshoot: editor.sugHasOvershoot,
          pending: editor.suggestionStale,
        }
      : null,
    suggestionApplied: editor.barMatchesSuggestion,
    insideGroupTitle: editor.insideGroupTitle,
    onSuggest: editor.suggest,
    after: phone ? <SplitsList editor={editor} /> : undefined,
  });

  const statusNote = editor.previewError ? (
    <span className={styles.statusError} role="alert" data-testid="splits-preview-error">
      <TriangleAlert size={13} aria-hidden="true" />
      <span>{humanizeError(editor.previewError, t).message}</span>
    </span>
  ) : editor.unassignedNonBoilerplate.length > 0 ? (
    <span className={styles.statusWarn} data-testid="splits-unassigned-note">
      <TriangleAlert size={13} aria-hidden="true" />
      <span>{t('pane.excludedSection', { count: editor.unassignedNonBoilerplate.length })}</span>
      <QButton
        variant="ghost"
        size="xs"
        held={applying}
        testId="split-include-all"
        onClick={editor.includeUnassigned}
      >
        {t('structure.splitTakeUnassigned')}
      </QButton>
    </span>
  ) : null;

  const shownNotToScale = editor.notToScale && !editor.overview;
  const notToScaleLabel = t('impose.preview.notToScale');

  return (
    <QOptionsDialog<SplitsFormValues, SplitsPart, SplitsView>
      open
      onOpenChange={(open) => {
        if (open || applying) return;
        onClose();
      }}
      title={t('structure.explicitTitle')}
      size={DIALOG_SIZE}
      testId="split-books-dialog"
      dirtyGuard={applying ? undefined : dirtyGuard}
      ariaBusy={applying}
      sections={sections}
      values={values}
      bounds={structure.bounds}
      onChange={onChange}
      preview={{
        ariaLabel: t('structure.splitBarAria'),
        views: [{ id: 'bar', label: t('structure.splitBarAria') }],
        low: true,
        render: ({ activePart }) => ({
          figure: (
            <>
              <VolumeBar
                draft={editor.draft}
                leaves={editor.leaves}
                leafWeights={editor.leafWeights}
                groupMap={editor.groupMap}
                volumes={editor.volumes}
                suggestion={editor.suggestion}
                keepGroups={editor.keepGroups}
                pending={editor.anyPending}
                disabled={applying}
                linkedControl={activePart}
                shownBook={editor.shownBook}
                linkedBookIdx={editor.linkedBookIdx}
                linkedLeafIdx={editor.linkedLeafIdx}
                visibleLeafRange={editor.visibleLeafRange}
                onMoveHandle={editor.moveHandle}
                onRemoveHandle={editor.removeHandle}
                onClickBook={editor.scrollToBook}
                onClickLeaf={editor.scrollToLeaf}
                onHover={editor.setLinked}
                onOverviewChange={editor.setOverview}
                onNotToScaleChange={editor.setNotToScale}
                onAnnounce={editor.setLiveAnnouncement}
                firstHandleRef={editor.firstHandleRef}
              />
              <div className="q-sr-only" aria-live="polite" role="status">
                {editor.liveAnnouncement}
              </div>
            </>
          ),
          caption: <span data-testid="splits-summary">{editor.summaryLine}</span>,
          note: statusNote,
          // The legend keeps the badge on the desktop: the shell would put it on a stage bar this
          // preview has no other use for, and the bar appearing would move the volume bar down.
          legend: (
            <span className={styles.legend}>
              <span className={styles.legendItem} aria-hidden="true">
                <span className={styles.legendDiamond} />
                {t('structure.splitSuggested')}
              </span>
              <span className={styles.legendItem} aria-hidden="true">
                <span className={styles.legendHatch} />
                {t('pane.excludedTag')}
              </span>
              {shownNotToScale && !phone && (
                <QBadge tone="neutral" testId="splits-not-to-scale">
                  {notToScaleLabel}
                </QBadge>
              )}
            </span>
          ),
          notToScale: shownNotToScale && phone,
          notToScaleLabel,
          notToScaleTestId: 'splits-not-to-scale',
          below: phone ? undefined : <SplitsList editor={editor} />,
        }),
      }}
      footer={{
        start: editor.draftCurrent && editor.impact.length > 0 ? (
          <span className={styles.statusWarn} role="status" data-testid="splits-impact">
            <TriangleAlert size={13} aria-hidden="true" />
            <span>{editor.impact.map((w) => formatStructuredWarning(w, i18n)).join(' ')}</span>
          </span>
        ) : undefined,
        end: ({ requestClose }) => (
          <>
            <QButton
              variant="secondary"
              size="sm"
              held={applying}
              dialogDismiss
              onClick={() => {
                if (!applying) requestClose();
              }}
            >
              {t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              size="sm"
              disabled={!editor.isDirty || (!editor.draftCurrent && !editor.hasDraftError) || editor.draftPending}
              busy={applying}
              reserveBusyWidth
              title={!editor.isDirty ? t('tip.nothingToSave') : undefined}
              testId="confirm-split-books"
              onClick={() => void editor.apply()}
            >
              {t(editor.hasDraftError ? 'pane.retryLoadChapters' : 'common.apply')}
            </QButton>
          </>
        ),
      }}
    />
  );
}

/** Split into Books (`DA-10`): one dialog for suggested and hand-placed splits. */
export function SplitBooksDialog() {
  const { structure, splitEditorRequest, closeSplitEditor, client, projectGen } = useStudioShallow(
    (s) => ({
      structure: s.structure,
      splitEditorRequest: activeModalOf(s, 'splitBooks'),
      closeSplitEditor: s.closeSplitEditor,
      client: s.client,
      projectGen: s.projectGen,
    }),
  );

  const openerRef = useRef<HTMLElement | null>(null);

  // The dialog places every chapter, so a truncated tree window is read in full for the dialog
  // alone: the Studio's chapter tree keeps its window, and nothing is left loaded after Cancel.
  const needsFullTree = Boolean(splitEditorRequest && structure?.tree_truncated);
  const totalNodes = structure?.total_nodes ?? 0;
  const [fullTree, setFullTree] = useState<{
    request: object;
    gen: number;
    report?: StructureReport;
    error?: unknown;
  } | null>(null);
  useEffect(() => {
    if (!needsFullTree || !client || !splitEditorRequest) return;
    let live = true;
    client.inspectStructure(0, totalNodes + 1).then(
      (report) => {
        if (live) setFullTree({ request: splitEditorRequest, gen: projectGen, report });
      },
      (error: unknown) => {
        if (live) setFullTree({ request: splitEditorRequest, gen: projectGen, error });
      },
    );
    return () => {
      live = false;
    };
  }, [needsFullTree, client, splitEditorRequest, totalNodes, projectGen]);

  useEffect(() => {
    if (splitEditorRequest) {
      const active = document.activeElement;
      openerRef.current = active instanceof HTMLElement ? active : null;
    }
  }, [splitEditorRequest]);

  const closeAndReturnFocus = () => {
    setFullTree(null);
    closeSplitEditor();
    window.requestAnimationFrame(() => {
      const target = openerRef.current;
      if (target && target.isConnected && target.getClientRects().length > 0) {
        target.focus();
      } else {
        document.querySelector<HTMLElement>('[data-testid="ribbon-split-books"]')?.focus();
      }
    });
  };

  if (!splitEditorRequest || !structure || !structure.capabilities.can_split_volumes) return null;
  const full =
    fullTree?.request === splitEditorRequest && fullTree.gen === projectGen ? fullTree : null;
  if (structure.tree_truncated && !full?.report) {
    return <SplitBooksLoading error={full?.error ?? null} onClose={closeAndReturnFocus} />;
  }

  return (
    <SplitBooksEditor
      structure={structure.tree_truncated && full?.report ? full.report : structure}
      initialTargetPages={splitEditorRequest.targetPages}
      onClose={closeAndReturnFocus}
    />
  );
}
