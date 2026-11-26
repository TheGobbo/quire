import { Sparkles, Trash2, Type, Upload } from '@/ui/icons';
import { useEffect, useRef, useState } from 'react';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput, QSelect } from '@/ui';

export function AssetsDialog() {
  const { t } = useI18n();
  const {
    runtime,
    client,
    assetsOpen,
    setAssetsOpen,
    localAssets,
    refreshAssets,
    registerUserFont,
    registerCraftAsset,
    removeLocalAsset,
    pushToast,
  } = useStudio();

  const fontInputRef = useRef<HTMLInputElement | null>(null);
  const craftInputRef = useRef<HTMLInputElement | null>(null);
  const [craftCategory, setCraftCategory] = useState<'initials' | 'ornaments'>('ornaments');
  const [craftId, setCraftId] = useState('');

  useEffect(() => {
    if (assetsOpen) {
      void refreshAssets();
    }
  }, [assetsOpen, refreshAssets]);

  const isNative = runtime?.mode === 'local_native';
  const canRemove = Boolean(client?.removeLocalAsset);

  return (
    <QDialog
      open={assetsOpen}
      onOpenChange={setAssetsOpen}
      title={t('assets.title')}
      wide
      testId="assets-dialog"
      footer={
        <QButton variant="primary" size="sm" onClick={() => setAssetsOpen(false)}>
          {t('common.close')}
        </QButton>
      }
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 16 }}>
        <div className={styles.banner}>
          <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
            {isNative ? t('assets.nativeNote') : t('assets.browserNote')}
          </span>
        </div>

        {/* Fonts Section */}
        <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <div className={styles.blockCardHeader}>
            <strong className={styles.ribbonRow}>
              <Type size={15} /> {t('assets.fontsSection')}
            </strong>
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

        {/* Initials & Ornaments Upload */}
        <section style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <strong className={styles.ribbonRow}>
            <Sparkles size={15} /> {t('assets.initialsSection')} &amp; {t('assets.ornamentsSection')}
          </strong>

          <div className={styles.formRow}>
            <QSelect
              label="Category"
              value={craftCategory}
              options={[
                { value: 'ornaments', label: t('assets.ornamentsSection') },
                { value: 'initials', label: t('assets.initialsSection') },
              ]}
              onChange={(v) => setCraftCategory(v as 'initials' | 'ornaments')}
            />
            <QInput
              label={t('assets.assetIdLabel')}
              value={craftId}
              onChange={setCraftId}
              placeholder={t('assets.assetIdPlaceholder')}
              testId="assets-craft-id"
            />
            <input
              ref={craftInputRef}
              type="file"
              accept=".png,.svg,.jpg,.jpeg,.webp"
              style={{ display: 'none' }}
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (!file) return;
                const cleanId =
                  craftId.trim() || file.name.replace(/\.[^.]+$/, '').replace(/[^a-zA-Z0-9_-]/g, '-');
                if (!cleanId) {
                  pushToast('warn', 'Enter an Asset ID first');
                } else {
                  void registerCraftAsset(craftCategory, cleanId, file);
                  setCraftId('');
                }
                e.target.value = '';
              }}
            />
            <QButton
              variant="secondary"
              size="sm"
              icon={<Upload size={13} />}
              testId="assets-upload-craft"
              onClick={() => craftInputRef.current?.click()}
            >
              {t('assets.uploadAsset')}
            </QButton>
          </div>

          <div className={styles.formGrid}>
            <div className={styles.blockCard}>
              <strong style={{ fontSize: 'var(--q-text-xs)' }}>{t('assets.initialsSection')}</strong>
              {(localAssets?.initials ?? []).length === 0 ? (
                <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                  {t('assets.empty')}
                </span>
              ) : (
                (localAssets?.initials ?? []).map((id) => (
                  <div key={id} className={styles.diagRow}>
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
                ))
              )}
            </div>

            <div className={styles.blockCard}>
              <strong style={{ fontSize: 'var(--q-text-xs)' }}>{t('assets.ornamentsSection')}</strong>
              {(localAssets?.ornaments ?? []).length === 0 ? (
                <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                  {t('assets.empty')}
                </span>
              ) : (
                (localAssets?.ornaments ?? []).map((id) => (
                  <div key={id} className={styles.diagRow}>
                    <code>{id}</code>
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
                ))
              )}
            </div>
          </div>
        </section>
      </div>
    </QDialog>
  );
}
