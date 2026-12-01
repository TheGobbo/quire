import { ArrowLeft, BookOpen, Download, ExternalLink, RefreshCw } from '@/ui/icons';
import { Fragment, type ReactNode, useEffect, useMemo, useState } from 'react';
import {
  APP_VERSION,
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  QUIRE_GITHUB_REPO_URL,
} from '@/client/version';
import studioStyles from '@/components/studio.module.css';
import styles from './DownloadView.module.css';
import { landingHrefFor, type MessageKey, useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QBadge, QButton } from '@/ui';

type PlatformKey = 'linux_x86_64' | 'macos_arm64' | 'macos_x86_64' | 'windows_x86_64';

const PLATFORM_CARDS: ReadonlyArray<{
  key: PlatformKey;
  labelKey: 'download.linux' | 'download.macosArm' | 'download.macosIntel' | 'download.windows';
  noteKey: MessageKey;
  /** Executable name, shown as code inside the translated note's `{file}` slot. */
  file: string;
}> = [
  { key: 'linux_x86_64', labelKey: 'download.linux', noteKey: 'download.noteLinux', file: 'quire' },
  {
    key: 'macos_arm64',
    labelKey: 'download.macosArm',
    noteKey: 'download.noteMacosArm',
    file: 'Quire.app',
  },
  {
    key: 'macos_x86_64',
    labelKey: 'download.macosIntel',
    noteKey: 'download.noteMacosIntel',
    file: 'Quire.app',
  },
  {
    key: 'windows_x86_64',
    labelKey: 'download.windows',
    noteKey: 'download.noteWindows',
    file: 'quire.exe',
  },
];

/** Renders a translated template with each `{file}` slot as a `<code>` element, without raw HTML. */
function renderWithCode(template: string, file: string): ReactNode {
  return template.split('{file}').map((part, idx) => (
    <Fragment key={idx}>
      {idx > 0 && <code>{file}</code>}
      {part}
    </Fragment>
  ));
}

export function detectVisitorPlatform(
  nav: Pick<Navigator, 'userAgent' | 'platform' | 'maxTouchPoints'> | undefined =
    typeof navigator === 'undefined' ? undefined : navigator,
): PlatformKey | null {
  if (!nav) return null;
  const ua = `${nav.userAgent ?? ''} ${nav.platform ?? ''}`.toLowerCase();
  if (/android|iphone|ipad|ipod|mobile|crios|fxios/.test(ua)) return null;
  if ((nav.maxTouchPoints ?? 0) > 1 && ua.includes('macintosh')) return null;
  if (ua.includes('win')) return 'windows_x86_64';
  if (ua.includes('mac') || ua.includes('darwin')) {
    return ua.includes('intel') && !ua.includes('arm') ? 'macos_x86_64' : 'macos_arm64';
  }
  if (ua.includes('linux')) return 'linux_x86_64';
  return null;
}

