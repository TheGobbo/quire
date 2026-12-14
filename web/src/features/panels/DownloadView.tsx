import { ArrowLeft, BookOpen, Check, ChevronRight, Download, ExternalLink, RefreshCw } from '@/ui/icons';
import { Fragment, type ReactNode, useEffect, useMemo, useState } from 'react';
import { detectPwaDevice, type PwaDevice, usePwaInstall } from '@/client/pwaInstall';
import {
  APP_VERSION,
  compareCalVer,
  DEFAULT_RELEASE_MANIFEST_URL,
  fetchReleaseManifest,
  QUIRE_GITHUB_REPO_URL,
} from '@/client/version';
import studioStyles from '@/components/studio.module.css';
import { landingHrefFor, type MessageKey, useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { QBadge, QButton, QPendingSpinner, QSegmentedControl } from '@/ui';
import styles from './DownloadView.module.css';
import { detectVisitorPlatform, type PlatformKey } from './visitorPlatform';

export { detectVisitorPlatform, type PlatformKey } from './visitorPlatform';

const PLATFORM_CARDS: ReadonlyArray<{
  key: PlatformKey;
  labelKey: 'download.linux' | 'download.macosArm' | 'download.macosIntel' | 'download.windows';
}> = [
  { key: 'linux_x86_64', labelKey: 'download.linux' },
  { key: 'macos_arm64', labelKey: 'download.macosArm' },
  { key: 'macos_x86_64', labelKey: 'download.macosIntel' },
  { key: 'windows_x86_64', labelKey: 'download.windows' },
];

const PWA_DEVICE_GUIDES: Record<PwaDevice, readonly MessageKey[]> = {
  desktop: ['download.pwaDesktopStep1', 'download.pwaDesktopStep2'],
  ios: ['download.pwaIosStep1', 'download.pwaIosStep2'],
  android: ['download.pwaAndroidStep1', 'download.pwaAndroidStep2'],
};

/** Renders a translated template with each `{file}` slot as a `<code>` element, without raw HTML. */
function renderWithCode(template: string, file: string): ReactNode {
  return template.split('{file}').map((part, idx) => (
    <Fragment key={idx}>
      {idx > 0 && <code>{file}</code>}
      {part}
    </Fragment>
  ));
}

export function DownloadView() {
  const { t, locale } = useI18n();
  const {
    runtime,
    detectedRuntimeMode,
    setRoute,
    manifest,
    setLatestRelease,
    downloadOpenedFromStudio,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    detectedRuntimeMode: s.detectedRuntimeMode,
    setRoute: s.setRoute,
    manifest: s.latestRelease,
    setLatestRelease: s.setLatestRelease,
    downloadOpenedFromStudio: s.downloadOpenedFromStudio,
  }));

  const [manifestFailed, setManifestFailed] = useState(false);
  const [statusNotice, setStatusNotice] = useState<{
    tone: 'ok' | 'accent' | 'warn';
    text: string;
  } | null>(null);
  const [checking, setChecking] = useState(false);
  const [pwaDevice, setPwaDevice] = useState<PwaDevice>(() => detectPwaDevice());
  const pwa = usePwaInstall();

  const detectedPlatform = useMemo(() => detectVisitorPlatform(), []);
  const runtimeMode = runtime?.mode ?? detectedRuntimeMode;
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
    setStatusNotice(null);
    try {
      const latest = await fetchReleaseManifest(manifestUrl);
      setLatestRelease(latest);
      setManifestFailed(false);
      const installed = runtime?.version ?? APP_VERSION;
      if (compareCalVer(installed, latest.version) < 0) {
        setStatusNotice({
          tone: 'accent',
          text: isNative
            ? t('settings.updateAvailable', { latest: latest.version, current: installed })
            : t('settings.desktopReleaseAvailable', { latest: latest.version }),
        });
      } else {
        setStatusNotice({
          tone: 'ok',
          text: t('settings.upToDate', { version: latest.version }),
        });
      }
    } catch {
      // Every failure (offline, timeout, HTTP, malformed manifest) reads as one localized notice.
      setStatusNotice({ tone: 'warn', text: t('settings.updateOffline') });
    } finally {
      setChecking(false);
    }
  };

  const fallbackReleasesUrl = manifest?.release_url ?? `${QUIRE_GITHUB_REPO_URL}/releases`;
  const showBackToStudio = downloadOpenedFromStudio || isNative;
  const fallbackVersion = runtime?.version ?? APP_VERSION;
  const activeGuide = PWA_DEVICE_GUIDES[pwaDevice];

  const orderedCards = useMemo(() => {
    if (!detectedPlatform) return PLATFORM_CARDS;
    return [
      ...PLATFORM_CARDS.filter((c) => c.key === detectedPlatform),
      ...PLATFORM_CARDS.filter((c) => c.key !== detectedPlatform),
    ];
  }, [detectedPlatform]);

  const loadingManifest = !isNative && !manifest && !manifestFailed;
  const missing = orderedCards.filter((card) => !manifest?.assets?.[card.key]?.url);

  // Wait for the quick `/api/info` runtime probe before painting so Local Native never flashes
  // the Browser PWA layout on a direct `/download` load or reload.
  if (!runtimeMode) {
    return (
      <main className={styles.downloadPage} data-testid="download-view" aria-busy="true" />
    );
  }

  return (
    <main className={styles.downloadPage} data-testid="download-view">
      <div className={styles.downloadInner}>
        <div>
          <div className={styles.topBar}>
            <div className={styles.barRow}>
              <QButton
                variant="secondary"
                size="md"
                icon={showBackToStudio ? <ArrowLeft size={16} /> : <BookOpen size={16} />}
                testId="download-back-studio"
                onClick={() => setRoute('studio')}
              >
                {showBackToStudio ? t('download.backToStudio') : t('download.openStudio')}
              </QButton>
              {!isNative && (
                <QButton
                  variant="ghost"
                  size="md"
                  testId="download-home-link"
                  href={landingHrefFor(locale)}
                >
                  {t('download.overview')}
                </QButton>
              )}
            </div>
            <div className={styles.barRow}>
              <QBadge tone="neutral" variant="plain" testId="download-version-badge">
                {manifest
                  ? t('download.versionBadge', { version: manifest.version })
                  : t(isNative ? 'download.installedVersionBadge' : 'download.versionBadge', {
                      version: fallbackVersion,
                    })}
              </QBadge>
              <QButton
                variant="secondary"
                size="md"
                busy={checking}
                disabled={loadingManifest}
                icon={<RefreshCw size={16} />}
                testId="download-check-updates"
                onClick={() => void handleCheckUpdates()}
              >
                {checking ? t('settings.checkingUpdates') : t('settings.checkUpdates')}
              </QButton>
            </div>
          </div>

          <div role="status" aria-live="polite" aria-atomic="true">
            {statusNotice && (
              <div
                className={`${studioStyles.banner} ${
                  statusNotice.tone === 'ok'
                    ? studioStyles.bannerOk
                    : statusNotice.tone === 'accent'
                      ? studioStyles.bannerAccent
                      : studioStyles.bannerWarn
                }`}
                data-tone={statusNotice.tone}
                data-testid="download-update-status"
              >
                <span>{statusNotice.text}</span>
              </div>
            )}
          </div>
        </div>

        <h1 className={styles.pageTitle}>
          {isNative ? t('download.nativePageTitle') : t('download.title')}
        </h1>

        {!isNative && (
          <section className={styles.pwaCard} data-testid="download-pwa-section">
            <div className={styles.sectionHeader}>
              <h2 className={styles.sectionTitle}>{t('download.pwaTitle')}</h2>
              {!pwa.isStandalone && pwa.outcome !== 'accepted' && (
                <QBadge tone="neutral" variant="plain">
                  {t('download.pwaBadgeRecommended')}
                </QBadge>
              )}
            </div>
            {pwa.isStandalone || pwa.outcome === 'accepted' ? (
              <div
                className={styles.pwaStatusOk}
                role="status"
                aria-live="polite"
                data-testid={pwa.isStandalone ? 'download-pwa-standalone' : 'download-pwa-installed'}
              >
                <Check size={16} aria-hidden="true" />
                <span>{t(pwa.isStandalone ? 'download.pwaAlreadyInstalled' : 'download.pwaInstalledNow')}</span>
              </div>
            ) : (
              <div className={styles.pwaActionRow}>
                <p className={styles.prose}>{t('download.pwaSubtitle')}</p>
                {(pwa.canPrompt || pwa.prompting) && (
                  <QButton
                    variant="primary"
                    size="md"
                    icon={<Download size={16} />}
                    busy={pwa.prompting}
                    disabled={pwa.prompting}
                    testId="download-pwa-install"
                    onClick={() => void pwa.promptInstall()}
                  >
                    {t('download.pwaInstallNow')}
                  </QButton>
                )}
              </div>
            )}

            <div className={styles.pwaGuide}>
              <div className={styles.pwaDeviceRow}>
                <QSegmentedControl<PwaDevice>
                  ariaLabel={t('download.pwaDeviceAria')}
                  value={pwaDevice}
                  testId="download-pwa-device"
                  onChange={setPwaDevice}
                  options={[
                    {
                      value: 'desktop',
                      label: t('download.pwaDeviceDesktop'),
                      testId: 'download-pwa-device-desktop',
                    },
                    {
                      value: 'ios',
                      label: t('download.pwaDeviceIos'),
                      testId: 'download-pwa-device-ios',
                    },
                    {
                      value: 'android',
                      label: t('download.pwaDeviceAndroid'),
                      testId: 'download-pwa-device-android',
                    },
                  ]}
                />
              </div>
              <div className={styles.pwaSteps} data-testid={`download-pwa-steps-${pwaDevice}`}>
                {activeGuide.map((stepKey) => (
                  <p key={stepKey}>{t(stepKey)}</p>
                ))}
              </div>
            </div>
          </section>
        )}

        <section className={styles.nativeSection} data-testid="download-native-section">
          {!isNative && (
            <>
              <h2 className={styles.sectionTitle}>{t('download.nativeTitle')}</h2>
              <p className={styles.prose} data-testid="download-native-perks">
                {t('download.nativeSubtitle')}
              </p>
            </>
          )}

          {locale === 'en' && manifest?.notes && (
            <p className={styles.releaseNotes} data-testid="download-release-notes">
              {manifest.notes}
            </p>
          )}

          {manifestFailed && !manifest && statusNotice?.tone !== 'warn' && (
            <div
              className={`${studioStyles.banner} ${studioStyles.bannerWarn}`}
              data-testid="download-manifest-fallback"
            >
              {t('download.manifestFallback')}
            </div>
          )}

          <QPendingSpinner pending={loadingManifest} variant="compact" label={t('common.loading')} />
          <div className={styles.downloadGrid}>
            {orderedCards.map((card) => {
              const asset = manifest?.assets?.[card.key];
              if (!asset?.url) return null;
              return (
                <div
                  key={card.key}
                  className={styles.downloadCard}
                  data-testid={`download-card-${card.key}`}
                >
                  <div className={styles.cardHeader}>
                    <div className={styles.platform}>
                      <strong id={card.key}>{t(card.labelKey)}</strong>
                      {card.key === detectedPlatform && (
                        <QBadge tone="ok" variant="plain">
                          <Check size={16} aria-hidden="true" />
                          {t('download.recommended')}
                        </QBadge>
                      )}
                    </div>
                    <QButton
                      href={asset.url}
                      newTab
                      size="md"
                      variant={card.key === detectedPlatform ? 'primary' : 'secondary'}
                      icon={<Download size={16} aria-hidden="true" />}
                      ariaLabel={`${t('common.download')} ${t(card.labelKey)}`}
                    >
                      {t('common.download')}
                    </QButton>
                  </div>
                  <details className={styles.cardChecksum}>
                    <summary aria-describedby={card.key}>
                      <ChevronRight size={14} aria-hidden="true" />
                      {t('download.checksum')}
                    </summary>
                    <code>{asset.filename}</code>
                    <code>{asset.sha256 || t('download.checksumPending')}</code>
                  </details>
                </div>
              );
            })}
          </div>
          {missing.length > 0 && !loadingManifest && (
            <div className={styles.releaseFallback}>
              <span>
                {missing.length === PLATFORM_CARDS.length
                  ? t('download.platforms')
                  : missing.map((card) => t(card.labelKey)).join(', ')}
              </span>
              <QButton
                href={fallbackReleasesUrl}
                newTab
                variant={missing.length === PLATFORM_CARDS.length ? 'primary' : 'secondary'}
                size="md"
                icon={<ExternalLink size={16} aria-hidden="true" />}
                testId="download-releases-fallback-link"
              >
                {t('download.openReleases')}
              </QButton>
            </div>
          )}

          <details className={styles.firstRunBox} data-testid="download-first-run">
            <summary>
              <ChevronRight size={14} aria-hidden="true" />
              {t('download.firstRunTitle')}
            </summary>
            <p className={styles.firstRunLead}>{t('download.doubleClickNote')}</p>
            <ul className={styles.firstRunList}>
              <li>{renderWithCode(t('download.firstRunMacos'), 'Quire.app')}</li>
              <li>{renderWithCode(t('download.firstRunWindows'), 'quire.exe')}</li>
              <li>{renderWithCode(t('download.firstRunLinux'), './quire')}</li>
            </ul>
          </details>
        </section>
      </div>
    </main>
  );
}
