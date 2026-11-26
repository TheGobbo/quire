import { ArrowLeft, Download, RefreshCw } from '@/ui/icons';
import { type ReactNode, useEffect, useState } from 'react';
import {
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  type ReleaseManifest,
} from '@/client/version';
import styles from '@/components/studio.module.css';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';

const PLATFORM_CARDS: ReadonlyArray<{
  key: 'linux_x86_64' | 'macos_arm64' | 'macos_x86_64' | 'windows_x86_64';
  labelKey: 'download.linux' | 'download.macosArm' | 'download.macosIntel' | 'download.windows';
  note: ReactNode;
}> = [
  {
    key: 'linux_x86_64',
    labelKey: 'download.linux',
    note: (
      <>
        Single <code>quire</code> binary + <code>.desktop</code> launcher &amp; icon
      </>
    ),
  },
  {
    key: 'macos_arm64',
    labelKey: 'download.macosArm',
    note: (
      <>
        Lightweight <code>Quire.app</code> bundle wrapping the native <code>quire</code> binary
      </>
    ),
  },
  {
    key: 'macos_x86_64',
    labelKey: 'download.macosIntel',
    note: (
      <>
        Lightweight <code>Quire.app</code> bundle for Intel Macs
      </>
    ),
  },
  {
    key: 'windows_x86_64',
    labelKey: 'download.windows',
    note: (
      <>
        Single <code>quire.exe</code> — double-click to launch your local Studio
      </>
    ),
  },
];

export function DownloadView() {
  const { t } = useI18n();
  const { runtime, setRoute } = useStudio();

  const [manifest, setManifest] = useState<ReleaseManifest | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);

  useEffect(() => {
    let cancelled = false;
    fetchReleaseManifest('/release.json')
      .then((m) => {
        if (!cancelled) setManifest(m);
      })
      .catch(() => {
        // Static fallback if /release.json wasn't bundled.
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const handleCheckUpdates = async () => {
    setChecking(true);
    setStatusMessage(null);
    try {
      const url = runtime?.mode === 'local_native' ? DEFAULT_RELEASE_MANIFEST_URL : '/release.json';
      const latest = await fetchReleaseManifest(url);
      setManifest(latest);
      const installed = runtime?.version ?? '2026.11.25';
      if (compareCalVer(installed, latest.version) < 0) {
        setStatusMessage(t('settings.updateAvailable', { latest: latest.version, current: installed }));
      } else {
        setStatusMessage(t('settings.upToDate', { version: latest.version }));
      }
    } catch (err) {
      setStatusMessage(
        t('settings.updateError', { error: err instanceof Error ? err.message : String(err) }),
      );
    } finally {
      setChecking(false);
    }
  };

  const version = manifest?.version ?? runtime?.version ?? '2026.11.25';

  return (
    <main className={styles.downloadPage} data-testid="download-view">
      <div className={styles.downloadInner}>
        <div className={styles.blockCardHeader}>
          <div className={styles.ribbonRow}>
            <QButton
              variant="secondary"
              size="sm"
              icon={<ArrowLeft size={14} />}
              testId="download-back-studio"
              onClick={() => setRoute('studio')}
            >
              {t('download.backToStudio')}
            </QButton>
            {runtime?.mode !== 'local_native' && (
              <QButton
                variant="ghost"
                size="sm"
                testId="download-home-link"
                onClick={() => {
                  window.location.assign('/');
                }}
              >
                Overview
              </QButton>
            )}
          </div>
          <div className={styles.ribbonRow}>
            <QBadge tone="accent" testId="download-version-badge">
              {t('download.versionBadge', { version })}
            </QBadge>
            <QButton
              variant="secondary"
              size="sm"
              disabled={checking}
              icon={<RefreshCw size={13} />}
              testId="download-check-updates"
              onClick={() => void handleCheckUpdates()}
            >
              {checking ? t('settings.checkingUpdates') : t('settings.checkUpdates')}
            </QButton>
          </div>
        </div>

        <div>
          <h1 className={styles.welcomeTitle}>{t('download.title')}</h1>
          <p className={styles.welcomeBody} style={{ marginBlockStart: 6, maxWidth: '64ch' }}>
            {t('download.subtitle')}
          </p>
        </div>

        <div className={styles.banner}>
          <span style={{ fontSize: 'var(--q-text-sm)' }}>{t('download.doubleClickNote')}</span>
        </div>

        {manifest?.notes && (
          <p
            style={{
              fontSize: 'var(--q-text-xs)',
              color: 'var(--q-ink-secondary)',
              margin: 0,
            }}
            data-testid="download-release-notes"
          >
            {manifest.notes}
          </p>
        )}

        {statusMessage && (
          <div className={`${styles.banner} ${styles.bannerWarn}`} data-testid="download-update-status">
            <span>{statusMessage}</span>
          </div>
        )}

        <div className={styles.downloadGrid}>
          {PLATFORM_CARDS.map((card) => {
            const asset = manifest?.assets?.[card.key];
            return (
              <div key={card.key} className={styles.downloadCard} data-testid={`download-card-${card.key}`}>
                <strong>{t(card.labelKey)}</strong>
                <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
                  {card.note}
                </span>
                {asset ? (
                  <>
                    <code style={{ fontSize: '0.72rem', wordBreak: 'break-all' }}>{asset.filename}</code>
                    <div style={{ fontSize: '0.7rem', color: 'var(--q-ink-muted)', wordBreak: 'break-all' }}>
                      <strong>{t('download.checksum')}:</strong>{' '}
                      {asset.sha256 ? asset.sha256 : t('download.checksumPending')}
                    </div>
                    <div style={{ marginBlockStart: 'auto', paddingBlockStart: 6 }}>
                      <a
                        href={asset.url}
                        target="_blank"
                        rel="noreferrer"
                        style={{ textDecoration: 'none' }}
                      >
                        <QButton variant="primary" size="sm" icon={<Download size={14} />}>
                          {t('common.download')}
                        </QButton>
                      </a>
                    </div>
                  </>
                ) : (
                  <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-muted)' }}>
                    {t('download.checksumPending')}
                  </span>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </main>
  );
}
