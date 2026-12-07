import { useMemo, useRef, useState } from 'react';
import type { CombineMode, CombineOptions, ImportBounds } from '@/client/types';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { DEFAULT_IMPORT_BOUNDS } from '@/state/store/helpers';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import styles from './CombineImport.module.css';
import {
  CombineImportBody,
  deriveCombineTitle,
  validateCombineSelection,
} from './CombineImportBody';

function sameFileOrder(a: readonly File[], b: readonly File[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

interface CombineImportModalProps {
  initialFiles: readonly File[];
  importBounds: ImportBounds;
  hiddenByConfirm: boolean;
  closeCombineImport: () => void;
  importManuscripts: (files: File[], options?: CombineOptions) => Promise<boolean>;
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

  const initialTitle = useMemo(() => deriveCombineTitle(initialFiles[0]?.name), [initialFiles]);
  const [files, setFilesState] = useState<File[]>(() => [...initialFiles]);
  const [title, setTitleState] = useState<string>(() => initialTitle);
  const [mode, setModeState] = useState<CombineMode>('auto');
  const [submitting, setSubmitting] = useState(false);
  const [dirty, setDirty, isDirty] = useDirtyState();

  const liveRef = useRef<{ files: File[]; title: string; mode: CombineMode }>({
    files: [...initialFiles],
    title: initialTitle,
    mode: 'auto',
  });

  const syncDirty = (next: { files: File[]; title: string; mode: CombineMode }) => {
    liveRef.current = next;
    setDirty(
      next.title !== initialTitle ||
        next.mode !== 'auto' ||
        !sameFileOrder(next.files, initialFiles),
    );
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
      const trimmedTitle = title.trim();
      const ok = await importManuscripts(files, {
        mode,
        title: trimmedTitle.length > 0 ? trimmedTitle : undefined,
      });
      if (ok) {
        setDirty(false);
        closeCombineImport();
      }
    } finally {
      setSubmitting(false);
    }
  };

  // Single responsive `QDialog` shell (`size="md"` desktop, `size="xl"` full-screen phone sheet)
  // so Cancel, X, Escape, and phone Back all route through `QDialog`'s built-in `dirtyGuard`
  // (`W4D-08`, `DA-10`). When the replace-project confirmation dialog opens, `open` temporarily
  // yields to it without unmounting so cancelling Replace restores the user's edited list/title.
  return (
    <QDialog
      open={!hiddenByConfirm}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t('combine.title')}
      size={isPhone ? 'xl' : 'md'}
      dirtyGuard={submitting ? undefined : dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.footerActions}>
          <QButton
            variant="secondary"
            size="sm"
            disabled={submitting}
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
    importBounds: s.structure?.bounds.import ?? DEFAULT_IMPORT_BOUNDS,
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
