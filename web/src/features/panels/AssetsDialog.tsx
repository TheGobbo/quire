import { Check, ExternalLink, Trash2, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import {
  DEFAULT_FONT_FAMILY,
  fontFileFamily,
  removesLastFontFace,
  summarizeRegisteredFamilies,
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
import { useI18n } from '@/i18n';
import { useAssetObjectUrl } from '@/features/useAssetObjectUrl';
import { useDirtyGuard, useDirtyState } from '@/features/useDirtyGuard';
import { type StudioState, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput, QNumberInput, QSectionHeading, QSelect } from '@/ui';
import localStyles from './AssetsDialog.module.css';
import {
  canRemoveQuarantinedFont,
  libraryFontsOutsideQuarantine,
  type PendingQuarantinedRemoval,
  quarantinedFontLabel,
  QuarantinedFontRemoveConfirm,
} from './FontQuarantine';
import { woodcutAlphabet } from './assetNames';
import { activeMissingGlyphWarning, dpiSeverityLabel, imageWarningHint } from './inspectorWarnings';

const INITIAL_LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('');
const MAX_ASSET_ID_BYTES = 80;
const UTF8_ENCODER = new TextEncoder();

function isWindowsReservedSegment(segment: string): boolean {
  const base = (segment.split('.')[0] ?? '').replace(/ +$/g, '');
  if (/^(?:con|prn|aux|nul|conin\$|conout\$)$/i.test(base)) return true;
  return /^(?:com|lpt)[0-9\u00B9\u00B2\u00B3]$/i.test(base);
}

function truncateUtf8Bytes(text: string, maxBytes: number): string {
  if (UTF8_ENCODER.encode(text).byteLength <= maxBytes) return text;
  let out = '';
  let used = 0;
  for (const ch of text) {
    const len = UTF8_ENCODER.encode(ch).byteLength;
    if (used + len > maxBytes) break;
    out += ch;
    used += len;
  }
  return out;
}

/** Case-folded NFC lookup key matching core `normalized_asset_key`. */
export function fontAssetLookupKey(name: string): string {
  return name.normalize('NFC').toLowerCase().normalize('NFC');
}

/**
 * Normalizes a font upload filename in NFC while preserving Unicode letters and digits,
 * matching core `sanitize_font_filename` so pre-upload conflict checks never false-miss or collide.
 */
export function normalizeFontUploadFilename(raw: string): string {
  const base = raw.split(/[/\\]/).pop() || 'file.bin';
  const nfc = base.normalize('NFC');
  let cleaned = Array.from(nfc, (ch) => (/[\p{L}\p{N}._-]/u.test(ch) ? ch : '_')).join('');
  while (cleaned.includes('..')) {
    cleaned = cleaned.replace(/\.\./g, '.');
  }
  const trimmed = cleaned.replace(/^\.+|\.+$/g, '');
  if (!trimmed) return 'file.bin';
  const safe = isWindowsReservedSegment(trimmed) ? `file_${trimmed}` : trimmed;
  if (UTF8_ENCODER.encode(safe).byteLength <= MAX_ASSET_ID_BYTES) return safe;
  const dot = safe.lastIndexOf('.');
  if (dot > 0) {
    const stem = safe.slice(0, dot);
    const ext = safe.slice(dot + 1);
    const extBytes = UTF8_ENCODER.encode(ext).byteLength;
    if (extBytes > 0 && extBytes <= 16) {
      const maxStem = Math.max(1, MAX_ASSET_ID_BYTES - (extBytes + 1));
      const shortStem = truncateUtf8Bytes(stem, maxStem).replace(/\.+$/g, '');
      return `${shortStem || 'file'}.${ext}`;
    }
  }
  return truncateUtf8Bytes(safe, MAX_ASSET_ID_BYTES) || 'file.bin';
}

/** Validates a craft asset ID (ornament/initial/page) before calling the engine. */
export function isValidCraftAssetId(assetId: string): boolean {
  if (!assetId || assetId.trim() !== assetId) return false;
  if (UTF8_ENCODER.encode(assetId).byteLength > MAX_ASSET_ID_BYTES) return false;
  if (assetId.startsWith('-') || assetId.includes('.')) return false;
  if (/[<>"/\\|?*:]/.test(assetId)) return false;
  if (Array.from(assetId).some((ch) => { const cp = ch.codePointAt(0) ?? 0; return cp <= 0x1f || cp === 0x7f; })) {
    return false;
  }
  return !isWindowsReservedSegment(assetId);
}

/**
 * Derives a valid ASCII craft ornament ID from a filename (stripping combining marks on NFD
 * decomposition) and falling back to a unique `ornament` stem when no ASCII alphanumeric stem
 * remains.
 */
export function deriveOrnamentId(filename: string, existingIds: readonly string[] = []): string {
  const base = filename.split(/[/\\]/).pop() ?? filename;
  const stem = base.replace(/\.[^.]+$/, '');
  const folded = stem.normalize('NFD').replace(/\p{Mn}/gu, '');
  const clean = folded
    .replace(/[^a-zA-Z0-9_-]+/g, '-')
    .replace(/^[-_]+|[-_]+$/g, '')
    .slice(0, MAX_ASSET_ID_BYTES)
    .replace(/[-_]+$/g, '');
  if (clean && /^[a-zA-Z0-9]/.test(clean) && !isWindowsReservedSegment(clean)) {
    return clean;
  }
  const existingKeys = new Set(existingIds.map((id) => fontAssetLookupKey(id)));
  if (!existingKeys.has('ornament')) return 'ornament';
  let seq = 2;
  while (existingKeys.has(`ornament-${seq}`)) seq += 1;
  return `ornament-${seq}`;
}

/** The lowest-DPI warning for an asset in one artwork role, or `null` when it prints fine. */
function artworkWarning(
  diagnostics: ImageDiagnostic[] | null | undefined,
  role: ImageRole,
  assetId: string,
): ImageDiagnostic | null {
  let worst: ImageDiagnostic | null = null;
  for (const d of diagnostics ?? []) {
    if (d.role !== role || d.asset_id !== assetId || d.severity === 'ok') continue;
    if (!worst || (d.effective_dpi ?? 0) < (worst.effective_dpi ?? 0)) worst = d;
  }
  return worst;
}

export interface OrnamentRowUsage {
  isUsedSceneBreak: boolean;
  isUsedHeading: boolean;
  showHeadingBadge: boolean;
  dpiWarning: ImageDiagnostic | null;
}

/** Summarizes how an ornament library asset is used in the active volume layout. */
export function describeOrnamentUsage(
  id: string,
  layout: Pick<LayoutSpec, 'scene_break_asset' | 'chapter_heading_ornament_asset'> | null | undefined,
  artworkDiagnostics: ImageDiagnostic[] | null | undefined,
  canTypeset: boolean,
): OrnamentRowUsage {
  const isUsedSceneBreak = Boolean(canTypeset && layout?.scene_break_asset === id);
  const isUsedHeading = Boolean(canTypeset && layout?.chapter_heading_ornament_asset === id);
  const sceneBreakDpi = isUsedSceneBreak
    ? artworkWarning(artworkDiagnostics, 'scene_break', id)
    : null;
  const headingDpi = isUsedHeading
    ? artworkWarning(artworkDiagnostics, 'chapter_heading_ornament', id)
    : null;
  const dpiWarning =
    sceneBreakDpi && headingDpi
      ? (headingDpi.effective_dpi ?? 0) < (sceneBreakDpi.effective_dpi ?? 0)
        ? headingDpi
        : sceneBreakDpi
      : (sceneBreakDpi ?? headingDpi);
  return {
    isUsedSceneBreak,
    isUsedHeading,
    showHeadingBadge: isUsedHeading,
    dpiWarning,
  };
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

function isZipFilename(name: string): boolean {
  return name.toLowerCase().endsWith('.zip');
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
}

type PendingOverwrite =
  | { kind: 'font'; file: File; existingName: string }
  | { kind: 'fontZip'; file: File; remainingZips: File[] }
  | {
      kind: 'fontsBulk';
      files: File[];
      conflicts: File[];
      fresh: File[];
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
    if (layout.scene_break_asset && assetIds.includes(layout.scene_break_asset)) {
      patch.scene_break_asset = null;
    }
    if (
      layout.chapter_heading_ornament_asset &&
      assetIds.includes(layout.chapter_heading_ornament_asset)
    ) {
      patch.chapter_heading_ornament_asset = null;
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
  const samples = missingSamples?.kind === 'missing_glyphs' ? missingSamples.samples : null;
  const fontInputRef = useRef<HTMLInputElement | null>(null);
  const ornamentInputRef = useRef<HTMLInputElement | null>(null);
  const initialInputRef = useRef<HTMLInputElement | null>(null);
  const bulkInitialsInputRef = useRef<HTMLInputElement | null>(null);
  const assetsOpenRef = useRef(assetsOpen);
  const projectGenRef = useRef(projectGen);
  useEffect(() => {
    assetsOpenRef.current = assetsOpen;
    projectGenRef.current = projectGen;
  }, [assetsOpen, projectGen]);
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
  const [pendingOverwrite, queueOverwrite] = useState<
    (PendingOverwrite & { libraryRevision?: string }) | null
  >(null);
  // An automatic library refresh must not approve a file that changed under the prompt.
  const libraryRevision = pendingOverwrite ? pendingOverwrite.libraryRevision : localAssets?.library_revision;
  const setPendingOverwrite = (target: PendingOverwrite | null) =>
    queueOverwrite(target && { ...target, libraryRevision });
  const [pendingRemoval, setPendingRemoveInUse] = useState<PendingRemoveConfirm | null>(null);
  const pendingRemoveInUse = pendingRemoval?.modal === assetsModal ? pendingRemoval : null;
  const [removingInUse, setRemovingInUse] = useState(false);
  const [pendingQuarantinedRemoval, setPendingQuarantinedRemoval] =
    useState<PendingQuarantinedRemoval | null>(null);
  const removingInUseRef = useRef(false);

  useEffect(() => {
    if (assetsOpen) {
      void refreshAssets();
    }
  }, [assetsOpen, refreshAssets]);

  const isNative = runtime?.mode === 'local_native';
  const canRemove = Boolean(client?.removeLocalAsset);
  // An upload needs the engine; before it has started, the controls wait instead of dropping the file.
  const engineReady = client != null;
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
      if (layout.scene_break_asset && assetIds.includes(layout.scene_break_asset)) {
        uses.push(t('assets.usageSceneBreak'));
      }
      if (
        layout.chapter_heading_ornament_asset &&
        assetIds.includes(layout.chapter_heading_ornament_asset)
      ) {
        uses.push(t('assets.usageHeadingOrnament'));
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
    const lead = (text: string) => <p className={styles.preflightLead} style={{ overflowWrap: 'anywhere' }}>{text}</p>;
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
      projectGenRef.current !== projectGen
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

  const commitInitialsUpload = async (items: InitialUploadItem[], overwrite: boolean) => {
    if (items.length === 0) return;
    if (items.length === 1) {
      const ok = await registerCraftAsset('initials', items[0].assetId, items[0].file, overwrite, {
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
        items.map((x) => ({ assetId: x.assetId, file: x.file })),
        overwrite,
        {
          libraryRevision,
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

  const processZipQueue = async (zips: File[], overwriteFirst = false) => {
    for (let i = 0; i < zips.length; i += 1) {
      const file = zips[i];
      const overwrite = i === 0 ? overwriteFirst : false;
      const outcome = await registerUserFont(file, overwrite, { libraryRevision });
      if (outcome?.status === 'conflict') {
        setPendingOverwrite({
          kind: 'fontZip',
          file,
          remainingZips: zips.slice(i + 1),
        });
        return;
      }
    }
  };

  const commitFontFiles = async (
    files: File[],
    overwrite: boolean,
    remainingZips: File[] = [],
  ) => {
    if (files.length === 1) {
      const file = files[0];
      const outcome = await registerUserFont(file, overwrite, { libraryRevision });
      if (outcome?.status === 'conflict') {
        setPendingOverwrite(
          isZipFilename(file.name)
            ? { kind: 'fontZip', file, remainingZips }
            : { kind: 'font', file, existingName: file.name },
        );
        return;
      }
    } else if (files.length > 1) {
      const prevFamilies = new Set(localAssets?.loaded_font_families ?? []);
      const uploadedNames: string[] = [];
      const conflicted: File[] = [];
      let lastFamilies: string[] = [];
      for (const file of files) {
        const outcome = await registerUserFont(file, overwrite, { silent: true, libraryRevision });
        if (outcome?.status === 'ok') {
          uploadedNames.push(...outcome.result.filenames);
          lastFamilies = outcome.result.families;
        } else if (outcome?.status === 'conflict') {
          conflicted.push(file);
        }
      }
      if (uploadedNames.length === 1) {
        pushToast(
          'ok',
          t(overwrite ? 'toast.fontReplaced' : 'toast.fontAdded', { name: uploadedNames[0] }),
        );
      } else if (uploadedNames.length > 1) {
        const families = summarizeRegisteredFamilies(
          prevFamilies,
          lastFamilies,
          uploadedNames,
          uploadedNames.slice(0, 2).join(', '),
        );
        pushToast(
          'ok',
          tp(overwrite ? 'toast.fontsReplaced' : 'toast.fontsAdded', uploadedNames.length, {
            count: uploadedNames.length,
            families,
          }),
        );
      }
      if (conflicted.length > 0) {
        setPendingOverwrite({
          kind: 'fontsBulk',
          files: conflicted,
          conflicts: conflicted,
          fresh: [],
          remainingZips,
        });
        return;
      }
    }
    if (remainingZips.length > 0) {
      await processZipQueue(remainingZips, false);
    }
  };

  const handleFontFiles = async (fileList: FileList) => {
    const files = Array.from(fileList);
    if (files.length === 0) return;

    const existingByKey = new Map<string, string>();
    for (const stored of fonts) {
      const key = fontAssetLookupKey(stored);
      if (!existingByKey.has(key)) existingByKey.set(key, stored);
    }

    const resolveFontName = async (file: File): Promise<string> =>
      (await normalizeFontFilename(file)) ?? normalizeFontUploadFilename(file.name);

    if (files.length === 1) {
      const file = files[0];
      if (isZipFilename(file.name)) {
        await processZipQueue([file], false);
        return;
      }
      const normalizedName = await resolveFontName(file);
      const existing = existingByKey.get(fontAssetLookupKey(normalizedName));
      if (existing) {
        setPendingOverwrite({ kind: 'font', file, existingName: existing });
        return;
      }
      const outcome = await registerUserFont(file, false, { libraryRevision });
      if (outcome?.status === 'conflict') {
        setPendingOverwrite({ kind: 'font', file, existingName: normalizedName });
      }
      return;
    }

    const zipFiles: File[] = [];
    const fontFiles: File[] = [];
    const normalizedByFile = new Map<File, string>();
    const seenNames = new Set<string>();
    for (const file of files) {
      if (isZipFilename(file.name)) {
        zipFiles.push(file);
        continue;
      }
      const normalized = await resolveFontName(file);
      const key = fontAssetLookupKey(normalized);
      if (seenNames.has(key)) continue;
      seenNames.add(key);
      normalizedByFile.set(file, normalized);
      fontFiles.push(file);
    }

    if (fontFiles.length === 0) {
      await processZipQueue(zipFiles, false);
      return;
    }

    const conflicts = fontFiles.filter((f) =>
      existingByKey.has(fontAssetLookupKey(normalizedByFile.get(f) ?? f.name)),
    );
    const fresh = fontFiles.filter(
      (f) => !existingByKey.has(fontAssetLookupKey(normalizedByFile.get(f) ?? f.name)),
    );

    if (conflicts.length > 0) {
      setPendingOverwrite({
        kind: 'fontsBulk',
        files: fontFiles,
        conflicts,
        fresh,
        remainingZips: zipFiles,
      });
      return;
    }
    await commitFontFiles(fontFiles, false, zipFiles);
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

  const handleOrnamentFile = (file: File) => {
    const manualId = ornamentId.trim();
    if (manualId && !isValidCraftAssetId(manualId)) {
      pushToast('warn', t('assets.invalidOrnamentId'));
      return;
    }
    const cleanId = manualId || deriveOrnamentId(file.name, ornaments);
    if (!cleanId) {
      pushToast('warn', t('assets.nameRequired'));
      return;
    }
    const existingOrnament = ornaments.find(
      (o) => fontAssetLookupKey(o) === fontAssetLookupKey(cleanId),
    );
    if (existingOrnament) {
      setPendingOverwrite({
        kind: 'ornament', assetId: existingOrnament, file, revision: ornamentRevision.current,
      });
      return;
    }
    void registerOrnament(cleanId, file, false);
  };

  const handleSingleInitialFile = (file: File) => {
    const assetId = `init-${initialLetter.toLowerCase()}`;
    const item: InitialUploadItem = { assetId, letter: initialLetter, file };
    if (initials.includes(assetId)) {
      setPendingOverwrite({ kind: 'initials', items: [item], conflicts: [item], fresh: [] });
      return;
    }
    void commitInitialsUpload([item], false);
  };

  const handleBulkInitialFiles = async (fileList: FileList) => {
    const files = Array.from(fileList);
    if (!client || files.length === 0) return;
    let letters: Map<string, string>;
    try {
      const result = await client.identifyInitials(files.map((file) => file.name));
      letters = new Map(Object.entries(result));
    } catch (err) {
      if (assetsOpenRef.current && projectGenRef.current === projectGen) {
        pushToast('danger', humanizeError(err, t).message);
      }
      return;
    }
    if (!assetsOpenRef.current || projectGenRef.current !== projectGen) return;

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
      items.push({ assetId: `init-${letter.toLowerCase()}`, letter, file });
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
    void commitInitialsUpload(items, false);
  };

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
                disabled={!engineReady}
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    void handleFontFiles(e.target.files);
                  }
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-font"
                disabled={!engineReady}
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
                      <span>
                        {label}{' '}
                        <QBadge tone="warn">{t('fontQuarantine.badge')}</QBadge>
                      </span>
                      <div className={styles.ribbonRow}>
                        <QButton
                          variant="secondary"
                          size="xs"
                          disabled={fontBusy}
                          ariaLabel={t('fontQuarantine.reenableAria', { name: label })}
                          title={t('fontQuarantine.reenableTip')}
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
                  return (
                    <div key={family} className={styles.diagRow} data-testid={`assets-font-${family}`}>
                      <span data-q-tip={fileList}>
                        {family}{' '}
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
                disabled={!engineReady}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) handleOrnamentFile(file);
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-craft"
                disabled={!engineReady}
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
                  const {
                    isUsedSceneBreak: isUsed,
                    showHeadingBadge,
                    dpiWarning,
                  } = describeOrnamentUsage(id, volumeSettings?.layout, artworkDiagnostics, canTypeset);
                  return (
                    <div key={id} className={styles.diagRow}>
                      <div className={styles.ribbonRow} style={{ flexWrap: 'wrap' }}>
                        <AssetThumb category="ornaments" assetId={id} rev={thumbRev} />
                        <code>{id}</code>
                        {showHeadingBadge && (
                          <QBadge tone="accent" testId={`assets-ornament-heading-badge-${id}`}>
                            {t('images.roleChapterHeadingOrnament')}
                          </QBadge>
                        )}
                        {dpiWarning && <ArtworkDpiBadge diagnostic={dpiWarning} />}
                      </div>
                      <div className={styles.ribbonRow}>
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
                disabled={!engineReady}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) handleSingleInitialFile(file);
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-upload-initial"
                disabled={!engineReady}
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
                disabled={!engineReady}
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    void handleBulkInitialFiles(e.target.files);
                  }
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-bulk-upload-initials"
                disabled={!engineReady}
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
                  const dpiWarning = artworkWarning(artworkDiagnostics, 'drop_cap', id);
                  return (
                    <div key={id} className={styles.diagRow} style={{ gap: 8 }}>
                      <AssetThumb category="initials" assetId={id} rev={thumbRev} />
                      <QBadge tone="accent">{initialLetters.get(id) ?? '?'}</QBadge>
                      <code>{id}</code>
                      {dpiWarning && <ArtworkDpiBadge diagnostic={dpiWarning} />}
                      {canRemove && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          disabled={pendingAssetWrites.initials > 0}
                          ariaLabel={t('assets.removeInitialAria', { id })}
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
                (pendingOverwrite.kind === 'fontsBulk' && pendingOverwrite.fresh.length > 0)) && (
                <QButton
                  variant="secondary"
                  size="sm"
                  testId="skip-assets-overwrite"
                  onClick={() => {
                    const target = pendingOverwrite;
                    setPendingOverwrite(null);
                    if (target.kind === 'initials') {
                      void commitInitialsUpload(target.fresh, false);
                    } else if (target.kind === 'fontsBulk') {
                      void commitFontFiles(target.fresh, false, target.remainingZips);
                    }
                  }}
                >
                  {t('assets.skipExisting', { count: pendingOverwrite.fresh.length })}
                </QButton>
              )}
              <QButton
                variant="primary"
                size="sm"
                testId="confirm-assets-overwrite"
                onClick={() => {
                  const target = pendingOverwrite;
                  setPendingOverwrite(null);
                  if (target.kind === 'font') {
                    void registerUserFont(target.file, true, { libraryRevision });
                  } else if (target.kind === 'fontZip') {
                    void processZipQueue([target.file, ...target.remainingZips], true);
                  } else if (target.kind === 'fontsBulk') {
                    void commitFontFiles(target.files, true, target.remainingZips);
                  } else if (target.kind === 'ornament') {
                    void registerOrnament(target.assetId, target.file, true, target.revision);
                  } else {
                    void commitInitialsUpload(target.items, true);
                  }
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
            {pendingOverwrite.kind === 'font'
              ? t('assets.overwriteSingle', {
                  id: pendingOverwrite.existingName,
                  file: pendingOverwrite.file.name,
                })
              : pendingOverwrite.kind === 'fontZip'
                ? t('assets.overwriteZip', { file: pendingOverwrite.file.name })
                : pendingOverwrite.kind === 'fontsBulk'
                  ? pendingOverwrite.files.length === 1
                    ? t('assets.overwriteSingle', {
                        id: pendingOverwrite.conflicts[0].name,
                        file: pendingOverwrite.files[0].name,
                      })
                    : t('assets.overwriteFontsBulk', {
                        count: pendingOverwrite.conflicts.length,
                        ids:
                          pendingOverwrite.conflicts.length > 3
                            ? `${pendingOverwrite.conflicts
                                .slice(0, 3)
                                .map((f) => f.name)
                                .join(', ')}…`
                            : pendingOverwrite.conflicts.map((f) => f.name).join(', '),
                      })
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
                      : t('assets.overwriteBulk', {
                          count: pendingOverwrite.conflicts.length,
                          ids: pendingOverwrite.conflicts.map((c) => c.letter).join(', '),
                        })}
          </p>
        )}
      </QDialog>
    </>
  );
}
