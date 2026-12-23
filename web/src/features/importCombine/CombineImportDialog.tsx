import { useMemo, useRef, useState } from 'react';
import type { CombineInput, CombineMode, ImportBounds, StructurePolicy } from '@/client/types';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { DEFAULT_IMPORT_BOUNDS } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import styles from './CombineImport.module.css';
import {
  type CombineChoices,
  CombineImportBody,
  combineChoicesChanged,
  combineInputFor,
  initialCombineChoices,
  validateCombineSelection,
} from './CombineImportBody';

interface CombineImportModalProps {
  initialFiles: readonly File[];
  importBounds: Pick<ImportBounds, 'max_combine_files' | 'max_combine_input_bytes' | 'max_preset_json_bytes'>;
  hiddenByConfirm: boolean;
  closeCombineImport: () => void;
  importManuscripts: (files: File[], options?: CombineInput) => Promise<boolean>;
}

function CombineImportModal({
  initialFiles,
  importBounds,
  hiddenByConfirm,
  closeCombineImport,
  importManuscripts,
}: CombineImportModalProps) {
  const { t, tp, formatNumber } = useI18n();
  const isPhone = usePhoneLayout();

  const initial = useMemo(() => initialCombineChoices(initialFiles), [initialFiles]);
  const [files, setFilesState] = useState<File[]>(() => initial.files);
  const [title, setTitleState] = useState<string>(() => initial.title);
  const [mode, setModeState] = useState<CombineMode>(initial.mode);
  const [structurePolicy, setStructurePolicyState] = useState<StructurePolicy>(
    initial.structurePolicy,
  );
  const [submitting, setSubmitting] = useState(false);
  const [dirty, setDirty, isDirty] = useDirtyState();

  const liveRef = useRef<CombineChoices>(initial);

  const syncDirty = (next: CombineChoices) => {
    liveRef.current = next;
    setDirty(combineChoicesChanged(next, initial));
  };

  const setFiles = (next: File[]) => {
    setFilesState(next);
    syncDirty({ ...liveRef.current, files: next });
  };

  const setTitle = (next: string) => {
    setTitleState(next);
    syncDirty({ ...liveRef.current, title: next });
  };

  const setMode = (next: CombineMode) => {
    setModeState(next);
    syncDirty({ ...liveRef.current, mode: next });
  };

  const setStructurePolicy = (next: StructurePolicy) => {
    setStructurePolicyState(next);
    syncDirty({ ...liveRef.current, structurePolicy: next });
  };

  const dirtyGuard = useDirtyGuard(dirty, () => setDirty(false), isDirty);

  const validation = useMemo(
    () => validateCombineSelection(files, importBounds),
    [files, importBounds],
  );

  const handleClose = () => {
    if (submitting) return;
    setDirty(false);
    closeCombineImport();
  };

  const handleSubmit = async () => {
    if (!validation.canSubmit || submitting) return;
    setSubmitting(true);
    try {
      const ok = await importManuscripts(
        files,
        combineInputFor({ files, title, mode, structurePolicy }),
      );
      if (ok) setDirty(false);
    } finally {
      setSubmitting(false);
    }
  };

  // Single responsive `QDialog` shell (`size="md"` desktop, `size="xl"` full-screen phone sheet)
  // so Cancel, X, Escape, and phone Back all route through `QDialog`'s built-in `dirtyGuard`
  // (`DA-10`). When the replace-project confirmation dialog opens, `open` temporarily
  // yields to it without unmounting so cancelling Replace restores the user's edited list/title.
  return (
    <QDialog
      open={!hiddenByConfirm}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t('combine.title')}
      size={isPhone ? 'xl' : 'md'}
      dismissDisabled={submitting}
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.footerActions}>
          <QButton
            variant="secondary"
            size="sm"
            disabled={submitting}
            dialogDismiss
            testId="combine-cancel"
            onClick={() => {
              if (!submitting) requestClose();
            }}
          >
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            size="sm"
            disabled={!validation.canSubmit || submitting}
            testId="combine-submit"
            onClick={() => void handleSubmit()}
          >
            {tp('combine.submit', files.length, { count: formatNumber(files.length, 0) })}
          </QButton>
        </div>
      )}
      testId="combine-import-dialog"
    >
      <CombineImportBody
        files={files}
        onFilesChange={setFiles}
        title={title}
        onTitleChange={setTitle}
        mode={mode}
        onModeChange={setMode}
        structurePolicy={structurePolicy}
        onStructurePolicyChange={setStructurePolicy}
        importBounds={importBounds}
        disabled={submitting}
      />
    </QDialog>
  );
}

export function CombineImportDialog() {
  const {
    pendingCombineFiles,
    pendingReplaceOpen,
    importBounds,
    closeCombineImport,
    importManuscripts,
  } = useStudioShallow((s) => ({
    pendingCombineFiles: s.pendingCombineFiles,
    pendingReplaceOpen: s.pendingReplace !== null,
    importBounds: s.structure?.bounds.import ?? s.client?.info.importBounds ?? DEFAULT_IMPORT_BOUNDS,
    closeCombineImport: s.closeCombineImport,
    importManuscripts: s.importManuscripts,
  }));

  if (!pendingCombineFiles) return null;

  const batchKey = pendingCombineFiles.map((f) => `${f.name}:${f.size}:${f.lastModified}`).join('|');

  return (
    <CombineImportModal
      key={batchKey}
      initialFiles={pendingCombineFiles}
      importBounds={importBounds}
      hiddenByConfirm={pendingReplaceOpen}
      closeCombineImport={closeCombineImport}
      importManuscripts={importManuscripts}
    />
  );
}
