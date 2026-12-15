import type { WarningI18n } from '@/client/humanizeError';
import { selectCurrentSheets, selectTextDraftCount } from '@/state/store/helpers';
import type { ExportPreflightState, StudioState } from '@/state/store/types';
import {
  activeImageWarnings,
  blocksPrint,
  exportPreflightEngineWarnings,
  isOversizedImage,
} from './inspectorWarnings';

export function preflightSources(s: StudioState) {
  return {
    structure: s.structure,
    activeVolumeId: s.activeVolumeId,
    selectedNodeId: s.selectedNodeId,
    volumeSettings: s.volumeSettings,
    diagnostics: s.diagnostics,
    imposedOutput: selectCurrentSheets(s),
    images: s.images,
    isPdfProject: s.isPdfProject,
    textDraftCount: selectTextDraftCount(s),
  };
}

/** The download gate, warning list and confirmation must agree on the same file. */
export function printPreflight(
  { kind, delivery }: ExportPreflightState,
  sources: ReturnType<typeof preflightSources>,
  i18n: WarningI18n,
) {
  const { structure, activeVolumeId, volumeSettings, diagnostics, images, isPdfProject } = sources;
  const shortItems = diagnostics?.short_trailing_pages ?? [];
  const widowItems = diagnostics?.widows_and_orphans ?? [];
  const volume = structure?.volumes.find((v) => v.volume_id === activeVolumeId);
  const imageItems = activeImageWarnings(
    diagnostics, images, volumeSettings?.artwork_diagnostics, isPdfProject,
    volume?.node_ids?.length ? new Set(volume.node_ids) : null,
  );
  const engineWarnings = exportPreflightEngineWarnings(
    kind, { ...sources, selection: sources }, i18n, delivery,
  );
  const oversized = imageItems.filter(isOversizedImage);
  const blocker = engineWarnings.find((w) => blocksPrint(w, delivery));
  return {
    shortItems, widowItems, imageItems, engineWarnings, oversized, blocker,
    blocked: oversized.length > 0 || !!blocker,
    count: engineWarnings.length + imageItems.length + shortItems.length + widowItems.length,
  };
}
