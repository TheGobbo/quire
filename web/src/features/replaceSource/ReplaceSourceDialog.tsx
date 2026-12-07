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
  const stageRequestedRef = useRef(false);
  const appliedRef = useRef(false);

  useEffect(() => {
    projectGenRef.current = projectGen;
  }, [projectGen]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      if (stageRequestedRef.current && !appliedRef.current) {
        stageRequestedRef.current = false;
        void discardReplaceManuscript();
      }
    };
  }, [discardReplaceManuscript]);

  useEffect(() => {
    openRef.current = open;
    if (!open) {
      stageSeqRef.current += 1;
      if (stageRequestedRef.current && !appliedRef.current) {
        stageRequestedRef.current = false;
        void discardReplaceManuscript();
      }
    }
  }, [open, discardReplaceManuscript]);

  const runStage = useCallback(
    async (file: HeldManuscript, nextOptions: ReplaceManuscriptStageOptions) => {
      const seq = ++stageSeqRef.current;
      const genAtStart = projectGenRef.current;
      stageRequestedRef.current = true;
      appliedRef.current = false;
      setStaging(true);
      try {
        const res = await stageReplaceManuscript(file.filename, file.bytes, nextOptions);
        const closedOrStaleGen =
          !mountedRef.current || !openRef.current || projectGenRef.current !== genAtStart;
        if (closedOrStaleGen) {
          if (res) {
            stageRequestedRef.current = false;
            void discardReplaceManuscript();
          }
          return;
        }
        if (seq !== stageSeqRef.current) return;
        if (res) {
          setReportEntry({ gen: genAtStart, report: res });
        } else {
          stageRequestedRef.current = false;
          setReportEntry(null);
        }
      } finally {
        if (mountedRef.current && seq === stageSeqRef.current) {
          setStaging(false);
        }
      }
    },
    [discardReplaceManuscript, stageReplaceManuscript],
  );

  if (!open || !structure || !canTypeset) return null;

  const activeReport =
    reportEntry && reportEntry.gen === projectGen ? reportEntry.report : null;

  const handleClose = () => {
    if (applying) return;
    openRef.current = false;
    stageSeqRef.current += 1;
    if (stageRequestedRef.current && !appliedRef.current) {
      stageRequestedRef.current = false;
      void discardReplaceManuscript();
    }
    setHeldFile(null);
    setReportEntry(null);
    setStaleNotice(false);
    setReplaceSourceOpen(false);
  };

  const handleSelectFile = (file: File) => {
    if (applying) return;
    const seq = ++stageSeqRef.current;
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
        } else if (mountedRef.current) {
          // Core consumes the staged plan on apply; disarm the stale Apply button (`L1`).
          stageRequestedRef.current = false;
          setReportEntry(null);
        }
        return;
      }
      appliedRef.current = true;
      stageRequestedRef.current = false;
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
