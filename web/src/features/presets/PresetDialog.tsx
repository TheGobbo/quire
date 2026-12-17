import { useMemo, useRef, useState } from 'react';
import { humanizeError } from '@/client/humanizeError';
import { QuireError, type PresetApplied } from '@/client/types';
import { useI18n } from '@/i18n';
import { useDirtyForm, useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { DEFAULT_IMPORT_BOUNDS } from '@/state/store/helpers';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QButton, QDialog, usePhoneLayout } from '@/ui';
import { Check, Download } from '@/ui/icons';
import styles from './Preset.module.css';
import {
  buildApplyPresetOptions,
  buildExportPresetArgs,
  PresetBody,
  type PresetApplyFormState,
  type PresetDialogMode,
  type PresetExportFormState,
  type PresetParseResult,
} from './PresetBody';

/** Export form fields whose changes should arm the dirty guard before dismissing the dialog. */
export function exportTextDiffers(values: PresetExportFormState, initial: PresetExportFormState) {
  return (
    values.name !== initial.name ||
    values.description !== initial.description ||
    values.volumeId !== initial.volumeId ||
    values.includeDirection !== initial.includeDirection
  );
}

export function PresetDialog() {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const isPhone = usePhoneLayout();
  const {
    open,
    projectGen,
    structure,
    activeVolumeId,
    canTypeset,
    setPresetDialogOpen,
    exportPreset,
    applyPreset,
    pushToast,
  } = useStudioShallow((s) => ({
    open: s.activeModal?.kind === 'preset',
    projectGen: s.projectGen,
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    canTypeset: s.capabilities.can_typeset,
    setPresetDialogOpen: s.setPresetDialogOpen,
    exportPreset: s.exportPreset,
    applyPreset: s.applyPreset,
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

  const [mode, setMode] = useState<PresetDialogMode>('export');
  const exportForm = useDirtyForm<PresetExportFormState>(
    {
      name: structure?.title ?? '',
      description: '',
      volumeId: initialVolumeId,
      includeDirection: false,
    },
    exportTextDiffers,
  );
  const exportState = exportForm.values;
  // A loaded preset not yet applied is the apply form's draft.
  const [applyDirty, setApplyDirty, isApplyDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(
    exportForm.dirty || applyDirty,
    () => setApplyDirty(false),
    () => exportForm.isDirty() || isApplyDirty(),
  );
  const [applyState, setApplyState] = useState<PresetApplyFormState>(() => ({
    filename: '',
    scope: 'all',
    volumeId: initialVolumeId,
    applyDirection: false,
  }));
  const [parsedPreset, setParsedPreset] = useState<PresetParseResult | null>(null);
  const [submitting, setSubmitting] = useState(false);
  const [appliedEntry, setAppliedEntry] = useState<{
    gen: number;
    report: PresetApplied;
  } | null>(null);
  const fileReadSeqRef = useRef(0);

  if (!open || !structure) return null;

  const multiVolume = volumes.length > 1;
  const maxPresetJsonBytes =
    structure.bounds.import.max_preset_json_bytes ?? DEFAULT_IMPORT_BOUNDS.max_preset_json_bytes;
  const lastApplied = appliedEntry && appliedEntry.gen === projectGen ? appliedEntry.report : null;

  const effectiveExportVolId = volumes.some((v) => v.volume_id === exportState.volumeId)
    ? exportState.volumeId
    : initialVolumeId;
  const currentExportState: PresetExportFormState =
    effectiveExportVolId === exportState.volumeId
      ? exportState
      : { ...exportState, volumeId: effectiveExportVolId };

  const effectiveApplyVolId = volumes.some((v) => v.volume_id === applyState.volumeId)
    ? applyState.volumeId
    : initialVolumeId;
  const currentApplyState: PresetApplyFormState =
    effectiveApplyVolId === applyState.volumeId
      ? applyState
      : { ...applyState, volumeId: effectiveApplyVolId };

  const handleClose = () => {
    if (submitting) return;
    fileReadSeqRef.current += 1;
    setPresetDialogOpen(false);
  };

  const handleLoadFile = async (file: File) => {
    if (submitting) return;
    const seq = ++fileReadSeqRef.current;
    const current = () => {
      const state = store.getState();
      return seq === fileReadSeqRef.current && state.projectGen === projectGen && state.activeModal?.kind === 'preset';
    };
    // Revoke the previous recipe as soon as the user selects its replacement.
    setAppliedEntry(null);
    setParsedPreset(null);
    setApplyDirty(false);
    setApplyState((prev) => ({ ...prev, filename: file.name, applyDirection: false }));
    if (file.size > maxPresetJsonBytes) {
      setParsedPreset({ ok: false, message: t('preset.errorTooLarge') });
      return;
    }
    try {
      const rawJson = new TextDecoder('utf-8', { fatal: true }).decode(await file.arrayBuffer());
      if (!current()) return;
      const client = store.getState().client;
      if (!client) {
        setParsedPreset({ ok: false, message: t('preset.errorRead') });
        return;
      }
      const inspection = await client.inspectPreset(rawJson);
      if (!current()) return;
      setParsedPreset({ ok: true, rawJson, inspection });
      setApplyDirty(true);
    } catch (err) {
      if (!current()) return;
      const error = humanizeError(err, t);
      const message = err instanceof QuireError && err.code === 'invalid_input'
        ? t('preset.errorInvalidPreset')
        : error.localized ? error.message : t('preset.errorRead');
      setParsedPreset({ ok: false, message });
    }
  };

  const handleExport = async () => {
    if (submitting) return;
    setSubmitting(true);
    try {
      const exported = await exportPreset(buildExportPresetArgs(currentExportState));
      if (!exported) return;
      setPresetDialogOpen(false);
    } finally {
      setSubmitting(false);
    }
  };

  const handleApply = async () => {
    if (submitting || !parsedPreset || !parsedPreset.ok) return;
    const submitGen = projectGen;
    setSubmitting(true);
    setAppliedEntry(null);
    try {
      const opts = buildApplyPresetOptions(
        currentApplyState,
        multiVolume,
        Boolean(parsedPreset.inspection.preset.direction),
      );
      const res = await applyPreset(parsedPreset.rawJson, opts);
      if (!res) return;
      setApplyDirty(false);
      const hasNotes =
        res.structured_warnings.length > 0 || res.warnings.length > 0 || res.kept.length > 0;
      if (hasNotes) {
        setAppliedEntry({ gen: submitGen, report: res });
      } else {
        setPresetDialogOpen(false);
      }
    } finally {
      setSubmitting(false);
    }
  };

  const canSubmitApply = Boolean(parsedPreset && parsedPreset.ok && !submitting);

  // Single responsive QDialog shell (DA-10): desktop md modal, phone xl full-screen sheet.
  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) handleClose();
      }}
      title={t('preset.title')}
      size={isPhone ? 'xl' : 'md'}
      testId="preset-dialog"
      dismissDisabled={submitting}
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.footerActions}>
          <QButton
            variant="secondary"
            size="sm"
            disabled={submitting}
            dialogDismiss
            testId="preset-dialog-close"
            onClick={() => {
              if (!submitting) requestClose();
            }}
          >
            {lastApplied ? t('common.close') : t('common.cancel')}
          </QButton>
          {mode === 'export' ? (
            <QButton
              variant="primary"
              size="sm"
              icon={<Download size={14} />}
              busy={submitting}
              disabled={submitting}
              testId="preset-export-submit"
              onClick={() => void handleExport()}
            >
              {t('common.download')}
            </QButton>
          ) : (
            <QButton
              variant="primary"
              size="sm"
              icon={<Check size={14} />}
              busy={submitting}
              disabled={!canSubmitApply}
              testId="preset-apply-submit"
              onClick={() => void handleApply()}
            >
              {t('common.apply')}
            </QButton>
          )}
        </div>
      )}
    >
      <PresetBody
        mode={mode}
        onModeChange={(nextMode) => {
          setMode(nextMode);
          setAppliedEntry(null);
        }}
        canTypeset={canTypeset}
        volumes={volumes}
        exportState={currentExportState}
        onExportChange={(next) => exportForm.update(() => next)}
        applyState={currentApplyState}
        onApplyChange={(next) => {
          setApplyState(next);
          setAppliedEntry(null);
        }}
        parsedPreset={parsedPreset}
        onLoadFile={(file) => void handleLoadFile(file)}
        lastApplied={lastApplied}
        onCopyFailed={() => pushToast('warn', t('settings.clipboardUnavailable'))}
        disabled={submitting}
      />
    </QDialog>
  );
}
