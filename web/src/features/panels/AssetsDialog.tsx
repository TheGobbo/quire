import { Check, ExternalLink, Trash2, Upload } from '@/ui/icons';
import { lazy, Suspense, useEffect, useMemo, useRef, useState } from 'react';
import {
  DEFAULT_FONT_FAMILY,
  fontFileFamily,
  removesLastFontFace,
} from '@/client/fontSummary';
import { humanizeError } from '@/client/humanizeError';
import type {
  ImageDiagnostic,
  ImageRole,
  LayoutSpec,
  TypographyPatch,
  VolumeSettingsView,
} from '@/client/types';
import styles from '@/components/studio.module.css';
import { type MessageKey, useI18n } from '@/i18n';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import type { FontUploadItem } from '@/state/store/types';
import { type StudioState, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QFilename, filenameEdges, QInput, QNumberInput, QSectionHeading, QSelect, QPendingSpinner, QTabs, QTabsList, QTabsPanel, QTabsTab } from '@/ui';
import localStyles from './AssetsDialog.module.css';
import {
  canRemoveQuarantinedFont,
  libraryFontsOutsideQuarantine,
  type PendingQuarantinedRemoval,
  quarantinedFontLabel,
  QuarantinedFontRemoveConfirm,
} from './FontQuarantine';
import { woodcutAlphabet } from './assetNames';
import {
  activeMissingGlyphWarning, dpiSeverityLabel, imageRoleLabel, imageWarningHint,
} from './inspectorWarnings';

const DictionariesTab = lazy(() => import('./DictionariesTab'));

const INITIAL_LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('');

/** The settings that print an image of the ornament library, by its role in core's diagnostics. */
const ORNAMENT_USES = [
  {
    role: 'scene_break',
    assetOf: (layout) => layout.scene_break_asset,
    unlink: { scene_break_asset: null },
    usage: 'assets.usageSceneBreak',
  },
  {
    role: 'chapter_heading_ornament',
    assetOf: (layout) => layout.chapter_heading_ornament_asset,
    unlink: { chapter_heading_ornament_asset: null },
    usage: 'assets.usageHeadingOrnament',
    badge: 'heading',
  },
  {
    role: 'title_page_ornament',
    assetOf: (layout) => layout.title_page_ornament.asset,
    unlink: { title_page_ornament: { asset: null } },
    usage: 'images.roleTitlePageOrnament',
    badge: 'title-page',
  },
  {
    role: 'divider_ornament',
    assetOf: (layout) => layout.divider_ornament.asset,
    unlink: { divider_ornament: { asset: null } },
    usage: 'assets.usageDividerOrnament',
    badge: 'divider',
  },
  {
    role: 'end_page_ornament',
    assetOf: (layout) => layout.end_page_ornament.asset,
    unlink: { end_page_ornament: { asset: null } },
    usage: 'images.roleEndPageOrnament',
    badge: 'end-page',
  },
] as const satisfies readonly {
  role: ImageRole;
  assetOf: (layout: LayoutSpec) => string | null | undefined;
  /** Takes the image out of this place only. */
  unlink: TypographyPatch;
  usage: MessageKey;
  /** Names the role's badge on the image's row. A scene break shows its own controls there. */
  badge?: string;
}[];

type OrnamentUse = (typeof ORNAMENT_USES)[number];

/** The lowest-DPI warning for an asset in any of `roles`, or `null` when it prints fine. */
function artworkWarning(
  diagnostics: ImageDiagnostic[] | null | undefined,
  roles: readonly ImageRole[],
  assetId: string,
): ImageDiagnostic | null {
  let worst: ImageDiagnostic | null = null;
  for (const d of diagnostics ?? []) {
    if (!roles.includes(d.role) || d.asset_id !== assetId || d.severity === 'ok') continue;
    if (!worst || (d.effective_dpi ?? 0) < (worst.effective_dpi ?? 0)) worst = d;
  }
  return worst;
}

export interface OrnamentRowUsage {
  /** What the ornament prints as in this book. */
  roles: readonly OrnamentUse['role'][];
  dpiWarning: ImageDiagnostic | null;
}

/** Summarizes how an ornament library asset is used in the active volume layout. */
export function describeOrnamentUsage(
  id: string,
  layout: LayoutSpec | null | undefined,
  artworkDiagnostics: ImageDiagnostic[] | null | undefined,
  canTypeset: boolean,
): OrnamentRowUsage {
  const uses =
    canTypeset && layout ? ORNAMENT_USES.filter(({ assetOf }) => assetOf(layout) === id) : [];
  const roles = uses.map(({ role }) => role);
  return { roles, dpiWarning: artworkWarning(artworkDiagnostics, roles, id) };
}

function ArtworkDpiBadge({ diagnostic }: { diagnostic: ImageDiagnostic }) {
  const { t } = useI18n();
  const tip = imageWarningHint(diagnostic, t) ?? dpiSeverityLabel(diagnostic.severity, t);
  return (
    <QBadge
      tone={diagnostic.severity === 'critical' ? 'danger' : 'warn'}
      title={tip}
      testId={`assets-dpi-${diagnostic.role}-${diagnostic.asset_id}`}
    >
      {diagnostic.effective_dpi != null
        ? t('images.dpiValue', { dpi: Math.floor(diagnostic.effective_dpi) })
        : dpiSeverityLabel(diagnostic.severity, t)}
    </QBadge>
  );
}

type FamiliesByFile = Readonly<Record<string, readonly string[]>> | undefined;

/**
 * The user's font files grouped by the family names the core parsed from each, so a collection
 * with several families is one group. A file the core never parsed falls back to the loaded
 * family its name matches, and a file with no known family stands alone under its name.
 */
export function groupFontFiles(
  files: readonly string[],
  families: readonly string[],
  familiesByFile: FamiliesByFile,
): Array<{ family: string; files: string[] }> {
  const groups = new Map<string, string[]>();
  for (const file of files) {
    const parsed =
      familiesByFile && Object.hasOwn(familiesByFile, file) ? familiesByFile[file] : null;
    const family = parsed
      ? parsed.join(', ') || file
      : (fontFileFamily(file, families) ?? file);
    groups.set(family, [...(groups.get(family) ?? []), file]);
  }
  return Array.from(groups, ([family, groupFiles]) => ({ family, files: groupFiles })).sort(
    (a, b) => a.family.localeCompare(b.family),
  );
}

/** True when removing every file in `removed` leaves the book without a face of `family`. */
export function removesFontFamily(
  removed: readonly string[],
  family: string,
  files: readonly string[],
  families: readonly string[],
  familiesByFile: FamiliesByFile,
): boolean {
  const kept = files.filter((f) => !removed.includes(f));
  return removed.some((file) =>
    removesLastFontFace(file, family, [...kept, file], families, familiesByFile),
  );
}

