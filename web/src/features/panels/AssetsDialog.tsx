import { Check, Sparkles, Trash2, Type, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput, QSelect, QSeparator } from '@/ui';

const INITIAL_LETTERS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split('');

function inferLetter(id: string): string | null {
  const match = /(?:^|[-_])([a-zA-Z])$/.exec(id) ?? /^([a-zA-Z])/.exec(id);
  return match ? match[1].toUpperCase() : null;
}

export function AssetsDialog() {
  const { t } = useI18n();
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
    removeLocalAsset,
    updateTypography,
    pushToast,
  } = useStudio();

  const fontInputRef = useRef<HTMLInputElement | null>(null);
  const ornamentInputRef = useRef<HTMLInputElement | null>(null);
  const initialInputRef = useRef<HTMLInputElement | null>(null);
  const [ornamentId, setOrnamentId] = useState('');
  const [initialLetter, setInitialLetter] = useState('A');

  useEffect(() => {
    if (assetsOpen) {
      void refreshAssets();
    }
  }, [assetsOpen, refreshAssets]);

  const isNative = runtime?.mode === 'local_native';
  const canRemove = Boolean(client?.removeLocalAsset);
  const activeOrnament = volumeSettings?.layout.scene_break_asset ?? null;
  const woodcutActive = volumeSettings?.layout.drop_cap.mode === 'woodcut_images';

  const initials = localAssets?.initials ?? [];
  const ornaments = localAssets?.ornaments ?? [];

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
    pushToast('ok', woodcutActive ? 'Disabled woodcut drop caps' : 'Enabled woodcut drop caps');
  };

  return (
    <QDialog
      open={assetsOpen}
      onOpenChange={setAssetsOpen}
      title={t('assets.title')}
      size="lg"
      testId="assets-dialog"
      footer={
        <QButton variant="primary" size="sm" onClick={() => setAssetsOpen(false)}>
          {t('common.close')}
        </QButton>
      }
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
                style={{ display: 'none' }}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) void registerUserFont(file);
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

          {canRemove && (localAssets?.fonts ?? []).length > 0 && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
              {(localAssets?.fonts ?? []).map((f) => (
                <div key={f} className={styles.diagRow}>
                  <span>{f}</span>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<Trash2 size={12} />}
                    ariaLabel={`Remove font ${f}`}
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
              placeholder="e.g. fleuron (optional)"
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
                if (!file) return;
                const cleanId =
                  ornamentId.trim() ||
                  file.name.replace(/\.[^.]+$/, '').replace(/[^a-zA-Z0-9_-]/g, '-');
                if (!cleanId) {
                  pushToast('warn', 'Enter a short name first');
                } else {
                  void registerCraftAsset('ornaments', cleanId, file);
                  setOrnamentId('');
                }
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
                return (
                  <div key={id} className={styles.diagRow}>
                    <code>{id}</code>
                    <div className={styles.ribbonRow}>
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
                          ariaLabel={`Remove ornament ${id}`}
                          icon={<Trash2 size={12} />}
                          onClick={() => void removeLocalAsset('ornaments', id)}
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
                if (!file) return;
                void registerCraftAsset('initials', `init-${initialLetter.toLowerCase()}`, file);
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
          </div>

          {initials.length === 0 ? (
            <span className={styles.optHint}>{t('assets.empty')}</span>
          ) : (
            <div className={styles.formRow}>
              {initials.map((id) => (
                <div key={id} className={styles.diagRow} style={{ gap: 8 }}>
                  <QBadge tone="accent">{inferLetter(id) ?? '?'}</QBadge>
                  <code>{id}</code>
                  {canRemove && (
                    <QButton
                      variant="ghost"
                      size="xs"
                      ariaLabel={`Remove initial ${id}`}
                      icon={<Trash2 size={12} />}
                      onClick={() => void removeLocalAsset('initials', id)}
                    />
                  )}
                </div>
              ))}
            </div>
          )}
        </section>
      </div>
    </QDialog>
  );
}
