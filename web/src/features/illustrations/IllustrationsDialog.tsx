import { useCallback, useMemo, useRef, useState } from 'react';
import { filterImagesForVolume } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QDialog } from '@/ui';
import {
  IllustrationsBody,
  type IllustrationsBodyHandle,
  type IllustrationsFooterState,
} from './IllustrationsBody';
import {
  IllustrationsFooter,
  INITIAL_ILLUSTRATIONS_FOOTER_STATE,
  useIllustrationsCloseGuard,
} from './IllustrationsFooter';

/**
 * Desktop Illustrations dialog (`illustrations/spec-r2.md`, Decision 5):
 * Thin `QDialog size="xl"` chrome over the shell-agnostic `IllustrationsBody` and `IllustrationsFooter`.
 * Every control applies live (caption commits on blur/Enter/close with no dirty guard).
 */
export function IllustrationsDialog() {
  const { t, tp } = useI18n();
  const { open, structure, activeVolumeId, images, busyLabel, setImagesModalOpen } =
    useStudioShallow((s) => ({
      open: s.activeModal?.kind === 'images',
      structure: s.structure,
      activeVolumeId: s.activeVolumeId,
      images: s.images,
      busyLabel: s.busyLabel,
      setImagesModalOpen: s.setImagesModalOpen,
    }));

  const bodyRef = useRef<IllustrationsBodyHandle | null>(null);
  const [footerState, setFooterState] = useState<IllustrationsFooterState>(
    INITIAL_ILLUSTRATIONS_FOOTER_STATE,
  );

  const activeVol = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const activeNodeIds = useMemo(
    () =>
      activeVol?.node_ids && activeVol.node_ids.length > 0 ? new Set(activeVol.node_ids) : null,
    [activeVol],
  );
  const scopedCount = useMemo(
    () => filterImagesForVolume(images, activeNodeIds).length,
    [images, activeNodeIds],
  );

  const dismiss = useCallback(() => setImagesModalOpen(false), [setImagesModalOpen]);
  const handleClose = useIllustrationsCloseGuard(bodyRef, footerState.busy, dismiss);

  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) void handleClose();
      }}
      title={
        scopedCount > 0
          ? `${t('images.openGallery')} (${tp('images.countSummary', scopedCount)})`
          : t('images.openGallery')
      }
      size="xl"
      testId="images-dialog"
      footer={
        <IllustrationsFooter
          bodyRef={bodyRef}
          state={footerState}
          busyLabel={busyLabel}
          onRequestClose={handleClose}
        />
      }
    >
      <IllustrationsBody
        bodyRef={bodyRef}
        onClose={dismiss}
        onFooterStateChange={setFooterState}
      />
    </QDialog>
  );
}
