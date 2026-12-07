import { useCallback, useEffect, useRef, useState } from 'react';
import type {
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import { Check } from '@/ui/icons';
import styles from './ReplaceSource.module.css';
import {
  buildApplyReplaceArgs,
  DEFAULT_REPLACE_STAGE_OPTIONS,
  ReplaceSourceBody,
} from './ReplaceSourceBody';

interface HeldManuscript {
  filename: string;
  bytes: Uint8Array;
}

export function ReplaceSourceDialog() {
  const { t } = useI18n();
  const isPhone = usePhoneLayout();
  const {
    open,
    projectGen,
    structure,
    canTypeset,
    textDraftCount,
    setReplaceSourceOpen,
    stageReplaceManuscript,
    applyReplaceManuscript,
    discardReplaceManuscript,
  } = useStudioShallow((s) => ({
    open: s.replaceSourceOpen,
    projectGen: s.projectGen,
    structure: s.structure,
    canTypeset: s.capabilities.can_typeset,
    textDraftCount: Object.keys(s.textDrafts).length,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    stageReplaceManuscript: s.stageReplaceManuscript,
    applyReplaceManuscript: s.applyReplaceManuscript,
    discardReplaceManuscript: s.discardReplaceManuscript,
  }));

  const [options, setOptions] = useState<ReplaceManuscriptStageOptions>(
    () => ({ ...DEFAULT_REPLACE_STAGE_OPTIONS }),
  );
  const [heldFile, setHeldFile] = useState<HeldManuscript | null>(null);
  const [reportEntry, setReportEntry] = useState<{
    gen: number;
    report: ReplaceManuscriptStageReport;
  } | null>(null);
  const [staging, setStaging] = useState(false);
  const [applying, setApplying] = useState(false);
  const [staleNotice, setStaleNotice] = useState(false);

  const stageSeqRef = useRef(0);
  const mountedRef = useRef(true);
  const openRef = useRef(open);
  const projectGenRef = useRef(projectGen);
  const activeStageIdRef = useRef<string | null>(null);

  const discardActiveStage = useCallback(() => {
    const stageId = activeStageIdRef.current;
    if (!stageId) return;
    activeStageIdRef.current = null;
    void discardReplaceManuscript(stageId);
  }, [discardReplaceManuscript]);

  useEffect(() => {
    projectGenRef.current = projectGen;
  }, [projectGen]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      discardActiveStage();
    };
  }, [discardActiveStage]);

  useEffect(() => {
    openRef.current = open;
    if (!open) {
      stageSeqRef.current += 1;
      discardActiveStage();
    }
  }, [open, discardActiveStage]);

  const runStage = useCallback(
    async (file: HeldManuscript, nextOptions: ReplaceManuscriptStageOptions) => {
      const seq = ++stageSeqRef.current;
      const genAtStart = projectGenRef.current;
      // Discard any previously accepted stage strictly by its stage_id (never unscoped).
      discardActiveStage();
      setStaging(true);
      try {
        const res = await stageReplaceManuscript(file.filename, file.bytes, nextOptions);
        const stale =
          !mountedRef.current ||
          !openRef.current ||
          stageSeqRef.current !== seq ||
          projectGenRef.current !== genAtStart;
        if (stale) {
          if (res) {
            void discardReplaceManuscript(res.stage_id);
          }
          return;
        }
        if (res) {
          activeStageIdRef.current = res.stage_id;
          setReportEntry({ gen: genAtStart, report: res });
        } else {
          setReportEntry(null);
        }
      } finally {
        if (mountedRef.current && seq === stageSeqRef.current) {
          setStaging(false);
        }
      }
    },
    [discardActiveStage, discardReplaceManuscript, stageReplaceManuscript],
  );

  if (!open || !structure || !canTypeset) return null;

  const activeReport =
    reportEntry && reportEntry.gen === projectGen ? reportEntry.report : null;

  const handleClose = () => {
    if (applying) return;
    openRef.current = false;
    stageSeqRef.current += 1;
    discardActiveStage();
    setHeldFile(null);
    setReportEntry(null);
    setStaleNotice(false);
    setReplaceSourceOpen(false);
  };

  const handleSelectFile = (file: File) => {
    if (applying) return;
    const seq = ++stageSeqRef.current;
    discardActiveStage();
    setStaleNotice(false);
    setStaging(true);
    void file
      .arrayBuffer()
      .then((buf) => {
        if (!mountedRef.current || !openRef.current || seq !== stageSeqRef.current) return;
        const held: HeldManuscript = {
          filename: file.name,
          bytes: new Uint8Array(buf),
        };
        setHeldFile(held);
        void runStage(held, options);
      })
      .catch(() => {
        if (mountedRef.current && seq === stageSeqRef.current) {
          setStaging(false);
        }
      });
  };

  const handleOptionsChange = (next: ReplaceManuscriptStageOptions) => {
    setOptions(next);
    setStaleNotice(false);
    if (heldFile) {
      void runStage(heldFile, next);
    }
  };

  const handleApply = async () => {
    if (applying || staging || !activeReport) return;
    const fileSnapshot = heldFile;
    const optionsSnapshot = options;
    setApplying(true);
    setStaleNotice(false);
    // Core consumes the staged plan on apply; clear ref before awaiting so unmount on close
    // never sends a redundant post-apply discard.
    activeStageIdRef.current = null;
    try {
      const res = await applyReplaceManuscript(buildApplyReplaceArgs(activeReport));
      if (!res.ok) {
        if (
          res.code === 'stale_preview' &&
          fileSnapshot &&
          mountedRef.current &&
          openRef.current
        ) {
          setStaleNotice(true);
          void runStage(fileSnapshot, optionsSnapshot);
        } else {
          // If apply rejected before consuming (e.g. validation/stale when closed), discard
          // this stage_id explicitly so parsed manuscript bytes are not orphaned (`W5-10`).
          void discardReplaceManuscript(activeReport.stage_id);
          if (mountedRef.current) {
            setReportEntry(null);
          }
        }
        return;
      }
      setHeldFile(null);
      setReportEntry(null);
      setStaleNotice(false);
    } finally {
      if (mountedRef.current) {
        setApplying(false);
      }
    }
  };

  const busy = staging || applying;

  // Single responsive QDialog shell (DA-10): desktop md modal, phone xl full-screen sheet.
  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t('replaceSource.title')}
      size={isPhone ? 'xl' : 'md'}
      testId="replace-source-dialog"
      footer={({ requestClose }) => (
        <div className={styles.footerActions}>
          <QButton
            variant="secondary"
            size="sm"
            disabled={applying}
            testId="replace-source-cancel"
            onClick={() => {
              if (!applying) requestClose();
            }}
          >
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            size="sm"
            icon={<Check size={14} />}
            busy={applying}
            disabled={!activeReport || busy}
            testId="replace-source-apply"
            onClick={() => void handleApply()}
          >
            {t('replaceSource.applySubmit')}
          </QButton>
        </div>
      )}
    >
      <ReplaceSourceBody
        selectedFileName={heldFile?.filename ?? null}
        selectedFileBytes={heldFile ? heldFile.bytes.byteLength : null}
        textDraftCount={textDraftCount}
        options={options}
        onOptionsChange={handleOptionsChange}
        onSelectFile={handleSelectFile}
        report={activeReport}
        staging={staging}
        staleRefreshedNotice={staleNotice}
        disabled={applying}
      />
    </QDialog>
  );
}
