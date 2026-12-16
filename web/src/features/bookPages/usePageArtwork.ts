import { useRef, useState } from 'react';
import { formatByteLimit } from '@/client/humanizeError';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudioSelector, useStudioStoreApi } from '@/state/studioStore';
import {
  artworkAssignmentPatchForTarget,
  assetForBookPageTarget,
  uploadedArtworkAssetId,
} from './bookPagesModel';

interface Upload {
  assetId: string;
  file: File;
  libraryRevision?: string;
  inBook?: boolean;
  current: () => boolean;
}

export function usePageArtwork(
  target: PageDesignTarget,
  flush: () => Promise<boolean>,
  showArtwork: () => void,
) {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const uploading = useStudioSelector((s) => s.pendingAssetWrites.pages > 0);
  const input = useRef<HTMLInputElement | null>(null);
  const [overwrite, setOverwrite] = useState<Upload | null>(null);
  const revision = useRef(0);

  // The same page can be opened again, even with the same asset selected.
  // Registration belongs to the library. Assignment belongs to this one selection.
  const capture = () => {
    const { client, projectGen, activeVolumeId, activeModal } = store.getState();
    const choice = revision.current;
    return () => {
      const state = store.getState();
      return choice === revision.current && !state.openingProject &&
        state.client === client && state.projectGen === projectGen &&
        state.activeVolumeId === activeVolumeId && state.activeModal === activeModal &&
        activeModal?.kind === 'pageDesign' && activeModal.target === target;
    };
  };

  const supersede = () => { revision.current += 1; };

  const assign = async (assetId: string | null, current: () => boolean, uploaded = false) => {
    if (!current()) return;
    if (!(await flush()) || !current()) return;
    const { activeVolumeId, volumeSettings, updateTypography } = store.getState();
    if (volumeSettings?.volume_id !== activeVolumeId) return;
    const { layout, state_version } = volumeSettings;
    if (target.kind === 'added_page' && !layout.added_pages?.some((p) => p.id === target.id)) return;
    const reset = assetId !== null && (uploaded || assetId !== assetForBookPageTarget(layout, target));
    const patch = artworkAssignmentPatchForTarget(layout, target, assetId, reset);
    let committed: number | undefined;
    const ok = await updateTypography(patch, true, {
      volumeId: activeVolumeId,
      guard: uploaded ? {
        expectedStateVersion: state_version,
        onApplied: (version) => { committed = version; },
      } : undefined,
    });
    if (ok && uploaded && current() && store.getState().volumeSettings?.state_version === committed) {
      showArtwork();
    }
  };

  const upload = async (request: Upload, replace: boolean) => {
    if (!request.current()) return;
    const { assetId, file, libraryRevision, current } = request;
    const ok = await store.getState().registerCraftAsset('pages', assetId, file, replace, {
      libraryRevision,
      onConflict: () => {
        if (current()) setOverwrite({ ...request, inBook: true });
      },
    });
    if (ok) await assign(assetId, current, true);
  };

  const picker = useRef<(() => boolean) | null>(null);
  const accept = (file: File) => {
    const allowed = picker.current?.() ?? true;
    picker.current = null;
    const { volumeSettings, localAssets, pendingAssetWrites, pushToast } = store.getState();
    if (!allowed || !volumeSettings || pendingAssetWrites.pages > 0) return;
    const maxBytes = volumeSettings.bounds.image.max_asset_bytes;
    if (file.size > maxBytes) {
      pushToast('danger', t('errors.imageTooLarge', { size: formatByteLimit(maxBytes, t) }));
      return;
    }
    supersede();
    const assetId = uploadedArtworkAssetId(file.name, target);
    const request = { assetId, file, libraryRevision: localAssets?.library_revision, current: capture() };
    if (localAssets?.pages.includes(assetId)) setOverwrite(request);
    else void upload(request, false);
  };

  return {
    input, uploading, accept, supersede,
    pick: () => {
      picker.current = capture();
      input.current?.click();
    },
    select: (assetId: string | null) => {
      supersede();
      void assign(assetId, capture());
    },
    overwrite: overwrite?.current() ? overwrite : null,
    cancel: () => setOverwrite(null),
    confirm: () => {
      setOverwrite(null);
      if (overwrite) void upload(overwrite, true);
    },
  };
}