interface InitialUploadItem {
  assetId: string;
  letter: string;
  file: File;
  edges?: ReturnType<typeof filenameEdges>;
}

type PendingOverwrite =
  | { kind: 'fontZip'; file: File; remainingZips: File[] }
  | {
      kind: 'fontsBulk';
      files: FontUploadItem[];
      conflicts: string[];
      fresh: FontUploadItem[];
      remainingZips: File[];
    }
  | { kind: 'ornament'; assetId: string; file: File; revision: number; inBook?: boolean }
  | {
      kind: 'initials';
      items: InitialUploadItem[];
      conflicts: InitialUploadItem[];
      fresh: InitialUploadItem[];
      inBook?: boolean;
    };

type GuardedAssetCategory = 'fonts' | 'initials' | 'ornaments';

interface RemovalScope {
  modal: StudioState['activeModal'];
  projectGen: number;
  activeVolumeId: number;
  stateVersion?: number;
}

interface PendingRemoveConfirm extends RemovalScope {
  libraryRevision?: string;
  removed?: boolean;
  category: GuardedAssetCategory;
  assetIds: string[];
  name: string;
  usages: string[];
  unlinks: Array<{ volumeId: number; patch: TypographyPatch }>;
}

/** Builds the typography patch that unlinks `assetIds` from one volume's layout, or null when unused. */
export function buildUnlinkPatch(
  category: GuardedAssetCategory,
  assetIds: readonly string[],
  layout: LayoutSpec,
  fontRemovalUnsets: (ids: readonly string[], family: string | null | undefined) => boolean,
): TypographyPatch | null {
  const patch: TypographyPatch = {};
  if (category === 'fonts') {
    if (fontRemovalUnsets(assetIds, layout.font_family)) {
      patch.font_family = DEFAULT_FONT_FAMILY;
    }
    if (fontRemovalUnsets(assetIds, layout.chapter_heading_font)) {
      patch.chapter_heading_font = null;
    }
    if (fontRemovalUnsets(assetIds, layout.monospace_font)) {
      patch.monospace_font = null;
    }
    if (
      layout.drop_cap.mode === 'typographic' &&
      fontRemovalUnsets(assetIds, layout.drop_cap.font_family)
    ) {
      patch.drop_cap = { ...layout.drop_cap, font_family: null };
    }
  }
  if (category === 'ornaments') {
    for (const { assetOf, unlink } of ORNAMENT_USES) {
      const id = assetOf(layout);
      if (id && assetIds.includes(id)) Object.assign(patch, unlink);
    }
  }
  if (category === 'initials') {
    if (layout.drop_cap.mode === 'woodcut_images') {
      const remaining = Object.fromEntries(
        Object.entries(layout.drop_cap.assets_by_letter).filter(([, id]) => !assetIds.includes(id)),
      );
      if (Object.keys(remaining).length !== Object.keys(layout.drop_cap.assets_by_letter).length) {
        patch.drop_cap =
          Object.keys(remaining).length > 0
            ? {
                mode: 'woodcut_images',
                assets_by_letter: remaining,
                lines: layout.drop_cap.lines,
                gap_mm: layout.drop_cap.gap_mm,
              }
            : { mode: 'none' };
      }
    }
    const ovPatch: Record<string, { drop_cap_asset: null }> = {};
    for (const [nid, ov] of Object.entries(layout.chapter_overrides)) {
      if (ov.drop_cap_asset && assetIds.includes(ov.drop_cap_asset)) {
        ovPatch[nid] = { drop_cap_asset: null };
      }
    }
    if (Object.keys(ovPatch).length > 0) {
      patch.chapter_overrides = ovPatch;
    }
  }
  return Object.keys(patch).length > 0 ? patch : null;
}

function AssetThumb({
  category,
  assetId,
  rev,
}: {
  category: 'initials' | 'ornaments';
  assetId: string;
  rev: number;
}) {
  const url = useAssetObjectUrl(assetId, category, rev);

  if (!url) return null;
  return (
    <span
      className={`${styles.assetThumbBox} ${
        category === 'ornaments' ? styles.assetThumbOrnament : styles.assetThumbInitial
      }`}
      data-testid={`asset-thumb-${category}-${assetId}`}
    >
      <img src={url} alt={assetId} loading="lazy" decoding="async" className={styles.assetThumbImg} />
    </span>
  );
}

