import { Check, Sparkles, Trash2, Type, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import type { ImageDiagnostic, ImageRole } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useDirtyGuard } from '@/features/useDirtyGuard';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput, QNumberInput, QSelect, QSeparator } from '@/ui';

const INITIAL_LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('');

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

function ArtworkDpiBadge({
  diagnostic,
  tipKey,
}: {
  diagnostic: ImageDiagnostic;
  tipKey: 'assets.ornamentDpiTip' | 'assets.initialDpiTip';
}) {
  const { t } = useI18n();
  const tip =
    diagnostic.effective_dpi != null
      ? t(tipKey, { dpi: Math.floor(diagnostic.effective_dpi) })
      : t('images.dpiCritical');
  return (
    <span title={tip} data-testid={`assets-dpi-${diagnostic.role}-${diagnostic.asset_id}`}>
      <QBadge tone={diagnostic.severity === 'critical' ? 'danger' : 'warn'}>
        {diagnostic.effective_dpi != null
          ? t('images.dpiValue', { dpi: Math.floor(diagnostic.effective_dpi) })
          : t('images.dpiCritical')}
      </QBadge>
    </span>
  );
}

function inferLetter(id: string): string | null {
  const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
  return match ? match[1].toUpperCase() : null;
}

/**
 * Strict filename-to-letter inference for bulk A–Z initial uploads:
 * matches "A.png", "init-a.svg", "dropcap_B.webp", "C_ornate.png", etc.,
 * without accidentally mapping arbitrary filenames like "fleuron.png" to "F".
 */
function inferBulkInitialLetter(filename: string): string | null {
  const stem = filename.replace(/\.[^.]+$/, '').trim();
  if (!stem) return null;
  const exact = /^([a-zA-Z])$/.exec(stem);
  if (exact) return exact[1].toUpperCase();
  const trailing = /(?:^|[-_\s])([a-zA-Z])$/.exec(stem);
  if (trailing) return trailing[1].toUpperCase();
  const leading = /^([a-zA-Z])[-_\s]/.exec(stem);
  if (leading) return leading[1].toUpperCase();
  return null;
}

interface InitialUploadItem {
  assetId: string;
  letter: string;
  file: File;
}

type PendingOverwrite =
  | { kind: 'font'; file: File; existingName: string }
  | { kind: 'ornament'; assetId: string; file: File }
  | {
      kind: 'initials';
      items: InitialUploadItem[];
      conflicts: InitialUploadItem[];
      fresh: InitialUploadItem[];
    };

