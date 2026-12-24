import { useCallback, useEffect, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type {
  ReplaceManuscriptStageOptions,
  ReplaceManuscriptStageReport,
  ReplaceMatchDecision,
} from '@/client/types';
import { FormatGuideButton } from '@/features/panels/FormatGuideDialog';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { checkBrowserImportFileSize } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout, useSingleFlightDryRun } from '@/ui';
import { Check } from '@/ui/icons';
import styles from './ReplaceSource.module.css';
import {
  buildApplyReplaceArgs,
  DEFAULT_REPLACE_STAGE_OPTIONS,
  ReplaceSourceBody,
} from './ReplaceSourceBody';

function withoutMatchOverrides(
  options: ReplaceManuscriptStageOptions,
): ReplaceManuscriptStageOptions {
  return { ...options, match_overrides: undefined };
}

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
    clientMode,
    startupImportBounds,
    structure,
    canTypeset,
    textDraftCount,
    setReplaceSourceOpen,
    stageReplaceManuscript,
    applyReplaceManuscript,
    discardReplaceManuscript,
    pushToast,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'replaceSource',
    projectGen: s.projectGen,
    clientMode: s.client?.info.mode,
    startupImportBounds: s.client?.info.importBounds,
    structure: s.structure,
    canTypeset: s.capabilities.can_typeset,
    textDraftCount: Object.keys(s.textDrafts).length,
    setReplaceSourceOpen: s.setReplaceSourceOpen,
    stageReplaceManuscript: s.stageReplaceManuscript,
    applyReplaceManuscript: s.applyReplaceManuscript,
    discardReplaceManuscript: s.discardReplaceManuscript,
    pushToast: s.pushToast,
  }));

  const bookStructurePolicy = structure?.structure_decision?.policy ?? 'auto';
  const [options, setOptions] = useState<ReplaceManuscriptStageOptions>(() => ({
    ...DEFAULT_REPLACE_STAGE_OPTIONS,
    structure_policy: bookStructurePolicy,
  }));
  const [heldFile, setHeldFile] = useState<HeldManuscript | null>(null);
  const [syncedPolicyKey, setSyncedPolicyKey] = useState(
    () => `${projectGen}:${bookStructurePolicy}`,
  );
  const currentPolicyKey = `${projectGen}:${bookStructurePolicy}`;
  if (!heldFile && currentPolicyKey !== syncedPolicyKey) {
    setSyncedPolicyKey(currentPolicyKey);
    setOptions((prev) => ({ ...prev, structure_policy: bookStructurePolicy }));
  }
  const [readingFile, setReadingFile] = useState(false);
  const [failedFileName, setFailedFileName] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [staleNotice, setStaleNotice] = useState(false);
  // A picked manuscript not yet applied, with its review decisions, is the dialog's draft.
  const [dirty, setDirty, isDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(dirty, () => setDirty(false), isDirty);

  const fileSeqRef = useRef(0);
  const stageSeqRef = useRef(0);
  const mountedRef = useRef(true);
  const openRef = useRef(open);
  const projectGenRef = useRef(projectGen);
  const optionsRef = useRef(options);
  const activeStageIdRef = useRef<string | null>(null);

  const discardActiveStage = useCallback(() => {
    const stageId = activeStageIdRef.current;
    if (!stageId) return;
    activeStageIdRef.current = null;
    void discardReplaceManuscript(stageId);
  }, [discardReplaceManuscript]);

  // Single-flight coalescing (DA-10): rapid review toggles keep at most one stage in flight
  // and one trailing stage with the latest options instead of re-importing on every click.
  const stageDryRun = useSingleFlightDryRun<
    { file: HeldManuscript; options: ReplaceManuscriptStageOptions; seq: number },
    ReplaceManuscriptStageReport | null
  >({
    generation: projectGen,
    execute: async ({ file, options: nextOptions, seq }) => {
      const genAtStart = projectGenRef.current;
      // Discard any previously accepted stage strictly by its stage_id (never unscoped).
      discardActiveStage();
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
        return null;
      }
      if (res) {
        activeStageIdRef.current = res.stage_id;
      }
      return res;
    },
  });
  const { run: runDryRun, reset: resetDryRun } = stageDryRun;

  useEffect(() => {
    projectGenRef.current = projectGen;
  }, [projectGen]);

  useEffect(() => {
    optionsRef.current = options;
  }, [options]);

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
      fileSeqRef.current += 1;
      stageSeqRef.current += 1;
      resetDryRun();
      discardActiveStage();
    }
  }, [open, resetDryRun, discardActiveStage]);

  const queueStage = useCallback(
    (file: HeldManuscript, nextOptions: ReplaceManuscriptStageOptions) => {
      const seq = ++stageSeqRef.current;
      runDryRun({ file, options: nextOptions, seq });
    },
    [runDryRun],
  );

  if (!open || !structure || !canTypeset) return null;

  const activeReport = stageDryRun.data;
  const staging = readingFile || stageDryRun.pending;

  const handleClose = () => {
    if (applying) return;
    openRef.current = false;
    fileSeqRef.current += 1;
    stageSeqRef.current += 1;
    resetDryRun();
    discardActiveStage();
    setReadingFile(false);
    setHeldFile(null);
    setDirty(false);
    setStaleNotice(false);
    const cleared: ReplaceManuscriptStageOptions = {
      ...withoutMatchOverrides(optionsRef.current),
      structure_policy: bookStructurePolicy,
    };
    optionsRef.current = cleared;
    setOptions(cleared);
    setReplaceSourceOpen(false);
  };

  const handleSelectFile = async (file: File) => {
    if (applying) return;
    // Preflight Browser WASM file size BEFORE reading hundreds of MiB into RAM.
    try {
      const bounds = structure?.bounds.import ?? startupImportBounds;
      checkBrowserImportFileSize(clientMode, bounds, file, 'manuscript');
    } catch (err) {
      pushToast('danger', humanizeError(err, t).message);
      return;
    }
    const seq = ++fileSeqRef.current;
    const current = () =>
      mountedRef.current && openRef.current && seq === fileSeqRef.current &&
      projectGen === projectGenRef.current;
    setStaleNotice(false);
    setFailedFileName(null);
    setReadingFile(true);
    let bytes: Uint8Array;
    try {
      bytes = new Uint8Array(await file.arrayBuffer());
    } catch {
      if (!current()) return;
      setReadingFile(false);
      setFailedFileName(file.name);
      return;
    }
    if (!current()) return;
    // Until the new bytes are readable, the previous stage and its review decisions still belong
    // to the displayed file. Once it changes, even a pending preview must use the new file.
    resetDryRun();
    const held = { filename: file.name, bytes };
    const nextOptions = withoutMatchOverrides(optionsRef.current);
    optionsRef.current = nextOptions;
    setReadingFile(false);
    setOptions(nextOptions);
    setHeldFile(held);
    setDirty(true);
    queueStage(held, nextOptions);
  };

  const handleOptionsChange = (next: ReplaceManuscriptStageOptions) => {
    optionsRef.current = next;
    setOptions(next);
    setStaleNotice(false);
    if (heldFile) {
      queueStage(heldFile, next);
    }
  };

  const handleReviewDecision = (rowId: string, decision: ReplaceMatchDecision) => {
    const cur = optionsRef.current;
    const overrides = { ...cur.match_overrides };
    if (decision === 'keep') {
      overrides[rowId] = 'keep';
    } else {
      delete overrides[rowId];
    }
    handleOptionsChange({
      ...cur,
      match_overrides: Object.keys(overrides).length > 0 ? overrides : undefined,
    });
  };

  const handleApply = async () => {
    if (applying || staging || !activeReport) return;
    const fileSnapshot = heldFile;
    const optionsSnapshot = optionsRef.current;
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
          queueStage(fileSnapshot, optionsSnapshot);
        } else {
          // If apply rejected before consuming (e.g. validation/stale when closed), discard
          // this stage_id explicitly so parsed manuscript bytes are not orphaned.
          void discardReplaceManuscript(activeReport.stage_id);
          if (mountedRef.current) {
            resetDryRun();
          }
        }
        return;
      }
      resetDryRun();
      setHeldFile(null);
      setDirty(false);
      setStaleNotice(false);
      const cleared = withoutMatchOverrides(optionsRef.current);
      optionsRef.current = cleared;
      setOptions(cleared);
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
      dismissDisabled={applying}
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.footerActions}>
          <FormatGuideButton testId="replace-source-format-guide" disabled={applying} />
          <QButton
            variant="secondary"
            size="sm"
            disabled={applying}
            dialogDismiss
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
        failedFileName={failedFileName}
        selectedFileBytes={heldFile ? heldFile.bytes.byteLength : null}
        textDraftCount={textDraftCount}
        options={options}
        onOptionsChange={handleOptionsChange}
        onSelectFile={handleSelectFile}
        report={activeReport}
        staging={staging}
        staleRefreshedNotice={staleNotice}
        disabled={applying}
        onReviewDecision={handleReviewDecision}
      />
    </QDialog>
  );
}