export function AssetsDialog() {
  const studio = useStudioStoreApi();
  const { t, tp } = useI18n();
  const {
    runtime,
    client,
    projectGen,
    structure,
    volumeSettings,
    missingSamples,
    assetsModal,
    setAssetsOpen,
    localAssets,
    pendingAssetWrites,
    refreshAssets,
    registerUserFont,
    registerUserFontsBatch,
    normalizeFontFilename,
    registerCraftAsset,
    registerCraftAssetsBatch,
    removeLocalAssets,
    reenableQuarantinedFont,
    removeQuarantinedFont,
    updateTypography,
    pushToast,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    client: s.client,
    projectGen: s.projectGen,
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    missingSamples: s.capabilities.can_typeset && s.activeModal?.kind === 'assets'
      ? activeMissingGlyphWarning(s)?.detail
      : null,
    assetsModal: s.activeModal?.kind === 'assets' ? s.activeModal : null,
    setAssetsOpen: s.setAssetsOpen,
    localAssets: s.localAssets,
    pendingAssetWrites: s.pendingAssetWrites,
    refreshAssets: s.refreshAssets,
    registerUserFont: s.registerUserFont,
    registerUserFontsBatch: s.registerUserFontsBatch,
    normalizeFontFilename: s.normalizeFontFilename,
    registerCraftAsset: s.registerCraftAsset,
    registerCraftAssetsBatch: s.registerCraftAssetsBatch,
    removeLocalAssets: s.removeLocalAssets,
    reenableQuarantinedFont: s.reenableQuarantinedFont,
    removeQuarantinedFont: s.removeQuarantinedFont,
    updateTypography: s.updateTypography,
    pushToast: s.pushToast,
  }));

  const assetsOpen = assetsModal !== null;
  const [tab, setTab] = useState(assetsModal?.initialTab === 'dictionaries' ? 'dictionaries' : 'assets');
  const samples = missingSamples?.kind === 'missing_glyphs' ? missingSamples.samples : null;
  const fontInputRef = useRef<HTMLInputElement | null>(null);
  const ornamentInputRef = useRef<HTMLInputElement | null>(null);
  const initialInputRef = useRef<HTMLInputElement | null>(null);
  const bulkInitialsInputRef = useRef<HTMLInputElement | null>(null);
  const uploadCurrent = () => {
    const state = studio.getState();
    return !!assetsModal && state.activeModal === assetsModal && !state.openingProject &&
      state.projectGen === projectGen && state.client === client;
  };
  const [selecting, setSelecting] = useState(false);
  const runUpload = async (upload: () => Promise<void>) => {
    if (!uploadCurrent()) return;
    setSelecting(true);
    try {
      await upload();
    } catch (err) {
      if (uploadCurrent()) pushToast('danger', humanizeError(err, t).message);
    } finally {
      setSelecting(false);
    }
  };
  const ornamentRevision = useRef(0);
  const [ornamentId, setOrnamentIdText] = useState('');
  const [ornamentIdDirty, setOrnamentIdDirty, isOrnamentIdDirty] = useDirtyState();
  const setOrnamentId = (next: string) => {
    ornamentRevision.current += 1;
    setOrnamentIdText(next);
    setOrnamentIdDirty(next.trim().length > 0);
  };
  const dirtyGuard = useDirtyGuard(ornamentIdDirty, () => setOrnamentId(''), isOrnamentIdDirty);
  const [initialLetter, setInitialLetter] = useState('A');
  const [thumbRev, setThumbRev] = useState(0);
  const [overwrite, queueOverwrite] = useState<
    (PendingOverwrite & { libraryRevision?: string; current: () => boolean }) | null
  >(null);
  const pendingOverwrite = overwrite?.current() ? overwrite : null;
  // An automatic library refresh must not approve a file that changed under the prompt.
  const libraryRevision = pendingOverwrite ? pendingOverwrite.libraryRevision : localAssets?.library_revision;
  const setPendingOverwrite = (target: PendingOverwrite | null) =>
    queueOverwrite(target && uploadCurrent() ? { ...target, libraryRevision, current: uploadCurrent } : null);
  const [pendingRemoval, setPendingRemoveInUse] = useState<PendingRemoveConfirm | null>(null);
  const pendingRemoveInUse = pendingRemoval?.modal === assetsModal ? pendingRemoval : null;
  const [removingInUse, setRemovingInUse] = useState(false);
  const [pendingQuarantinedRemoval, setPendingQuarantinedRemoval] =
    useState<PendingQuarantinedRemoval | null>(null);
  const removingInUseRef = useRef(false);

  useEffect(() => {
    if (assetsOpen && tab === 'assets') {
      void refreshAssets();
    }
  }, [assetsOpen, tab, refreshAssets]);

  const isNative = runtime?.mode === 'local_native';
  const canRemove = Boolean(client?.removeLocalAsset);
  // An upload needs the engine; before it has started, the controls wait instead of dropping the file.
  const engineReady = client != null;
  const uploadDisabled = !engineReady || selecting || Object.values(pendingAssetWrites).some(Boolean);
  const engineStartingTip = engineReady ? undefined : t('common.compilingEngine');
  const canTypeset = Boolean(structure?.capabilities.can_typeset);
  const woodcutActive = volumeSettings?.layout.drop_cap.mode === 'woodcut_images';
  const artworkDiagnostics = volumeSettings?.artwork_diagnostics;
  const sceneBreakBounds = volumeSettings?.bounds.layout.scene_break_height_mm;

  const quarantinedFonts = localAssets?.quarantined_fonts ?? [];
  const fonts = libraryFontsOutsideQuarantine(localAssets);
  const fontBusy = pendingAssetWrites.fonts > 0;
  const initials = localAssets?.initials ?? [];
  const initialLetters = new Map(Object.entries(localAssets?.initial_letters ?? {}));
  const ornaments = localAssets?.ornaments ?? [];
  const labels = useMemo(() => ({
    disabled: filenameEdges((localAssets?.quarantined_fonts ?? []).map(quarantinedFontLabel)),
    fonts: filenameEdges(localAssets?.fonts ?? []),
    initials: filenameEdges(localAssets?.initials ?? []),
    ornaments: filenameEdges(localAssets?.ornaments ?? []),
  }), [localAssets]);
  const fontGroups = groupFontFiles(
    fonts,
    localAssets?.loaded_font_families ?? [],
    localAssets?.font_families,
  );

  /** True when removing font files `files` leaves the book without a face of `family`. */
  const fontRemovalUnsets = (files: readonly string[], family: string | null | undefined) =>
    family
      ? removesFontFamily(
          files,
          family,
          fonts,
          localAssets?.loaded_font_families ?? [],
          localAssets?.font_families,
        )
      : false;

  const layoutUsages = (
    category: GuardedAssetCategory,
    assetIds: readonly string[],
    layout: LayoutSpec,
  ): string[] => {
    const uses: string[] = [];
    if (category === 'fonts') {
      if (fontRemovalUnsets(assetIds, layout.font_family)) {
        uses.push(t('assets.usageBodyFont'));
      }
      if (fontRemovalUnsets(assetIds, layout.chapter_heading_font)) {
        uses.push(t('assets.usageHeadingFont'));
      }
      if (fontRemovalUnsets(assetIds, layout.monospace_font)) {
        uses.push(t('assets.usageMonospaceFont'));
      }
      if (
        layout.drop_cap.mode === 'typographic' &&
        fontRemovalUnsets(assetIds, layout.drop_cap.font_family)
      ) {
        uses.push(t('assets.usageDropCapFont'));
      }
    }
    if (category === 'ornaments') {
      for (const { assetOf, usage } of ORNAMENT_USES) {
        const id = assetOf(layout);
        if (id && assetIds.includes(id)) uses.push(t(usage));
      }
    }
    if (category === 'initials') {
      if (layout.drop_cap.mode === 'woodcut_images') {
        const letters = Object.entries(layout.drop_cap.assets_by_letter)
          .filter(([, id]) => assetIds.includes(id))
          .map(([ch]) => ch);
        if (letters.length > 0) {
          uses.push(t('assets.usageWoodcut', { letters: letters.join(', ') }));
        }
      }
      const chOvCount = Object.values(layout.chapter_overrides).filter(
        (ov) => ov.drop_cap_asset && assetIds.includes(ov.drop_cap_asset),
      ).length;
      if (chOvCount > 0) {
        uses.push(tp('assets.usageChapterOverride', chOvCount));
      }
    }
    return uses;
  };

  const removalCurrent = (scope: RemovalScope, interrupted?: string) => {
    const state = studio.getState();
    if (state.openingProject || state.projectGen !== scope.projectGen) return false;
    if (state.activeModal !== scope.modal) {
      if (interrupted) pushToast('warn', interrupted);
      return false;
    }
    // A failed refresh may leave the displayed report behind our acknowledged write.
    // A newer revision can never authorize an older patch, even after Undo.
    if (state.activeVolumeId !== scope.activeVolumeId || state.typographyPending ||
        state.impositionPending || (scope.stateVersion !== undefined && (
          (state.structure?.state_version ?? 0) > scope.stateVersion ||
          (state.volumeSettings?.state_version ?? 0) > scope.stateVersion
        ))) {
      pushToast('warn', interrupted ?? t('toast.historyChanged'));
      return false;
    }
    return true;
  };

  // Freeze both the explanation and the patches against one reviewed library and book.
  // The listing after deletion can no longer tell us which fonts the removed files supplied.
  const findAssetUsages = async (
    category: GuardedAssetCategory,
    assetIds: readonly string[],
  ): Promise<Pick<PendingRemoveConfirm, 'usages' | 'unlinks' | 'stateVersion'> | null> => {
    const usages: string[] = [];
    const unlinks: PendingRemoveConfirm['unlinks'] = [];
    if (!canTypeset) return { usages, unlinks };
    if (!client || !structure?.volumes.length) return null;
    let books: VolumeSettingsView[];
    try {
      books = await Promise.all(structure.volumes.map((v) => client.getVolumeSettings(v.volume_id)));
    } catch {
      return null;
    }
    const stateVersion = books[0].state_version;
    if (!Number.isSafeInteger(stateVersion)) return null;
    for (const [i, book] of books.entries()) {
      if (book.state_version !== stateVersion || book.volume_id !== structure.volumes[i].volume_id) return null;
      const patch = buildUnlinkPatch(category, assetIds, book.layout, fontRemovalUnsets);
      if (!patch) continue;
      unlinks.push({ volumeId: book.volume_id, patch });
      const uses = layoutUsages(category, assetIds, book.layout).join(', ');
      usages.push(books.length === 1 ? uses :
        t('common.colonPair', { a: t('pane.volBadge', { id: book.volume_id }), b: uses }));
    }
    return { usages, unlinks, stateVersion };
  };

  const removeRequestRef = useRef(false);
  const requestRemoveAsset = async (
    category: GuardedAssetCategory,
    assetIds: string[],
    name: string,
  ) => {
    if (removeRequestRef.current) return;
    removeRequestRef.current = true;
    const scope = { modal: assetsModal, projectGen, activeVolumeId: studio.getState().activeVolumeId };
    try {
      const usage = await findAssetUsages(category, assetIds);
      if (!removalCurrent({ ...scope, stateVersion: usage?.stateVersion })) return;
      if (!usage) {
        pushToast('danger', t('assets.usageCheckFailed', { id: name }));
        return;
      }
      const target = { ...scope, ...usage, category, assetIds, name, libraryRevision };
      if (usage.unlinks.length > 0 || (category === 'fonts' && assetIds.length > 1)) {
        setPendingRemoveInUse(target);
      } else {
        await removeAndUnlink(target);
      }
    } finally {
      removeRequestRef.current = false;
    }
  };

  const removeAndUnlink = async (target: PendingRemoveConfirm): Promise<void> => {
    const scope = { ...target };
    const interrupted = t('assets.unlinkInterrupted', { id: target.name });
    let stop = false;
    const guard = () => scope.stateVersion === undefined ? undefined : {
      expectedStateVersion: scope.stateVersion,
      onApplied: (version: number) => { scope.stateVersion = version; },
      onInterrupted: () => {
        stop = true;
        return interrupted;
      },
    };
    if (!removalCurrent(scope, target.removed ? interrupted : undefined)) return;
    if (!target.removed) {
      const removed = await removeLocalAssets(target.category, target.assetIds, target.name, {
        libraryRevision: target.libraryRevision, guard: guard(), deferSuccess: target.unlinks.length > 0,
      });
      if (!removed) return;
    }
    for (const [index, { volumeId, patch }] of target.unlinks.entries()) {
      if (!removalCurrent(scope, interrupted)) return;
      const updated = await updateTypography(patch, true, { volumeId, guard: guard() });
      if (!updated) {
        if (!stop && removalCurrent(scope, interrupted)) {
          // A peer may already have reused the name. Retry only the remaining edits.
          setPendingRemoveInUse({ ...scope, removed: true, unlinks: target.unlinks.slice(index) });
        }
        return;
      }
    }
    if (target.unlinks.length && removalCurrent(scope, interrupted)) {
      pushToast('neutral', t('toast.assetRemoved', { id: target.name }));
    }
  };

  const confirmRemoveInUseAsset = async () => {
    const target = pendingRemoveInUse;
    if (!target || removingInUseRef.current) return;
    removingInUseRef.current = true;
    setRemovingInUse(true);
    try {
      await removeAndUnlink(target);
      // A lost reply is not permission to delete again. A retry has its own target.
      setPendingRemoveInUse((pending) => pending === target ? null : pending);
    } finally {
      removingInUseRef.current = false;
      setRemovingInUse(false);
    }
  };

  const removalMessage = ({ name: id, category, removed, usages, assetIds }: PendingRemoveConfirm) => {
    const lead = (text: string) => <p className={styles.preflightLead}>{text}</p>;
    if (removed) return lead(t('assets.unlinkIncomplete', { id }));
    if (category !== 'fonts') return lead(t('assets.removeInUseBody', { id, usages: usages.join(', ') }));
    const files = assetIds.join(', ');
    if (!usages.length) return lead(t('assets.removeFontFamilyBody', { id, count: assetIds.length, files }));
    return (
      <>
        {lead(t('assets.removeFontInUseBody', { id }))}
        <ul className={styles.preflightList}>
          {usages.map((usage) => <li key={usage}>{usage}</li>)}
          <li>{t('common.colonPair', { a: tp('assets.fontFiles', assetIds.length), b: files })}</li>
        </ul>
      </>
    );
  };

  const syncActiveWoodcutLetters = async (items: InitialUploadItem[]) => {
    if (
      !canTypeset ||
      volumeSettings?.layout.drop_cap.mode !== 'woodcut_images' ||
      !uploadCurrent()
    ) return;
    const style = volumeSettings.layout.drop_cap;
    const byLetter = { ...style.assets_by_letter };
    for (const { letter, assetId } of items) byLetter[letter] = assetId;
    return updateTypography(
      { drop_cap: { ...style, assets_by_letter: byLetter } },
      true,
      { volumeId: volumeSettings.volume_id },
    );
  };

  const applyWoodcutDropCaps = async () => {
    if (!canTypeset || !volumeSettings) return;
    const { drop_cap_lines, drop_cap_gap_mm } = volumeSettings.bounds.layout;
    const ok = await updateTypography({
      drop_cap: woodcutActive
        ? { mode: 'none' }
        : {
            mode: 'woodcut_images',
            assets_by_letter: woodcutAlphabet(localAssets?.initial_letters),
            lines: drop_cap_lines.default,
            gap_mm: drop_cap_gap_mm.default,
          },
    });
    if (!ok) return;
    pushToast('ok', woodcutActive ? t('assets.woodcutDisabled') : t('assets.woodcutEnabled'));
  };

  const commitInitialsUpload = async (items: InitialUploadItem[], approved: InitialUploadItem[] = []) => {
    if (items.length === 0) return;
    if (items.length === 1) {
      const ok = await registerCraftAsset('initials', items[0].assetId, items[0].file, approved.includes(items[0]), {
        libraryRevision,
        onConflict: () =>
          setPendingOverwrite({
            kind: 'initials',
            items,
            conflicts: items,
            fresh: [],
            inBook: true,
          }),
      });
      if (!ok) return;
      await syncActiveWoodcutLetters(items);
    } else {
      const registered = await registerCraftAssetsBatch(
        'initials',
        items,
        new Set(approved.map((item) => item.assetId)),
        {
          libraryRevision,
          current: uploadCurrent,
          onConflicts: (conflictIds) => {
            const setIds = new Set(conflictIds);
            const conflicted = items.filter((x) => setIds.has(x.assetId));
            if (conflicted.length > 0) {
              setPendingOverwrite({
                kind: 'initials',
                items: conflicted,
                conflicts: conflicted,
                fresh: [],
                inBook: true,
              });
            }
          },
        },
      );
      if (registered.length > 0) {
        const accepted = new Set(registered);
        await syncActiveWoodcutLetters(items.filter((item) => accepted.has(item.assetId)));
      }
    }
    setThumbRev((n) => n + 1);
  };

  const processZipQueue = async (zips: File[], approved?: File) => {
    for (const [i, file] of zips.entries()) {
      if (!uploadCurrent()) return;
      const outcome = await registerUserFont(file, file === approved, { libraryRevision });
      if (outcome?.status === 'conflict') {
        setPendingOverwrite({ kind: 'fontZip', file, remainingZips: zips.slice(i + 1) });
        return;
      }
    }
  };

  const commitFontFiles = async (files: FontUploadItem[], remainingZips: File[]) => {
    if (files.length === 1 && files[0].existing !== null) {
      const { file, existing } = files[0];
      const result = await registerUserFont(file, !!existing, { libraryRevision });
      if (result?.status === 'conflict') {
        if (uploadCurrent()) pushToast('warn', t('errors.localAssetLibraryChanged'));
        return;
      }
    } else if (files.length) {
      const conflicts = await registerUserFontsBatch(files, { libraryRevision, current: uploadCurrent });
      if (!conflicts) return;
      if (conflicts.length) {
        if (uploadCurrent()) pushToast('warn', t('errors.localAssetLibraryChanged'));
        return;
      }
    }
    await processZipQueue(remainingZips);
  };

  const handleFontFiles = async (fileList: FileList) => {
    const files: FontUploadItem[] = [];
    const remainingZips: File[] = [];
    const stored = new Set(localAssets?.fonts);
    const targets = localAssets?.font_upload_targets;
    for (const file of Array.from(fileList)) {
      const name = await normalizeFontFilename(file);
      if (!uploadCurrent()) return;
      if (name?.zip) {
        remainingZips.push(file);
        continue;
      }
      // Failed preflight goes to normal admission without replacement permission.
      const existing = name && stored.has(name.stored_name) ? name.stored_name
        : name && targets && Object.hasOwn(targets, name.key) ? targets[name.key] : undefined;
      files.push({ file, key: name?.key, existing });
    }
    const conflicts = [...new Set(files.flatMap(({ existing }) => existing ? [existing] : []))];
    if (conflicts.length) {
      const fresh = files.filter((item) => !item.existing);
      setPendingOverwrite({ kind: 'fontsBulk', files, conflicts, fresh, remainingZips });
      return;
    }
    await commitFontFiles(files, remainingZips);
  };

  // An upload can finish after the user has started naming the next ornament.
  const registerOrnament = async (
    assetId: string, file: File, overwrite: boolean, revision = ornamentRevision.current,
  ) => {
    const ok = await registerCraftAsset('ornaments', assetId, file, overwrite, {
      libraryRevision,
      onConflict: () => setPendingOverwrite({ kind: 'ornament', assetId, file, revision, inBook: true }),
    });
    if (!ok) return;
    setThumbRev((n) => n + 1);
    if (revision === ornamentRevision.current) setOrnamentId('');
  };

  const handleOrnamentFile = async (file: File) => {
    if (!client) return;
    const revision = ornamentRevision.current;
    const assetId = await client.ornamentUploadId(file.name, ornamentId, ornaments);
    if (!uploadCurrent()) return;
    if (!assetId) {
      pushToast('warn', t('assets.invalidOrnamentId'));
      return;
    }
    if (ornaments.includes(assetId)) {
      setPendingOverwrite({ kind: 'ornament', assetId, file, revision });
      return;
    }
    await registerOrnament(assetId, file, false, revision);
  };

  const handleSingleInitialFile = async (file: File) => {
    const assetId = `init-${initialLetter.toLowerCase()}`;
    const item: InitialUploadItem = { assetId, letter: initialLetter, file };
    if (initials.includes(assetId)) {
      setPendingOverwrite({ kind: 'initials', items: [item], conflicts: [item], fresh: [] });
      return;
    }
    await commitInitialsUpload([item]);
  };

  const handleBulkInitialFiles = async (fileList: FileList) => {
    const files = Array.from(fileList);
    if (!client || files.length === 0) return;
    const names = files.map((file) => file.name);
    const result = await client.identifyInitials(names);
    if (!uploadCurrent()) return;
    const letters = new Map(Object.entries(result));
    // A skipped alternative may be the only name that distinguishes the chosen version.
    const edges = filenameEdges(names);

    const seenLetters = new Set<string>();
    const items: InitialUploadItem[] = [];
    const unrecognized: string[] = [];
    const duplicateInBatch: string[] = [];

    for (const file of files) {
      const letter = letters.get(file.name);
      if (!letter) {
        unrecognized.push(file.name);
        continue;
      }
      if (seenLetters.has(letter)) {
        duplicateInBatch.push(`${file.name} (${letter})`);
        continue;
      }
      seenLetters.add(letter);
      items.push({ assetId: `init-${letter.toLowerCase()}`, letter, file, edges });
    }

    if (unrecognized.length > 0) {
      pushToast(
        'warn',
        tp('assets.skippedUnlettered', unrecognized.length, {
          files: unrecognized.slice(0, 3).join(', '),
        }),
      );
    }
    if (duplicateInBatch.length > 0) {
      pushToast(
        'warn',
        tp('assets.ignoredDuplicates', duplicateInBatch.length, {
          files: duplicateInBatch.slice(0, 3).join(', '),
        }),
      );
    }
    if (items.length === 0) return;

    const existingSet = new Set(initials);
    const conflicts = items.filter((item) => existingSet.has(item.assetId));
    const fresh = items.filter((item) => !existingSet.has(item.assetId));

    if (conflicts.length > 0) {
      setPendingOverwrite({ kind: 'initials', items, conflicts, fresh });
      return;
    }
    await commitInitialsUpload(items);
  };

  const assetLibrary = tab === 'assets'
    ? (
        <div className={localStyles.library}>
          <div className={styles.assetNote}>
            {isNative ? t('assets.nativeNote') : t('assets.browserNote')}
          </div>

          {/* 1. Book Fonts */}
          <section className={styles.assetSection}>
            <div>
              <QSectionHeading ruled>{t('assets.fontsSection')}</QSectionHeading>
              <div className={styles.optHint}>
                {samples ? (
                  <>
                    {t('assets.fallbackHint')} <bdi dir="ltr">{samples}</bdi>
                  </>
                ) : t('assets.fontsHint')}
              </div>
            </div>
            <div className={localStyles.uploadRow}>
              <input
                ref={fontInputRef}
                type="file"
                accept=".ttf,.otf,.ttc,.zip"
                multiple
                data-testid="assets-font-file"
                style={{ display: 'none' }}
                disabled={uploadDisabled}
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    const files = e.target.files;
                    void runUpload(() => handleFontFiles(files));
                  }
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-font"
                disabled={uploadDisabled}
                title={engineStartingTip}
                onClick={() => fontInputRef.current?.click()}
              >
                {t('assets.uploadFont')}
              </QButton>
              <QButton
                variant="ghost"
                href={samples ? 'https://fonts.google.com/noto' : 'https://fonts.google.com/'}
                newTab
                testId="assets-google-fonts-link"
                title={t('assets.browseGoogleFonts')}
                icon={<ExternalLink size={13} aria-hidden="true" />}
              >
                {samples ? t('assets.notoFonts') : t('assets.googleFonts')}
              </QButton>
            </div>

            {quarantinedFonts.length > 0 && (
              <div
                style={{ display: 'flex', flexDirection: 'column', gap: 4 }}
                data-testid="assets-quarantined-fonts"
              >
                <div className={`${styles.optHint} ${styles.optHintWarn}`}>
                  {t('fontQuarantine.dialogHint')}
                </div>
                {quarantinedFonts.map((entry) => {
                  const label = quarantinedFontLabel(entry);
                  return (
                    <div
                      key={entry.digest}
                      className={styles.diagRow}
                      data-testid={`assets-quarantined-font-${label}`}
                    >
                      <span className={localStyles.assetLabel}>
                        <QFilename name={label} edges={labels.disabled} />
                        <QBadge tone="warn">{t('fontQuarantine.badge')}</QBadge>
                      </span>
                      <div className={styles.ribbonRow} data-q-tip={label}>
                        <QButton
                          variant="secondary"
                          size="xs"
                          disabled={fontBusy}
                          ariaLabel={t('fontQuarantine.reenableAria', { name: label })}
                          title={t('common.colonPair', { a: label, b: t('fontQuarantine.reenableTip') })}
                          testId={`reenable-quarantined-font-${label}`}
                          onClick={() => void reenableQuarantinedFont(entry.digest, label)}
                        >
                          {t('fontQuarantine.reenable')}
                        </QButton>
                        {canRemoveQuarantinedFont(canRemove, entry) && (
                          <QButton
                            variant="ghost"
                            size="xs"
                            icon={<Trash2 size={12} />}
                            disabled={fontBusy}
                            ariaLabel={t('assets.removeFontAria', { name: label })}
                            testId={`remove-quarantined-font-${label}`}
                            onClick={() =>
                              setPendingQuarantinedRemoval({ digest: entry.digest, label, libraryRevision })
                            }
                          >
                            {t('common.remove')}
                          </QButton>
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
            {fontGroups.length === 0 ? (
              quarantinedFonts.length === 0 && (
                <span className={styles.optHint}>{t('assets.empty')}</span>
              )
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                {fontGroups.map(({ family, files }, idx) => {
                  const filesId = `assets-font-files-${idx}`;
                  const fileList = files.join(', ');
                  const fileLabel = files.length === 1 && files[0] === family;
                  return (
                    <div key={family} className={styles.diagRow} data-testid={`assets-font-${family}`}>
                      <span data-q-tip={fileList} className={fileLabel ? localStyles.assetLabel : undefined}>
                        {fileLabel ? <QFilename name={family} edges={labels.fonts} focusable={!client?.removeFonts} /> : family}{' '}
                        <span className={styles.optHint}>{tp('assets.fontFiles', files.length)}</span>
                        <span id={filesId} className={localStyles.srOnly}>
                          {` (${fileList})`}
                        </span>
                      </span>
                      {client?.removeFonts && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          icon={<Trash2 size={12} />}
                          disabled={fontBusy}
                          ariaLabel={t('assets.removeFontAria', { name: family })}
                          ariaDescribedBy={filesId}
                          title={fileLabel ? family : undefined}
                          testId={`remove-font-${family}`}
                          onClick={() => void requestRemoveAsset('fonts', files, family)}
                        >
                          {t('common.remove')}
                        </QButton>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* 2. Scene-Break Ornaments */}
          <section className={styles.assetSection}>
            <div>
              <QSectionHeading ruled>{t('assets.ornamentsSection')}</QSectionHeading>
              <div className={styles.optHint}>{t('assets.ornamentsHint')}</div>
            </div>
            <div className={localStyles.uploadRow}>
              <QInput
                label={t('assets.ornamentNameLabel')}
                value={ornamentId}
                onChange={setOrnamentId}
                placeholder={t('assets.ornamentNamePlaceholder')}
                testId="assets-craft-id"
              />
              <input
                ref={ornamentInputRef}
                type="file"
                accept=".png,.svg,.jpg,.jpeg,.webp"
                data-testid="assets-ornament-file"
                style={{ display: 'none' }}
                disabled={uploadDisabled}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) void runUpload(() => handleOrnamentFile(file));
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-craft"
                disabled={uploadDisabled}
                title={engineStartingTip}
                onClick={() => ornamentInputRef.current?.click()}
              >
                {t('assets.uploadAsset')}
              </QButton>
            </div>

            {ornaments.length === 0 ? (
              <span className={styles.optHint}>{t('assets.empty')}</span>
            ) : (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                {ornaments.map((id) => {
                  const { roles, dpiWarning } = describeOrnamentUsage(
                    id,
                    volumeSettings?.layout,
                    artworkDiagnostics,
                    canTypeset,
                  );
                  const isUsed = roles.includes('scene_break');
                  return (
                    <div key={id} className={styles.diagRow}>
                      <div className={localStyles.ornament}>
                        <span className={localStyles.assetLabel}>
                          <AssetThumb category="ornaments" assetId={id} rev={thumbRev} />
                          <code><QFilename name={id} edges={labels.ornaments} focusable={!canRemove && !canTypeset} /></code>
                        </span>
                        {ORNAMENT_USES.map((use) =>
                          'badge' in use && roles.includes(use.role) ? (
                            <QBadge
                              key={use.role}
                              tone="accent"
                              testId={`assets-ornament-${use.badge}-badge-${id}`}
                            >
                              {imageRoleLabel(use.role, t)}
                            </QBadge>
                          ) : null,
                        )}
                        {dpiWarning && <ArtworkDpiBadge diagnostic={dpiWarning} />}
                      </div>
                      <div className={styles.ribbonRow} data-q-tip={id}>
                        {canTypeset && isUsed && sceneBreakBounds && (
                          <QNumberInput
                            ariaLabel={t('assets.ornamentHeightAria')}
                            title={t('assets.ornamentHeightTip')}
                            value={volumeSettings?.layout.scene_break_height_mm ?? sceneBreakBounds.default}
                            min={sceneBreakBounds.min}
                            max={sceneBreakBounds.max}
                            step={1}
                            unit={t('unit.mm')}
                            width={46}
                            testId={`assets-ornament-height-${id}`}
                            onChange={(scene_break_height_mm) =>
                              void updateTypography({ scene_break_height_mm })
                            }
                          />
                        )}
                        {canTypeset && (
                          <QButton
                            variant={isUsed ? 'primary' : 'secondary'}
                            size="xs"
                            icon={isUsed ? <Check size={12} /> : undefined}
                            onClick={() =>
                              void updateTypography({ scene_break_asset: isUsed ? null : id })
                            }
                          >
                            {isUsed ? t('assets.activeInBook') : t('assets.useInBook')}
                          </QButton>
                        )}
                        {canRemove && (
                          <QButton
                            variant="ghost"
                            size="xs"
                            disabled={pendingAssetWrites.ornaments > 0}
                            ariaLabel={t('assets.removeOrnamentAria', { id })}
                            testId={`remove-ornament-${id}`}
                            icon={<Trash2 size={12} />}
                            onClick={() => void requestRemoveAsset('ornaments', [id], id)}
                          />
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          {/* 3. Woodcut Initials (A–Z) */}
          <section className={styles.assetSection}>
            <div>
              <QSectionHeading ruled>{t('assets.initialsSection')}</QSectionHeading>
              <div className={styles.optHint}>{t('assets.initialsHint')}</div>
            </div>
            <div className={localStyles.uploadRow}>
              <QSelect
                label={t('assets.initialLetter')}
                value={initialLetter}
                minWidth={76}
                options={INITIAL_LETTERS.map((ch) => ({ value: ch, label: ch }))}
                onChange={setInitialLetter}
              />
              <input
                ref={initialInputRef}
                type="file"
                accept=".png,.svg,.jpg,.jpeg,.webp"
                data-testid="assets-initial-file"
                style={{ display: 'none' }}
                disabled={uploadDisabled}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) void runUpload(() => handleSingleInitialFile(file));
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-initial"
                disabled={uploadDisabled}
                title={engineStartingTip}
                onClick={() => initialInputRef.current?.click()}
              >
                {t('assets.uploadInitial', { letter: initialLetter })}
              </QButton>

              <input
                ref={bulkInitialsInputRef}
                type="file"
                multiple
                accept=".png,.svg,.jpg,.jpeg,.webp"
                data-testid="assets-initials-bulk-file"
                style={{ display: 'none' }}
                disabled={uploadDisabled}
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    const files = e.target.files;
                    void runUpload(() => handleBulkInitialFiles(files));
                  }
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-bulk-upload-initials"
                disabled={uploadDisabled}
                title={engineStartingTip}
                onClick={() => bulkInitialsInputRef.current?.click()}
              >
                {t('assets.bulkUploadInitials')}
              </QButton>
              {canTypeset && (woodcutActive || initialLetters.size > 0) && (
                <QButton
                  variant={woodcutActive ? 'primary' : 'secondary'}
                  size="sm"
                  icon={woodcutActive ? <Check size={12} /> : undefined}
                  onClick={() => void applyWoodcutDropCaps()}
                >
                  {woodcutActive ? t('assets.woodcutActive') : t('assets.enableWoodcut')}
                </QButton>
              )}
            </div>

            {initials.length === 0 ? (
              <span className={styles.optHint}>{t('assets.empty')}</span>
            ) : (
              <div className={styles.formRow}>
                {initials.map((id) => {
                  const dpiWarning = artworkWarning(artworkDiagnostics, ['drop_cap'], id);
                  return (
                    <div key={id} className={styles.diagRow} style={{ gap: 8 }}>
                      <AssetThumb category="initials" assetId={id} rev={thumbRev} />
                      <QBadge tone="accent">{initialLetters.get(id) ?? '?'}</QBadge>
                      <code className={localStyles.initial}><QFilename name={id} edges={labels.initials} focusable={!canRemove} /></code>
                      {dpiWarning && <ArtworkDpiBadge diagnostic={dpiWarning} />}
                      {canRemove && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          disabled={pendingAssetWrites.initials > 0}
                          ariaLabel={t('assets.removeInitialAria', { id })}
                          title={id}
                          icon={<Trash2 size={12} />}
                          onClick={() => void requestRemoveAsset('initials', [id], id)}
                        />
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )
    : null;

  return (
    <>
      <QDialog
        open={assetsOpen}
        onOpenChange={(open) => setAssetsOpen(open)}
        title={t('assets.title')}
        size="lg"
        testId="assets-dialog"
        dirtyGuard={dirtyGuard}
        footer={({ requestClose }) => (
          <QButton variant="secondary" size="sm" dialogDismiss onClick={requestClose}>
            {t('common.close')}
          </QButton>
        )}
      >
        <QTabs value={tab} onChange={setTab} className={localStyles.tabs}>
          <QTabsList ariaLabel={t('assets.title')} compact>
            <QTabsTab value="assets" testId="library-assets">{t('assets.tabFontsOrnaments')}</QTabsTab>
            <QTabsTab value="dictionaries" testId="library-dictionaries">{t('dict.title')}</QTabsTab>
          </QTabsList>
          <QTabsPanel value="dictionaries">
            {tab === 'dictionaries' && (
              <Suspense fallback={<QPendingSpinner pending variant="inline" label={t('common.loading')} />}>
                <DictionariesTab key={projectGen} />
              </Suspense>
            )}
          </QTabsPanel>
          <QTabsPanel value="assets">{assetLibrary}</QTabsPanel>
        </QTabs>
      </QDialog>

      {/* Asset Removal Confirmation Dialog (in-use unlink or multi-file font family delete) */}
      <QDialog
        open={Boolean(pendingRemoveInUse)}
        onOpenChange={(open) => {
          if (!open && !removingInUseRef.current) setPendingRemoveInUse(null);
        }}
        title={
          pendingRemoveInUse?.removed
            ? t('assets.retryUnlink')
            : pendingRemoveInUse && pendingRemoveInUse.usages.length === 0
              ? t('assets.removeFontFamilyTitle')
              : t('assets.removeInUseTitle')
        }
        size="sm"
        testId="assets-remove-inuse-confirm"
        confirm
        footer={
          pendingRemoveInUse && (
            <>
              <QButton
                variant="secondary"
                size="sm"
                dialogDismiss
                disabled={removingInUse}
                onClick={() => setPendingRemoveInUse(null)}
              >
                {t('common.cancel')}
              </QButton>
              <QButton
                variant="danger"
                size="sm"
                testId="confirm-remove-inuse-asset"
                busy={removingInUse}
                onClick={() => void confirmRemoveInUseAsset()}
              >
                {pendingRemoveInUse.removed
                  ? t('assets.retryUnlink')
                  : pendingRemoveInUse.usages.length > 0
                    ? t('assets.unlinkAndRemove')
                    : t('common.remove')}
              </QButton>
            </>
          )
        }
      >
        {pendingRemoveInUse && removalMessage(pendingRemoveInUse)}
      </QDialog>

      <QuarantinedFontRemoveConfirm
        pending={pendingQuarantinedRemoval}
        testId="assets-quarantined-font-remove-confirm"
        onClose={() => setPendingQuarantinedRemoval(null)}
        removeQuarantinedFont={removeQuarantinedFont}
      />

      {/* Overwrite Confirmation Dialog */}
      <QDialog
        open={Boolean(pendingOverwrite)}
        onOpenChange={(open) => {
          if (!open) setPendingOverwrite(null);
        }}
        title={t('assets.overwriteTitle')}
        size="sm"
        testId="assets-overwrite-confirm"
        bodyLayout="document"
        confirm
        footer={
          pendingOverwrite && (
            <>
              <QButton
                variant="secondary"
                size="sm"
                dialogDismiss
                onClick={() => setPendingOverwrite(null)}
              >
                {t('common.cancel')}
              </QButton>
              {((pendingOverwrite.kind === 'initials' && pendingOverwrite.fresh.length > 0) ||
                (pendingOverwrite.kind === 'fontsBulk' && (pendingOverwrite.remainingZips.length > 0 ||
                  pendingOverwrite.fresh.some((item) => item.existing === undefined)))) && (
                <QButton
                  variant="secondary"
                  size="sm"
                  testId="skip-assets-overwrite"
                  onClick={() => {
                    const target = pendingOverwrite;
                    setPendingOverwrite(null);
                    if (target.kind === 'initials') {
                      void runUpload(() => commitInitialsUpload(target.fresh));
                    } else if (target.kind === 'fontsBulk') {
                      void runUpload(() => commitFontFiles(target.fresh, target.remainingZips));
                    }
                  }}
                >
                  {t('assets.skipExisting')}
                </QButton>
              )}
              <QButton
                variant="primary"
                size="sm"
                testId="confirm-assets-overwrite"
                onClick={() => {
                  const target = pendingOverwrite;
                  setPendingOverwrite(null);
                  void runUpload(() => {
                    if (target.kind === 'fontZip') {
                      return processZipQueue([target.file, ...target.remainingZips], target.file);
                    }
                    if (target.kind === 'fontsBulk') return commitFontFiles(target.files, target.remainingZips);
                    if (target.kind === 'ornament') {
                      return registerOrnament(target.assetId, target.file, true, target.revision);
                    }
                    return commitInitialsUpload(target.items, target.conflicts);
                  });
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
            {pendingOverwrite.kind === 'fontZip'
              ? t('assets.overwriteZip', { file: pendingOverwrite.file.name })
              : pendingOverwrite.kind === 'fontsBulk'
                ? pendingOverwrite.files.length === 1
                  ? t('assets.overwriteSingle', {
                      id: pendingOverwrite.conflicts[0],
                      file: pendingOverwrite.files[0].file.name,
                    })
                  : t('assets.overwriteFontsBulk', { ids: pendingOverwrite.conflicts.join(', ') })
                  : pendingOverwrite.kind === 'ornament'
                    ? t(
                        pendingOverwrite.inBook
                          ? 'assets.overwriteInBook'
                          : 'assets.overwriteSingle',
                        {
                          id: pendingOverwrite.assetId,
                          file: pendingOverwrite.file.name,
                        },
                      )
                    : pendingOverwrite.items.length === 1
                      ? t(
                          pendingOverwrite.inBook
                            ? 'assets.overwriteInBook'
                            : 'assets.overwriteSingle',
                          {
                            id: pendingOverwrite.items[0].assetId,
                            file: pendingOverwrite.items[0].file.name,
                          },
                        )
                      : tp('assets.overwriteBulk', pendingOverwrite.conflicts.length)}
          </p>
        )}
        {pendingOverwrite?.kind === 'initials' && pendingOverwrite.items.length > 1 && (
          <ul className={`${styles.preflightLead} ${localStyles.replacements}`}>
            {pendingOverwrite.conflicts.map(({ letter, file, edges }) => (
              <li key={letter}>
                <QBadge tone="accent">{letter}</QBadge>{' '}
                <QFilename name={file.name} edges={edges} />
              </li>
            ))}
          </ul>
        )}
      </QDialog>
    </>
  );
}
