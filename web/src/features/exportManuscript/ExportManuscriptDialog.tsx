import { useMemo, useState } from 'react';
import { countReportWarnings } from '@/client/humanizeError';
import type { ManuscriptExportReport, NodeSummary, VolumeEstimate } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QOptionsDialog, usePhoneLayout } from '@/ui';
import { Download } from '@/ui/icons';
import { buildExportManuscriptSections } from './exportManuscript.options';
import styles from './ExportManuscript.module.css';
import { ExportReportCard } from './ExportManuscriptControls';
import { buildExportPayload, type ExportManuscriptFormState } from './exportManuscriptModel';

function countExcludedLeaves(
  nodes: readonly NodeSummary[],
  volumes: readonly VolumeEstimate[],
): number {
  const assigned = new Set<number>();
  for (const vol of volumes) {
    for (const id of vol.node_ids ?? []) {
      assigned.add(id);
    }
  }
  if (assigned.size === 0) return 0;
  let count = 0;
  const walk = (list: readonly NodeSummary[]) => {
    for (const n of list) {
      if (n.children.length > 0) {
        walk(n.children);
      } else if (!assigned.has(n.id)) {
        count += 1;
      }
    }
  };
  walk(nodes);
  return count;
}

export function ExportManuscriptDialog() {
  const { t, tp, formatNumber } = useI18n();
  const isPhone = usePhoneLayout();
  const {
    open,
    projectGen,
    runtimeMode,
    structure,
    activeVolumeId,
    canTypeset,
    textDraftCount,
    setExportManuscriptOpen,
    exportManuscript,
    pushToast,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'exportManuscript',
    projectGen: s.projectGen,
    runtimeMode: s.runtime?.mode ?? 'browser_wasm',
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    canTypeset: s.capabilities.can_typeset,
    textDraftCount: Object.keys(s.textDrafts).length,
    setExportManuscriptOpen: s.setExportManuscriptOpen,
    exportManuscript: s.exportManuscript,
    pushToast: s.pushToast,
  }));

  const volumes = useMemo(() => structure?.volumes ?? [], [structure]);
  const excludedCount = useMemo(
    () => (structure ? countExcludedLeaves(structure.tree, structure.volumes) : 0),
    [structure],
  );
  const initialVolumeId = useMemo(
    () =>
      volumes.some((v) => v.volume_id === activeVolumeId)
        ? activeVolumeId
        : (volumes[0]?.volume_id ?? 1),
    [volumes, activeVolumeId],
  );

  const [formState, setFormState] = useState<ExportManuscriptFormState>(() => ({
    format: 'epub',
    scope: 'work',
    volumeId: initialVolumeId,
    includeExcluded: false,
    bundleImages: true,
    includeSystemFonts: true,
    includeHiddenImages: false,
  }));
  const [submitting, setSubmitting] = useState(false);
  const [reportEntry, setReportEntry] = useState<{
    gen: number;
    report: ManuscriptExportReport;
  } | null>(null);

  if (!open || !structure || !canTypeset) return null;

  const lastReport = reportEntry && reportEntry.gen === projectGen ? reportEntry.report : null;
  const showSystemFontsOption = runtimeMode === 'local_native';

  const effectiveVolumeId = volumes.some((v) => v.volume_id === formState.volumeId)
    ? formState.volumeId
    : initialVolumeId;
  const currentState: ExportManuscriptFormState =
    effectiveVolumeId === formState.volumeId
      ? formState
      : { ...formState, volumeId: effectiveVolumeId };

  const submitLabel =
    currentState.format === 'epub'
      ? t('exportManuscript.submit.epub')
      : currentState.format === 'docx'
        ? t('exportManuscript.submit.docx')
        : currentState.format === 'markdown'
          ? t('exportManuscript.submit.markdown')
          : t('exportManuscript.submit.typst');

  const handleClose = () => {
    if (submitting) return;
    setReportEntry(null);
    setExportManuscriptOpen(false);
  };

  const handleSubmit = async () => {
    if (submitting) return;
    const submitGen = projectGen;
    setSubmitting(true);
    setReportEntry(null);
    try {
      const payload = buildExportPayload(currentState, showSystemFontsOption);
      const report = await exportManuscript(payload);
      if (!report) return;
      if (countReportWarnings(report) > 0) {
        setReportEntry({ gen: submitGen, report });
      } else {
        setExportManuscriptOpen(false);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const noteKey =
    currentState.format === 'epub'
      ? 'exportManuscript.note.epub'
      : currentState.format === 'docx'
        ? 'exportManuscript.note.docx'
        : currentState.format === 'markdown'
          ? 'exportManuscript.note.markdown'
          : 'exportManuscript.note.typst';

  const sections = buildExportManuscriptSections({
    t,
    tp,
    formatNumber,
    volumes,
    excludedCount,
    showSystemFontsOption,
    submitting,
    renderNotes: () => (
      <>
        <p className={styles.transparencyNote} data-testid="export-manuscript-note">
          {t(noteKey)}
        </p>
        {textDraftCount > 0 && (
          <p className={styles.draftNotice} role="status" data-testid="export-manuscript-drafts-note">
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </p>
        )}
        {lastReport && (
          <ExportReportCard
            bookTitle={structure.title}
            report={lastReport}
            onCopyFailed={() => pushToast('warn', t('settings.clipboardUnavailable'))}
          />
        )}
      </>
    ),
  });

  // One responsive shell (DA-10): a desktop md modal, a full-screen sheet on a phone.
  return (
    <QOptionsDialog<ExportManuscriptFormState>
      open={open}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t('exportManuscript.title')}
      size={isPhone ? 'xl' : 'md'}
      testId="export-manuscript-dialog"
      workspaceTestId="export-manuscript-body"
      ariaBusy={submitting}
      sections={sections}
      values={currentState}
      onChange={(patch) => {
        setFormState({ ...currentState, ...patch });
        setReportEntry(null);
      }}
      footer={{
        end: ({ requestClose }) => (
          <>
            <QButton
              variant="secondary"
              size="sm"
              disabled={submitting}
              dialogDismiss
              testId="export-manuscript-close"
              onClick={() => {
                if (!submitting) requestClose();
              }}
            >
              {lastReport ? t('common.close') : t('common.cancel')}
            </QButton>
            <QButton
              variant="primary"
              size="sm"
              icon={<Download size={14} />}
              disabled={submitting}
              testId="export-manuscript-submit"
              onClick={() => void handleSubmit()}
            >
              {submitLabel}
            </QButton>
          </>
        ),
      }}
    />
  );
}
