import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import {
  ACCENT_PRESETS,
  type AccentPresetId,
  customAccentHex,
  DEFAULT_ACCENT_PRESET,
  makeCustomAccent,
} from '@/theme/accents';
import { type ThemePreference, useTheme } from '@/theme/ThemeProvider';
import { noticeReadMs, readingLetters } from '@/ui/readingTime';
import {
  HoverTipLayer,
  QBadge,
  QSegmentedControl,
  QSelect,
  QSwatchPicker,
  QToastStack,
  QUiLabelsProvider,
  type QUiLabels,
  type ToastNotice,
} from '@/ui';
import { FigureSwatchSection } from './FigureSwatchSection';
import { IconDictionarySection } from './IconDictionarySection';
import styles from './KitchenSink.module.css';
import { kitchenPath, type KitchenCase } from './kitchenCase';
import { PatternsAndBehaviorSection } from './PatternsAndBehaviorSection';
import { SharedKitSection } from './SharedKitSection';
import { TokenMatrixSection } from './TokenMatrixSection';

export function KitchenSinkApp({ replay }: { replay?: KitchenCase }) {
  const { t, locale, locales, setLocale } = useI18n();
  const { preference, resolved, setPreference, accent, setAccent } = useTheme();
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(1);
  const toastTimersRef = useRef(new Map<number, number>());

  useEffect(() => {
    if (replay) document.getElementById(replay.sample)?.scrollIntoView({ block: 'center', inline: 'center' });
  }, [replay]);

  const clearToastTimer = useCallback((id: number) => {
    const timer = toastTimersRef.current.get(id);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      toastTimersRef.current.delete(id);
    }
  }, []);

  useEffect(() => {
    const timers = toastTimersRef.current;
    return () => {
      for (const timer of timers.values()) window.clearTimeout(timer);
      timers.clear();
    };
  }, []);

  const dismissToast = useCallback(
    (id: number) => {
      clearToastTimer(id);
      setToasts((prev) => prev.filter((item) => item.id !== id));
    },
    [clearToastTimer],
  );

  const raiseToast = useCallback(
    (tone: ToastNotice['tone'], message: string, withAction = false) => {
      const id = toastIdRef.current++;
      // Match runtimeHelpers.ts: cap the stack at 3 and dismiss after the shared reading time.
      setToasts((prev) => {
        const evicted = prev.slice(0, Math.max(0, prev.length - 2));
        for (const old of evicted) clearToastTimer(old.id);
        return [
          ...prev.slice(-2),
          {
            id,
            tone,
            message,
            action: withAction
              ? {
                  label: t('diagnostics.toastDetails'),
                  onClick: () => dismissToast(id),
                }
              : undefined,
          },
        ];
      });
      const lifetimeMs = noticeReadMs(tone, readingLetters(message));
      const timer = window.setTimeout(() => {
        toastTimersRef.current.delete(id);
        setToasts((prev) => prev.filter((item) => item.id !== id));
      }, lifetimeMs);
      toastTimersRef.current.set(id, timer);
    },
    [clearToastTimer, dismissToast, t],
  );

  const uiLabels = useMemo<QUiLabels>(
    () => ({
      back: t('common.back'),
      close: t('common.close'),
      dismissDialog: t('common.dismissDialog'),
      loading: t('common.loading'),
      dismissNotice: t('common.dismissNotice'),
      increaseValue: (label) => t('common.increaseValue', { label }),
      decreaseValue: (label) => t('common.decreaseValue', { label }),
      fallbackValueLabel: t('common.value'),
      showPreview: t('bookOpt.showPreview'),
      hidePreview: t('bookOpt.hidePreview'),
      notToScale: t('impose.preview.notToScale'),
      caseLabels: {
        asWritten: t('bookOpt.caseAsWritten'),
        uppercase: t('bookOpt.caseUppercase'),
        smallCaps: t('bookOpt.caseSmallCaps'),
      },
    }),
    [t],
  );

  const customHex = customAccentHex(accent);

  return (
    <QUiLabelsProvider value={uiLabels}>
      <div className={styles.page} data-testid="kitchen-sink-page" data-q-audit-root="">
        <header className={styles.topBar} data-testid="ks-top-bar">
          <div className={styles.brandGroup}>
            <h1 className={styles.brandTitle}>Quire UI Style Guide</h1>
            <QBadge tone="neutral">dev/test only</QBadge>
            <nav className={styles.navPills} aria-label="Style guide sections">
              <a className={styles.navLink} href="#tokens">
                Tokens
              </a>
              <a className={styles.navLink} href="#patterns">
                Patterns &amp; Lab
              </a>
              <a className={styles.navLink} href="#shared-kit">
                Shared Kit
              </a>
              <a className={styles.navLink} href="#icons">
                Icons
              </a>
              <a className={styles.navLink} href="#figures">
                Figures &amp; Motion
              </a>
            </nav>
          </div>

          <div className={styles.barControls}>
            <QSwatchPicker
              ariaLabel={t('settings.accent')}
              options={ACCENT_PRESETS.map((preset) => ({
                id: preset.id,
                label: t(preset.labelKey),
                color: resolved === 'dark' ? preset.darkFill : preset.lightFill,
                testId: `ks-accent-${preset.id}`,
              }))}
              value={ACCENT_PRESETS.some((p) => p.id === accent) ? accent : null}
              onSelect={(id) => setAccent(id as AccentPresetId)}
              custom={{
                value: customHex,
                seed: resolved === 'dark' ? DEFAULT_ACCENT_PRESET.darkFill : DEFAULT_ACCENT_PRESET.lightFill,
                label: t('settings.accentCustomTip'),
                testId: 'ks-accent-custom',
                onInput: (hex) => setAccent(makeCustomAccent(hex)),
                onPick: (hex) => setAccent(makeCustomAccent(hex)),
              }}
              name={
                t(ACCENT_PRESETS.find((p) => p.id === accent)?.labelKey ?? 'settings.accentCustom')
              }
              hex={customHex}
            />

            <QSegmentedControl<ThemePreference>
              value={preference}
              ariaLabel={t('settings.appearance')}
              testId="ks-theme-control"
              onChange={setPreference}
              options={[
                { value: 'light', label: t('settings.themeLight') },
                { value: 'dark', label: t('settings.themeDark') },
                { value: 'system', label: t('settings.themeSystem') },
              ]}
            />

            <QSelect
              compact
              ariaLabel={t('settings.language')}
              value={locale}
              testId="ks-locale-select"
              options={locales.map((l) => ({ value: l.code, label: l.label }))}
              onChange={(code) => {
                if (replay) location.assign(kitchenPath({ ...replay, locale: code }));
                else void setLocale(code);
              }}
            />
          </div>
        </header>

        <main className={styles.main}>
          <TokenMatrixSection replay={replay?.sample === 'commands' ? replay : undefined} />
          <PatternsAndBehaviorSection onRaiseToast={raiseToast} replay={replay} />
          <SharedKitSection />
          <IconDictionarySection />
          <FigureSwatchSection />
        </main>

        <QToastStack toasts={toasts} onDismiss={dismissToast} />
        <HoverTipLayer />
      </div>
    </QUiLabelsProvider>
  );
}
