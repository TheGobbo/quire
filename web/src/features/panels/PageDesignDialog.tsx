import { useEffect, useMemo, useRef, useState } from 'react';
import { canWriteHostLibrary } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudioShallow } from '@/state/studioStore';
import { QButton, QDialog, QSelect, QSeparator } from '@/ui';
import { type FramingController, PageArtworkControls } from './PageArtworkControls';
import panelStyles from './PageDesignDialog.module.css';
import {
  artworkAssignmentPatch,
  assetForTarget,
  collectContainerNodes,
  framingForTarget,
  slotKeyForTarget,
  targetForSlotKey,
  uploadedArtworkAssetId,
} from './pageDesignHelpers';
import { type PageDesignTextDrafts, PageDesignTextForm } from './PageDesignTextForm';

export function PageDesignDialog() {
  const { t } = useI18n();
  const {
    runtime,
    structure,
    volumeSettings,
    images,
    localAssets,
    pageDesignTarget,
    setPageDesignTarget,
    updateTypography,
    updateNode,
    registerCraftAsset,
    refreshAssets,
    pushToast,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    images: s.images,
    localAssets: s.localAssets,
    pageDesignTarget: s.pageDesignTarget,
    setPageDesignTarget: s.setPageDesignTarget,
    updateTypography: s.updateTypography,
    updateNode: s.updateNode,
    registerCraftAsset: s.registerCraftAsset,
    refreshAssets: s.refreshAssets,
    pushToast: s.pushToast,
  }));

  const framingControllerRef = useRef<FramingController | null>(null);
  const [thumbRev, setThumbRev] = useState(0);
  const [uploading, setUploading] = useState(false);
  const [pendingOverwrite, setPendingOverwrite] = useState<{
    assetId: string;
    file: File;
    inBook?: boolean;
  } | null>(null);
  const [textDirty, setTextDirty, isTextDirty] = useDirtyState();
  const dirtyGuard = useDirtyGuard(textDirty, undefined, isTextDirty);

  const containers = useMemo(
    () => (structure ? collectContainerNodes(structure.tree) : []),
    [structure],
  );
  const layout = volumeSettings?.layout;
  const open = pageDesignTarget !== null;

  useEffect(() => {
    if (open && !localAssets) {
      void refreshAssets();
    }
  }, [open, localAssets, refreshAssets]);

  const activeTarget: PageDesignTarget = pageDesignTarget ?? { kind: 'title_page' };

  if (!volumeSettings || !layout) return null;

  const slotKey = slotKeyForTarget(activeTarget);
  const slotOptions = [
    { value: 'title', label: t('pageDesign.slotTitle') },
    ...containers.map((c) => ({
      value: `div:${c.id}`,
      label: t('pageDesign.slotDivider', { title: c.title }),
    })),
    { value: 'end', label: t('pageDesign.slotEnd') },
  ];

  const returnToBookOptions = activeTarget.returnToBookOptions;
  const handleSlotChange = (val: string) => {
    framingControllerRef.current?.flush();
    const next = targetForSlotKey(val, containers, returnToBookOptions);
    if (next) setPageDesignTarget(next);
  };

  const currentAssetId = assetForTarget(layout, activeTarget);
  const currentFraming = framingForTarget(layout, activeTarget);
  const currentArtworkDiagnostic =
    (currentAssetId &&
      (volumeSettings.artwork_diagnostics ?? []).find(
        (d) =>
          d.asset_id === currentAssetId &&
          d.role === activeTarget.kind &&
          (activeTarget.kind !== 'divider_page' || d.node_id === activeTarget.nodeId),
      )) ||
    null;

  const assignArtwork = async (
    assetId: string | null,
    options?: { forceResetFraming?: boolean },
  ): Promise<boolean> => {
    const forceResetFraming = options?.forceResetFraming ?? false;
    if (assetId !== null && assetId === currentAssetId && !forceResetFraming) {
      return true;
    }
    framingControllerRef.current?.cancel();
    const resetFraming = assetId !== null && (forceResetFraming || assetId !== currentAssetId);
    return updateTypography(artworkAssignmentPatch(activeTarget, assetId, resetFraming));
  };

  const uploadArtwork = async (assetId: string, file: File, overwrite: boolean) => {
    setUploading(true);
    try {
      const ok = await registerCraftAsset('pages', assetId, file, overwrite, {
        onConflict: () => setPendingOverwrite({ assetId, file, inBook: true }),
      });
      if (!ok) return;
      setThumbRev((n) => n + 1);
      await assignArtwork(assetId, { forceResetFraming: true });
    } finally {
      setUploading(false);
    }
  };

  const handleUploadArtwork = async (file: File) => {
    if (!canWriteHostLibrary(runtime)) return;
    const assetId = uploadedArtworkAssetId(file.name, activeTarget);
    if (localAssets?.pages.includes(assetId)) {
      setPendingOverwrite({ assetId, file });
      return;
    }
    await uploadArtwork(assetId, file, false);
  };

  const handleSaveText = async (drafts: PageDesignTextDrafts): Promise<boolean> => {
    if (activeTarget.kind === 'title_page') {
      if (!drafts.title.trim()) {
        pushToast('warn', t('pageDesign.titleEmpty'));
        return false;
      }
      const ok = await updateTypography({
        title: drafts.title.trim(),
        subtitle: drafts.subtitle.trim() || null,
        author_line: drafts.author.trim() || null,
      });
      if (ok) pushToast('ok', t('pageDesign.titleUpdated'));
      return ok;
    }
    if (activeTarget.kind === 'divider_page') {
      const next = drafts.dividerTitle.trim();
      if (!next) {
        pushToast('warn', t('pageDesign.dividerEmpty'));
        return false;
      }
      const ok = await updateNode(activeTarget.nodeId, next);
      if (!ok) return false;
      setPageDesignTarget({
        kind: 'divider_page',
        nodeId: activeTarget.nodeId,
        title: next,
        returnToBookOptions,
      });
      return true;
    }
    const ok = await updateTypography({
      include_end_page: true,
      end_page_title: drafts.endTitle.trim() || null,
      end_page_subtitle: drafts.endSub.trim() || null,
    });
    if (ok) pushToast('ok', t('pageDesign.endUpdated'));
    return ok;
  };

  const openKey = open ? 'open' : 'closed';
  // Keyed on the page being edited only: a background change to the saved text must not remount
  // the form and drop a draft. The form follows saved text itself while it has no unsaved edits.
  const formKey = `${openKey}:${slotKey}:${volumeSettings.volume_id}`;
  const artworkKey = `${openKey}:${slotKey}:${currentAssetId ?? ''}`;

  return (
    <>
      <QDialog
        open={open}
        onOpenChange={(next) => {
          if (!next) {
            framingControllerRef.current?.flush();
            setPageDesignTarget(null);
          }
        }}
        title={t('pageDesign.dialogTitle')}
        description={t('pageDesign.dialogDescription')}
        size="md"
        testId="page-design-dialog"
        dirtyGuard={dirtyGuard}
        footer={({ requestClose }) => (
          <div className={styles.dialogFooterSpread}>
            <span className={styles.optHint}>
              {t('pageDesign.trimSize', {
                width: layout.trim_width_mm.toFixed(0),
                height: layout.trim_height_mm.toFixed(0),
              })}
            </span>
            <QButton variant="secondary" size="sm" onClick={requestClose}>
              {t('common.close')}
            </QButton>
          </div>
        )}
      >
        {({ requestGuard }) => (
          <div className={panelStyles.dialogStack}>
            <QSelect<string>
              label={t('pageDesign.slotLabel')}
              title={t('pageDesign.slotTip')}
              value={slotKey}
              testId="page-design-slot-select"
              options={slotOptions}
              onChange={(val) => {
                if (val === slotKey) return;
                requestGuard(() => handleSlotChange(val));
              }}
            />

            <QSeparator />

            <PageDesignTextForm
              key={formKey}
              activeTarget={activeTarget}
              volumeSettings={volumeSettings}
              layout={layout}
              containers={containers}
              currentAssetId={currentAssetId}
              onSaveText={handleSaveText}
              onToggleTitle={(include_title_page) =>
                requestGuard(() => void updateTypography({ include_title_page }))
              }
              onToggleEnd={(include_end_page) =>
                requestGuard(() => void updateTypography({ include_end_page }))
              }
              onDirtyChange={setTextDirty}
            />

            <QSeparator />

            <PageArtworkControls
              activeTarget={activeTarget}
              layout={layout}
              assetId={currentAssetId}
              rev={thumbRev}
              editorKey={artworkKey}
              diagnostic={currentArtworkDiagnostic}
              framing={currentFraming}
              images={images}
              savedPageAssets={localAssets?.pages ?? []}
              uploading={uploading}
              canUploadArtwork={canWriteHostLibrary(runtime)}
              updateTypography={updateTypography}
              controllerRef={framingControllerRef}
              requestGuard={requestGuard}
              onAssign={assignArtwork}
              onUpload={handleUploadArtwork}
            />
          </div>
        )}
      </QDialog>

      <QDialog
        open={pendingOverwrite !== null}
        onOpenChange={(next) => {
          if (!next) setPendingOverwrite(null);
        }}
        title={t('assets.overwriteTitle')}
        size="sm"
        testId="page-design-overwrite-confirm"
        confirm
        footer={
          pendingOverwrite && (
            <>
              <QButton variant="secondary" size="sm" onClick={() => setPendingOverwrite(null)}>
                {t('common.cancel')}
              </QButton>
              <QButton
                variant="primary"
                size="sm"
                testId="confirm-page-design-overwrite"
                onClick={() => {
                  const target = pendingOverwrite;
                  setPendingOverwrite(null);
                  void uploadArtwork(target.assetId, target.file, true);
                }}
              >
                {t('assets.replaceAll')}
              </QButton>
            </>
          )
        }
      >
        {pendingOverwrite && (
          <p className={styles.preflightLead}>
            {t(pendingOverwrite.inBook ? 'assets.overwriteInBook' : 'assets.overwriteSingle', {
              id: pendingOverwrite.assetId,
              file: pendingOverwrite.file.name,
            })}
          </p>
        )}
      </QDialog>
    </>
  );
}