export function DownloadView() {
  const { t, locale } = useI18n();
  const {
    runtime,
    setRoute,
    latestRelease: manifest,
    setLatestRelease,
    downloadOpenedFromStudio,
  } = useStudio();

  const [manifestFailed, setManifestFailed] = useState(false);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [checking, setChecking] = useState(false);
  const detectedPlatform = useMemo(() => detectVisitorPlatform(), []);
  const runtimeMode = runtime?.mode;
  const isNative = runtimeMode === 'local_native';
  // The web deploy serves the current manifest itself; the native binary embeds none.
  const manifestUrl = isNative ? DEFAULT_RELEASE_MANIFEST_URL : '/release.json';

  // In Browser mode, load the same-origin `/release.json` once. In Local Native mode, never phone
  // home on mount; reuse the manifest fetched by Settings, or wait for an explicit button click.
  useEffect(() => {
    if (runtimeMode !== 'browser_wasm' || manifest) return;
    let cancelled = false;
    fetchReleaseManifest('/release.json')
      .then((m) => {
        if (!cancelled) {
          setLatestRelease(m);
          setManifestFailed(false);
        }
      })
      .catch(() => {
        if (!cancelled) setManifestFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [runtimeMode, manifest, setLatestRelease]);

  const handleCheckUpdates = async () => {
    setChecking(true);
    setStatusMessage(null);
    try {
      const latest = await fetchReleaseManifest(manifestUrl);
      setLatestRelease(latest);
      setManifestFailed(false);
      const installed = runtime?.version ?? APP_VERSION;
      if (compareCalVer(installed, latest.version) < 0) {
        setStatusMessage(
          isNative
            ? t('settings.updateAvailable', { latest: latest.version, current: installed })
            : t('settings.desktopReleaseAvailable', { latest: latest.version }),
        );
      } else {
        setStatusMessage(t('settings.upToDate', { version: latest.version }));
      }
    } catch (err) {
      const raw = err instanceof Error ? err.message : String(err);
      const friendly = /Failed to fetch|NetworkError|Load failed/i.test(raw)
        ? t('settings.updateOffline')
        : raw;
      setStatusMessage(t('settings.updateError', { error: friendly }));
    } finally {
      setChecking(false);
    }
  };

  const fallbackReleasesUrl = manifest?.release_url ?? `${QUIRE_GITHUB_REPO_URL}/releases`;
  const showBackToStudio = downloadOpenedFromStudio || isNative;
  const fallbackVersion = runtime?.version ?? APP_VERSION;

  const orderedCards = useMemo(() => {
    if (!detectedPlatform) return PLATFORM_CARDS;
    return [
      ...PLATFORM_CARDS.filter((c) => c.key === detectedPlatform),
      ...PLATFORM_CARDS.filter((c) => c.key !== detectedPlatform),
    ];
  }, [detectedPlatform]);

  return (
    <main className={styles.downloadPage} data-testid="download-view">
      <div className={styles.downloadInner}>
        <div className={studioStyles.blockCardHeader}>
          <div className={studioStyles.ribbonRow}>
            <QButton
              variant="secondary"
              size="sm"
              icon={showBackToStudio ? <ArrowLeft size={14} /> : <BookOpen size={14} />}
              testId="download-back-studio"
              onClick={() => setRoute('studio')}
            >
              {showBackToStudio ? t('download.backToStudio') : t('download.openStudio')}
            </QButton>
            {runtime?.mode !== 'local_native' && (
              <QButton
                variant="ghost"
                size="sm"
                testId="download-home-link"
                onClick={() => {
                  window.location.assign(landingHrefFor(locale));
                }}
              >
                {t('download.overview')}
              </QButton>
            )}
          </div>
          <div className={studioStyles.ribbonRow}>
            <QBadge tone="accent" testId="download-version-badge">
              {manifest
                ? t('download.versionBadge', { version: manifest.version })
                : t(isNative ? 'download.installedVersionBadge' : 'download.versionBadge', {
                    version: fallbackVersion,
                  })}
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
          <h1 className={studioStyles.welcomeTitle}>{t('download.title')}</h1>
          <p className={studioStyles.welcomeBody} style={{ marginBlockStart: 6, maxWidth: '64ch' }}>
            {t('download.subtitle')}
          </p>
        </div>

        <div className={studioStyles.banner}>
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

        {manifestFailed && !manifest && (
          <div className={`${studioStyles.banner} ${studioStyles.bannerWarn}`} data-testid="download-manifest-fallback">
            <span>{t('download.manifestFallback')}</span>
            <a
              href={fallbackReleasesUrl}
              target="_blank"
              rel="noopener noreferrer"
              className={styles.downloadLinkBtn}
              data-testid="download-releases-fallback-link"
            >
              <ExternalLink size={14} aria-hidden="true" />
              <span>{t('download.openReleases')}</span>
            </a>
          </div>
        )}

        {statusMessage && (
          <div className={`${studioStyles.banner} ${studioStyles.bannerWarn}`} data-testid="download-update-status">
            <span>{statusMessage}</span>
          </div>
        )}

        <div className={styles.downloadGrid}>
          {orderedCards.map((card) => {
            const asset = manifest?.assets?.[card.key];
            const isRecommended = card.key === detectedPlatform;
            return (
              <div key={card.key} className={styles.downloadCard} data-testid={`download-card-${card.key}`}>
                <div className={studioStyles.blockCardHeader}>
                  <strong>{t(card.labelKey)}</strong>
                  {isRecommended && <QBadge tone="ok">{t('download.recommended')}</QBadge>}
                </div>
                <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-secondary)' }}>
                  {renderWithCode(t(card.noteKey), card.file)}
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
                        rel="noopener noreferrer"
                        className={styles.downloadLinkBtn}
                      >
                        <Download size={14} aria-hidden="true" />
                        <span>{t('common.download')}</span>
                      </a>
                    </div>
                  </>
                ) : (
                  <div style={{ marginBlockStart: 'auto', paddingBlockStart: 6 }}>
                    <a
                      href={fallbackReleasesUrl}
                      target="_blank"
                      rel="noopener noreferrer"
                      className={styles.downloadLinkBtnSecondary}
                    >
                      <ExternalLink size={13} aria-hidden="true" />
                      <span>{t('download.openReleases')}</span>
                    </a>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </main>
  );
}
