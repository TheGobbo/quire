import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { countReportWarnings } from '@/client/humanizeError';
import { FormatGuideButton } from '@/features/panels/FormatGuideDialog';
import { type MessageKey, useI18n } from '@/i18n';
import type { ManuscriptDownload } from '@/state/store/types';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QOptionsDialog, scrollElementIntoContainer, usePhoneLayout } from '@/ui';
import { Download } from '@/ui/icons';
import { buildExportManuscriptSections } from './exportManuscript.options';
import styles from './ExportManuscript.module.css';
import { ExportReportCard } from './ExportManuscriptControls';
import {
  buildExportPayload,
  type ExportChoice,
  type ExportManuscriptFormState,
  isChoiceAvailable,
} from './exportManuscriptModel';

const SUBMIT_KEY: Record<ExportChoice, MessageKey> = {
  quire: 'exportManuscript.submit.quire',
  reading_pdf: 'exportManuscript.submit.readingPdf',
  epub: 'exportManuscript.submit.epub',
  docx: 'exportManuscript.submit.docx',
  markdown: 'exportManuscript.submit.markdown',
  typst_bundle: 'exportManuscript.submit.typst',
};

/** What each manuscript format keeps and drops; the `.quire` file and the PDF need no note. */
const NOTE_KEY: Partial<Record<ExportChoice, MessageKey>> = {
  epub: 'exportManuscript.note.epub',
  docx: 'exportManuscript.note.docx',
  markdown: 'exportManuscript.note.markdown',
  typst_bundle: 'exportManuscript.note.typst',
};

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
    exportArchive,
    requestExportPdf,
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
    exportArchive: s.exportArchive,
    requestExportPdf: s.requestExportPdf,
    pushToast: s.pushToast,
  }));

  const volumes = useMemo(() => structure?.volumes ?? [], [structure]);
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
    includeBookLayout: false,
  }));
  const [submitting, setSubmitting] = useState(false);
  const [reportEntry, setReportEntry] = useState<{
    gen: number;
    report: ManuscriptDownload;
  } | null>(null);

  const docxNote = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!docxNote.current) return;
    scrollElementIntoContainer(docxNote.current);
    // On a short screen the focused switch and the note may not fit together.
    const focused = docxNote.current.closest('[data-q-slot="options-sheet"]')?.querySelector(':focus-visible');
    if (focused) scrollElementIntoContainer(focused);
  }, [formState.includeBookLayout]);

  if (!open || !structure) return null;

  const lastReport = reportEntry && reportEntry.gen === projectGen ? reportEntry.report : null;
  const showSystemFontsOption = runtimeMode === 'local_native';

  const effectiveVolumeId = volumes.some((v) => v.volume_id === formState.volumeId)
    ? formState.volumeId
    : initialVolumeId;
  // An imported PDF can only be kept as a `.quire` file, whatever was chosen before.
  const effectiveFormat = isChoiceAvailable(formState.format, canTypeset) ? formState.format : 'quire';
  const currentState: ExportManuscriptFormState =
    effectiveVolumeId === formState.volumeId && effectiveFormat === formState.format
      ? formState
      : { ...formState, volumeId: effectiveVolumeId, format: effectiveFormat };
  const { format } = currentState;

  const handleClose = () => {
    if (submitting) return;
    setReportEntry(null);
    setExportManuscriptOpen(false);
  };

  const handleSubmit = async () => {
    if (submitting) return;
    // The `.quire` file and the Reading PDF have no options: the dialog closes as they start, and
    // their own toasts and the print check take over, as from the ribbon before.
    if (format === 'quire') {
      setExportManuscriptOpen(false);
      void exportArchive();
      return;
    }
    if (format === 'reading_pdf') {
      setExportManuscriptOpen(false);
      void requestExportPdf('reading');
      return;
    }
    const submitGen = projectGen;
    setSubmitting(true);
    setReportEntry(null);
    try {
      const payload = buildExportPayload({ ...currentState, format }, showSystemFontsOption);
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

  const docx = format === 'docx';
  const bookLayout = docx && currentState.includeBookLayout;
  const noteKey = bookLayout ? 'exportManuscript.note.docxLayout' : NOTE_KEY[format];
  const layoutBook = bookLayout && currentState.scope === 'work' && volumes.length > 1
    ? t('pane.volBadge', { id: volumes[0].volume_id })
    : null;

  const sections = buildExportManuscriptSections({
    t,
    tp,
    formatNumber,
    volumes,
    excludedCount: structure.excluded_node_count,
    showSystemFontsOption,
    canTypeset,
    submitting,
    renderNotes: () => (
      <>
        {docx && (
          <span className="q-sr-only" role="status">
            {t(bookLayout ? 'exportManuscript.status.docxLayout' : 'exportManuscript.status.docx')}
          </span>
        )}
        {noteKey && (
          <div
            ref={docx ? docxNote : null}
            className={styles.transparencyNote}
            role={docx ? undefined : 'status'}
            data-testid="export-manuscript-note"
          >
            {layoutBook && <p>{t('exportManuscript.note.docxFirstBook', { book: layoutBook })}</p>}
            {t(noteKey).split('\n').map((paragraph) => <p key={paragraph}>{paragraph}</p>)}
          </div>
        )}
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
      title={t('file.export')}
      size={isPhone ? 'xl' : 'md'}
      testId="export-manuscript-dialog"
      workspaceTestId="export-manuscript-body"
      ariaBusy={submitting}
      dismissDisabled={submitting}
      sections={sections}
      values={currentState}
      onChange={(patch) => {
        setFormState({ ...currentState, ...patch });
        setReportEntry(null);
      }}
      footer={{
        start: <FormatGuideButton testId="export-manuscript-format-guide" disabled={submitting} />,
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
              {t(SUBMIT_KEY[format])}
            </QButton>
          </>
        ),
      }}
    />
  );
}
