import { ArrowLeft, BookOpen, Check, Download, ExternalLink, RefreshCw } from '@/ui/icons';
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
import { QBadge, QButton, QSegmentedControl } from '@/ui';
import styles from './DownloadView.module.css';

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

const PWA_DEVICE_GUIDES: Record<
  PwaDevice,
  { steps: readonly [MessageKey, MessageKey]; note: MessageKey }
> = {
  desktop: {
    steps: ['download.pwaDesktopStep1', 'download.pwaDesktopStep2'],
    note: 'download.pwaDesktopNote',
  },
  ios: {
    steps: ['download.pwaIosStep1', 'download.pwaIosStep2'],
    note: 'download.pwaIosNote',
  },
  android: {
    steps: ['download.pwaAndroidStep1', 'download.pwaAndroidStep2'],
    note: 'download.pwaAndroidNote',
  },
};

const NATIVE_PERKS: ReadonlyArray<{ titleKey: MessageKey; bodyKey: MessageKey }> = [
  { titleKey: 'download.nativePerkBookshelfTitle', bodyKey: 'download.nativePerkBookshelfBody' },
  { titleKey: 'download.nativePerkLargeTitle', bodyKey: 'download.nativePerkLargeBody' },
  { titleKey: 'download.nativePerkFontsTitle', bodyKey: 'download.nativePerkFontsBody' },
  { titleKey: 'download.nativePerkMcpTitle', bodyKey: 'download.nativePerkMcpBody' },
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
  // Check macOS before Windows because `darwin` contains `win`. Modern Mac browsers freeze the UA
  // to `Intel Mac OS X` even on Apple Silicon, so default desktop Macs to the Apple Silicon build.
  if (/macintosh|mac os x|macintel|darwin/.test(ua)) return 'macos_arm64';
  if (/windows|win32|win64|wow64/.test(ua)) return 'windows_x86_64';
  if (ua.includes('linux') && !/aarch64|arm64|armv\d|riscv/.test(ua)) return 'linux_x86_64';
  return null;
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
        <div className={styles.topBar}>
          <div className={styles.barRow}>
            <QButton
              variant="secondary"
              size="sm"
              className={styles.barBtn}
              icon={showBackToStudio ? <ArrowLeft size={16} /> : <BookOpen size={16} />}
              testId="download-back-studio"
              onClick={() => setRoute('studio')}
            >
              {showBackToStudio ? t('download.backToStudio') : t('download.openStudio')}
            </QButton>
            {!isNative && (
              <QButton
                variant="ghost"
                size="sm"
                className={styles.barBtn}
                testId="download-home-link"
                onClick={() => {
                  window.location.assign(landingHrefFor(locale));
                }}
              >
                {t('download.overview')}
              </QButton>
            )}
          </div>
          <div className={styles.barRow}>
            <QBadge tone="neutral" className={styles.plainBadge} testId="download-version-badge">
              {manifest
                ? t('download.versionBadge', { version: manifest.version })
                : t(isNative ? 'download.installedVersionBadge' : 'download.versionBadge', {
                    version: fallbackVersion,
                  })}
            </QBadge>
            <QButton
              variant="secondary"
              size="sm"
              className={styles.barBtn}
              disabled={checking}
              icon={<RefreshCw size={16} />}
              testId="download-check-updates"
              onClick={() => void handleCheckUpdates()}
            >
              {checking ? t('settings.checkingUpdates') : t('settings.checkUpdates')}
            </QButton>
          </div>
        </div>

        <div className={styles.pageIntro}>
          <h1 className={styles.pageTitle}>
            {isNative ? t('download.nativePageTitle') : t('download.title')}
          </h1>
          <p className={styles.prose}>
            {isNative ? t('download.nativePageSubtitle') : t('download.subtitle')}
          </p>
        </div>

        {!isNative && (
          <section className={styles.pwaCard} data-testid="download-pwa-section">
            <div className={styles.sectionHeader}>
              <h2 className={styles.sectionTitle}>{t('download.pwaTitle')}</h2>
              <QBadge
                tone={pwa.isStandalone ? 'ok' : 'neutral'}
                className={`${styles.plainBadge} ${pwa.isStandalone ? styles.plainBadgeOk : ''}`}
              >
                {pwa.isStandalone && <Check size={16} aria-hidden="true" />}
                {pwa.isStandalone
                  ? t('download.pwaBadgeInstalled')
                  : t('download.pwaBadgeRecommended')}
              </QBadge>
            </div>
            <p className={styles.prose}>{t('download.pwaSubtitle')}</p>

            {pwa.isStandalone ? (
              <div
                className={styles.pwaStatusOk}
                role="status"
                aria-live="polite"
                data-testid="download-pwa-standalone"
              >
                <Check size={16} aria-hidden="true" />
                <span>{t('download.pwaAlreadyInstalled')}</span>
              </div>
            ) : pwa.outcome === 'accepted' ? (
              <div
                className={styles.pwaStatusOk}
                role="status"
                aria-live="polite"
                data-testid="download-pwa-installed"
              >
                <Check size={16} aria-hidden="true" />
                <span>{t('download.pwaInstalledNow')}</span>
              </div>
            ) : pwa.canPrompt || pwa.prompting ? (
              <div className={styles.pwaActionRow}>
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
                <span className={styles.pwaActionHint}>{t('download.pwaInstallReadyHint')}</span>
              </div>
            ) : null}

            <div className={styles.pwaGuide}>
              <div className={styles.pwaDeviceRow}>
                <span className={styles.pwaGuideLabel}>{t('download.pwaGuideLabel')}</span>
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
              <ol className={styles.pwaSteps} data-testid={`download-pwa-steps-${pwaDevice}`}>
                {activeGuide.steps.map((stepKey) => (
                  <li key={stepKey}>{t(stepKey)}</li>
                ))}
              </ol>
              <p className={styles.pwaFootnote}>{t(activeGuide.note)}</p>
            </div>
          </section>
        )}

        <section className={styles.nativeSection} data-testid="download-native-section">
          {!isNative && (
            <>
              <div className={styles.sectionHeader}>
                <h2 className={styles.sectionTitle}>
                  {renderWithCode(t('download.nativeTitle'), 'quire')}
                </h2>
                <QBadge tone="neutral" className={styles.plainBadge}>
                  {t('download.nativeBadge')}
                </QBadge>
              </div>
              <p className={styles.prose}>{t('download.nativeSubtitle')}</p>
              <ul className={styles.nativePerks} data-testid="download-native-perks">
                {NATIVE_PERKS.map((perk) => (
                  <li key={perk.titleKey} className={styles.nativePerkItem}>
                    <span className={styles.nativePerkTitle}>{t(perk.titleKey)}</span>
                    <span>{t(perk.bodyKey)}</span>
                  </li>
                ))}
              </ul>
            </>
          )}

          {locale === 'en' && manifest?.notes && (
            <p className={styles.releaseNotes} data-testid="download-release-notes">
              {manifest.notes}
            </p>
          )}

          {manifestFailed && !manifest && (
            <div
              className={`${studioStyles.banner} ${studioStyles.bannerWarn}`}
              data-testid="download-manifest-fallback"
            >
              <span>{t('download.manifestFallback')}</span>
              <a
                href={fallbackReleasesUrl}
                target="_blank"
                rel="noopener noreferrer"
                className={styles.downloadLinkBtn}
                data-testid="download-releases-fallback-link"
              >
                <ExternalLink size={16} aria-hidden="true" />
                <span>{t('download.openReleases')}</span>
              </a>
            </div>
          )}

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

          <div className={styles.downloadGrid}>
            {orderedCards.map((card) => {
              const asset = manifest?.assets?.[card.key];
              const isRecommended = card.key === detectedPlatform;
              return (
                <div
                  key={card.key}
                  className={styles.downloadCard}
                  data-testid={`download-card-${card.key}`}
                >
                  <div className={styles.cardHeader}>
                    <strong className={styles.platformTitle}>{t(card.labelKey)}</strong>
                    {isRecommended && (
                      <QBadge tone="ok" className={`${styles.plainBadge} ${styles.plainBadgeOk}`}>
                        <Check size={16} aria-hidden="true" />
                        {t('download.recommended')}
                      </QBadge>
                    )}
                  </div>
                  <span className={styles.cardNote}>{renderWithCode(t(card.noteKey), card.file)}</span>
                  {asset ? (
                    <>
                      <code className={styles.cardFilename}>{asset.filename}</code>
                      <div className={styles.cardChecksum}>
                        <strong>{t('common.colonLabel', { a: t('download.checksum') })}</strong>{' '}
                        {asset.sha256 ? asset.sha256 : t('download.checksumPending')}
                      </div>
                      <div className={styles.cardAction}>
                        <a
                          href={asset.url}
                          target="_blank"
                          rel="noopener noreferrer"
                          className={styles.downloadLinkBtn}
                        >
                          <Download size={16} aria-hidden="true" />
                          <span>{t('common.download')}</span>
                        </a>
                      </div>
                    </>
                  ) : (
                    <div className={styles.cardAction}>
                      <a
                        href={fallbackReleasesUrl}
                        target="_blank"
                        rel="noopener noreferrer"
                        className={styles.downloadLinkBtnSecondary}
                      >
                        <ExternalLink size={16} aria-hidden="true" />
                        <span>{t('download.openReleases')}</span>
                      </a>
                    </div>
                  )}
                </div>
              );
            })}
          </div>

          <div className={styles.firstRunBox} data-testid="download-first-run">
            <h3 className={styles.firstRunTitle}>{t('download.firstRunTitle')}</h3>
            <p className={styles.firstRunLead}>{t('download.doubleClickNote')}</p>
            <ul className={styles.firstRunList}>
              <li>{renderWithCode(t('download.firstRunMacos'), 'Quire.app')}</li>
              <li>{renderWithCode(t('download.firstRunWindows'), 'quire.exe')}</li>
              <li>{renderWithCode(t('download.firstRunLinux'), './quire')}</li>
            </ul>
          </div>
        </section>
      </div>
    </main>
  );
}