interface PendingRemoveInUse {
  category: 'initials' | 'ornaments';
  assetId: string;
  usages: string[];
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
  const { client } = useStudio();
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    if (!client) return;
    let cancelled = false;
    let objectUrl: string | null = null;
    client
      .getAssetBytes(assetId, category)
      .then((bin) => {
        if (cancelled) return;
        const blob = new Blob([bin.bytes as BlobPart], { type: bin.mime });
        objectUrl = URL.createObjectURL(blob);
        setUrl(objectUrl);
      })
      .catch(() => {
        if (!cancelled) setUrl(null);
      });
    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [client, assetId, category, rev]);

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
  const { t, tp } = useI18n();
  const {
    runtime,
    client,
    structure,
    volumeSettings,
    assetsOpen,
    setAssetsOpen,
    localAssets,
    refreshAssets,
    registerUserFont,
    registerCraftAsset,
    registerCraftAssetsBatch,
    removeLocalAsset,
    updateTypography,
    pushToast,
  } = useStudio();

  const fontInputRef = useRef<HTMLInputElement | null>(null);
  const ornamentInputRef = useRef<HTMLInputElement | null>(null);
  const initialInputRef = useRef<HTMLInputElement | null>(null);
  const bulkInitialsInputRef = useRef<HTMLInputElement | null>(null);
  const [ornamentId, setOrnamentId] = useState('');
  const dirtyGuard = useDirtyGuard(ornamentId.trim().length > 0, () => setOrnamentId(''));
  const [initialLetter, setInitialLetter] = useState('A');
  const [thumbRev, setThumbRev] = useState(0);
  const [pendingOverwrite, setPendingOverwrite] = useState<PendingOverwrite | null>(null);
  const [pendingRemoveInUse, setPendingRemoveInUse] = useState<PendingRemoveInUse | null>(null);

  useEffect(() => {
    if (assetsOpen) {
      void refreshAssets();
    }
  }, [assetsOpen, refreshAssets]);

  const isNative = runtime?.mode === 'local_native';
  const canRemove = Boolean(client?.removeLocalAsset);
  const activeOrnament = volumeSettings?.layout.scene_break_asset ?? null;
  const woodcutActive = volumeSettings?.layout.drop_cap.mode === 'woodcut_images';
  const artworkDiagnostics = volumeSettings?.artwork_diagnostics;

  const fonts = localAssets?.fonts ?? [];
  const initials = localAssets?.initials ?? [];
  const ornaments = localAssets?.ornaments ?? [];

  const findAssetUsages = (category: 'initials' | 'ornaments', assetId: string): string[] => {
    const layout = volumeSettings?.layout;
    if (!layout) return [];
    const uses: string[] = [];
    if (category === 'ornaments' && layout.scene_break_asset === assetId) {
      uses.push(t('assets.usageSceneBreak'));
    }
    if (category === 'initials') {
      if (layout.drop_cap.mode === 'woodcut_images') {
        const letters = Object.entries(layout.drop_cap.assets_by_letter)
          .filter(([, id]) => id === assetId)
          .map(([ch]) => ch);
        if (letters.length > 0) {
          uses.push(t('assets.usageWoodcut', { letters: letters.join(', ') }));
        }
      }
      const chOvCount = Object.values(layout.chapter_overrides).filter(
        (ov) => ov.drop_cap_asset === assetId,
      ).length;
      if (chOvCount > 0) {
        uses.push(tp('assets.usageChapterOverride', chOvCount));
      }
    }
    return uses;
  };

  const requestRemoveAsset = (category: 'initials' | 'ornaments', assetId: string) => {
    const usages = findAssetUsages(category, assetId);
    if (usages.length > 0) {
      setPendingRemoveInUse({ category, assetId, usages });
      return;
    }
    void removeLocalAsset(category, assetId);
  };

  const confirmRemoveInUseAsset = async () => {
    const target = pendingRemoveInUse;
    if (!target) return;
    setPendingRemoveInUse(null);
    const layout = volumeSettings?.layout;
    if (layout) {
      const patch: Parameters<typeof updateTypography>[0] = {};
      if (target.category === 'ornaments' && layout.scene_break_asset === target.assetId) {
        patch.scene_break_asset = null;
      }
      if (target.category === 'initials') {
        if (layout.drop_cap.mode === 'woodcut_images') {
          const remaining = Object.fromEntries(
            Object.entries(layout.drop_cap.assets_by_letter).filter(
              ([, id]) => id !== target.assetId,
            ),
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
          if (ov.drop_cap_asset === target.assetId) {
            ovPatch[nid] = { drop_cap_asset: null };
          }
        }
        if (Object.keys(ovPatch).length > 0) {
          patch.chapter_overrides = ovPatch;
        }
      }
      if (Object.keys(patch).length > 0) {
        await updateTypography(patch);
      }
    }
    await removeLocalAsset(target.category, target.assetId);
  };

  const syncActiveWoodcutLetters = async (allInitialIds: string[]) => {
    if (!structure || !woodcutActive || volumeSettings?.layout.drop_cap.mode !== 'woodcut_images') {
      return;
    }
    const byLetter: Record<string, string> = { ...volumeSettings.layout.drop_cap.assets_by_letter };
    for (const id of allInitialIds) {
      const ch = inferLetter(id);
      if (ch) byLetter[ch] = id;
    }
    await updateTypography({
      drop_cap: {
        mode: 'woodcut_images',
        assets_by_letter: byLetter,
        lines: volumeSettings.layout.drop_cap.lines,
        gap_mm: volumeSettings.layout.drop_cap.gap_mm,
      },
    });
  };

  const applyWoodcutDropCaps = async () => {
    const byLetter: Record<string, string> = {};
    for (const id of initials) {
      const ch = inferLetter(id);
      if (ch) byLetter[ch] = id;
    }
    if (Object.keys(byLetter).length === 0) return;
    await updateTypography({
      drop_cap: woodcutActive
        ? { mode: 'none' }
        : { mode: 'woodcut_images', assets_by_letter: byLetter, lines: 3, gap_mm: 2.0 },
    });
    pushToast('ok', woodcutActive ? t('assets.woodcutDisabled') : t('assets.woodcutEnabled'));
  };

  const commitInitialsUpload = async (items: InitialUploadItem[], overwrite: boolean) => {
    if (items.length === 0) return;
    if (items.length === 1) {
      await registerCraftAsset('initials', items[0].assetId, items[0].file, overwrite);
      await syncActiveWoodcutLetters([...initials, items[0].assetId]);
    } else {
      const registered = await registerCraftAssetsBatch(
        'initials',
        items.map((x) => ({ assetId: x.assetId, file: x.file })),
        overwrite,
      );
      if (registered.length > 0) {
        await syncActiveWoodcutLetters([...initials, ...registered]);
      }
    }
    setThumbRev((n) => n + 1);
  };

  const handleFontFile = (file: File) => {
    const existing = fonts.find((f) => f.toLowerCase() === file.name.toLowerCase());
    if (existing) {
      setPendingOverwrite({ kind: 'font', file, existingName: existing });
      return;
    }
    void registerUserFont(file, false);
  };

  const handleOrnamentFile = (file: File) => {
    const cleanId =
      ornamentId.trim() ||
      file.name.replace(/\.[^.]+$/, '').replace(/[^a-zA-Z0-9_-]/g, '-');
    if (!cleanId) {
      pushToast('warn', t('assets.nameRequired'));
      return;
    }
    if (ornaments.includes(cleanId)) {
      setPendingOverwrite({ kind: 'ornament', assetId: cleanId, file });
      return;
    }
    void registerCraftAsset('ornaments', cleanId, file, false).then(() =>
      setThumbRev((n) => n + 1),
    );
    setOrnamentId('');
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

  const handleBulkInitialFiles = (fileList: FileList) => {
    const files = Array.from(fileList);
    if (files.length === 0) return;

    const seenLetters = new Set<string>();
    const items: InitialUploadItem[] = [];
    const unrecognized: string[] = [];
    const duplicateInBatch: string[] = [];

    for (const file of files) {
      const letter = inferBulkInitialLetter(file.name);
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
        onOpenChange={setAssetsOpen}
        title={t('assets.title')}
        size="lg"
        testId="assets-dialog"
        dirtyGuard={dirtyGuard}
        footer={({ requestClose }) => (
          <QButton variant="primary" size="sm" onClick={requestClose}>
            {t('common.close')}
          </QButton>
        )}
      >
        <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
          <div className={styles.assetNote}>
            {isNative ? t('assets.nativeNote') : t('assets.browserNote')}
          </div>

          {/* 1. Book Fonts */}
          <section className={styles.assetSection}>
            <div className={styles.blockCardHeader}>
              <div>
                <strong className={styles.ribbonRow}>
                  <Type size={15} /> {t('assets.fontsSection')}
                </strong>
                <span className={styles.optHint}>{t('assets.fontsHint')}</span>
              </div>
              <div>
                <input
                  ref={fontInputRef}
                  type="file"
                  accept=".ttf,.otf,.ttc"
                  data-testid="assets-font-file"
                  style={{ display: 'none' }}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    if (file) handleFontFile(file);
                    e.target.value = '';
                  }}
                />
                <QButton
                  variant="secondary"
                  size="xs"
                  icon={<Upload size={13} />}
                  testId="assets-upload-font"
                  onClick={() => fontInputRef.current?.click()}
                >
                  {t('assets.uploadFont')}
                </QButton>
              </div>
            </div>

            <div className={styles.formRow}>
              {(localAssets?.loaded_font_families ?? []).map((fam) => (
                <QBadge key={fam} tone="accent">
                  {fam}
                </QBadge>
              ))}
            </div>

            {canRemove && fonts.length > 0 && (
              <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                {fonts.map((f) => (
                  <div key={f} className={styles.diagRow}>
                    <span>{f}</span>
                    <QButton
                      variant="ghost"
                      size="xs"
                      icon={<Trash2 size={12} />}
                      ariaLabel={t('assets.removeFontAria', { name: f })}
                      onClick={() => void removeLocalAsset('fonts', f)}
                    >
                      {t('common.remove')}
                    </QButton>
                  </div>
                ))}
              </div>
            )}
          </section>

          <QSeparator />

          {/* 2. Scene-Break Ornaments */}
          <section className={styles.assetSection}>
            <div className={styles.blockCardHeader}>
              <div>
                <strong className={styles.ribbonRow}>
                  <Sparkles size={15} /> {t('assets.ornamentsSection')}
                </strong>
                <span className={styles.optHint}>{t('assets.ornamentsHint')}</span>
              </div>
            </div>

            <div className={styles.formRow} style={{ alignItems: 'flex-end' }}>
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
                  const isUsed = activeOrnament === id;
                  const dpiWarning = isUsed
                    ? artworkWarning(artworkDiagnostics, 'scene_break', id)
                    : null;
                  return (
                    <div key={id} className={styles.diagRow}>
                      <div className={styles.ribbonRow}>
                        <AssetThumb category="ornaments" assetId={id} rev={thumbRev} />
                        <code>{id}</code>
                        {dpiWarning && (
                          <ArtworkDpiBadge
                            diagnostic={dpiWarning}
                            tipKey="assets.ornamentDpiTip"
                          />
                        )}
                      </div>
                      <div className={styles.ribbonRow}>
                        {structure && isUsed && (
                          <QNumberInput
                            ariaLabel={t('assets.ornamentHeightAria')}
                            title={t('assets.ornamentHeightTip')}
                            value={volumeSettings?.layout.scene_break_height_mm ?? 10}
                            min={4}
                            max={35}
                            step={1}
                            unit="mm"
                            width={46}
                            testId={`assets-ornament-height-${id}`}
                            onChange={(scene_break_height_mm) =>
                              void updateTypography({ scene_break_height_mm })
                            }
                          />
                        )}
                        {structure && (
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
                            ariaLabel={t('assets.removeOrnamentAria', { id })}
                            icon={<Trash2 size={12} />}
                            onClick={() => requestRemoveAsset('ornaments', id)}
                          />
                        )}
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </section>

          <QSeparator />

          {/* 3. Woodcut Initials (A–Z) */}
          <section className={styles.assetSection}>
            <div className={styles.blockCardHeader}>
              <div>
                <strong className={styles.ribbonRow}>
                  <Sparkles size={15} /> {t('assets.initialsSection')}
                </strong>
                <span className={styles.optHint}>{t('assets.initialsHint')}</span>
              </div>
              {structure && initials.length > 0 && (
                <QButton
                  variant={woodcutActive ? 'primary' : 'secondary'}
                  size="xs"
                  icon={woodcutActive ? <Check size={12} /> : undefined}
                  onClick={() => void applyWoodcutDropCaps()}
                >
                  {woodcutActive ? t('assets.woodcutActive') : t('assets.enableWoodcut')}
                </QButton>
              )}
            </div>

            <div className={styles.formRow} style={{ alignItems: 'flex-end' }}>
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
                onChange={(e) => {
                  if (e.target.files && e.target.files.length > 0) {
                    handleBulkInitialFiles(e.target.files);
                  }
                  e.target.value = '';
                }}
              />
              <QButton
                variant="secondary"
                size="sm"
                icon={<Upload size={13} />}
                testId="assets-bulk-upload-initials"
                onClick={() => bulkInitialsInputRef.current?.click()}
              >
                {t('assets.bulkUploadInitials')}
              </QButton>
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
                      <QBadge tone="accent">{inferLetter(id) ?? '?'}</QBadge>
                      <code>{id}</code>
                      {dpiWarning && (
                        <ArtworkDpiBadge diagnostic={dpiWarning} tipKey="assets.initialDpiTip" />
                      )}
                      {canRemove && (
                        <QButton
                          variant="ghost"
                          size="xs"
                          ariaLabel={t('assets.removeInitialAria', { id })}
                          icon={<Trash2 size={12} />}
                          onClick={() => requestRemoveAsset('initials', id)}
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

      {/* In-Use Asset Removal Confirmation Dialog */}
      <QDialog
        open={Boolean(pendingRemoveInUse)}
        onOpenChange={(open) => {
          if (!open) setPendingRemoveInUse(null);
        }}
        title={t('assets.removeInUseTitle')}
        size="sm"
        testId="assets-remove-inuse-confirm"
        footer={
          pendingRemoveInUse && (
            <>
              <QButton variant="secondary" size="sm" onClick={() => setPendingRemoveInUse(null)}>
                {t('common.cancel')}
              </QButton>
              <QButton
                variant="danger"
                size="sm"
                testId="confirm-remove-inuse-asset"
                onClick={() => void confirmRemoveInUseAsset()}
              >
                {t('assets.unlinkAndRemove')}
              </QButton>
            </>
          )
        }
      >
        {pendingRemoveInUse && (
          <p className={styles.preflightLead}>
            {t('assets.removeInUseBody', {
              id: pendingRemoveInUse.assetId,
              usages: pendingRemoveInUse.usages.join(', '),
            })}
          </p>
        )}
      </QDialog>

      {/* Overwrite Confirmation Dialog */}
      <QDialog
        open={Boolean(pendingOverwrite)}
        onOpenChange={(open) => {
          if (!open) setPendingOverwrite(null);
        }}
        title={t('assets.overwriteTitle')}
        size="sm"
        testId="assets-overwrite-confirm"
        footer={
          pendingOverwrite && (
            <>
              <QButton variant="secondary" size="sm" onClick={() => setPendingOverwrite(null)}>
                {t('common.cancel')}
              </QButton>
              {pendingOverwrite.kind === 'initials' && pendingOverwrite.fresh.length > 0 && (
                <QButton
                  variant="secondary"
                  size="sm"
                  testId="skip-assets-overwrite"
                  onClick={() => {
                    const fresh = pendingOverwrite.fresh;
                    setPendingOverwrite(null);
                    void commitInitialsUpload(fresh, false);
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
                    void registerUserFont(target.file, true);
                  } else if (target.kind === 'ornament') {
                    void registerCraftAsset('ornaments', target.assetId, target.file, true).then(
                      () => setThumbRev((n) => n + 1),
                    );
                    setOrnamentId('');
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
              : pendingOverwrite.kind === 'ornament'
                ? t('assets.overwriteSingle', {
                    id: pendingOverwrite.assetId,
                    file: pendingOverwrite.file.name,
                  })
                : pendingOverwrite.items.length === 1
                  ? t('assets.overwriteSingle', {
                      id: pendingOverwrite.items[0].assetId,
                      file: pendingOverwrite.items[0].file.name,
                    })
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
