import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import { ACCENT_PRESETS, customAccentHex, makeCustomAccent } from '@/theme/accents';
import { type ThemePreference, useTheme } from '@/theme/ThemeProvider';
import {
  HoverTipLayer,
  QBadge,
  QSegmentedControl,
  QSelect,
  QToastStack,
  QUiLabelsProvider,
  type QUiLabels,
  type ToastNotice,
} from '@/ui';
import { Check, Palette } from '@/ui/icons';
import { FigureSwatchSection } from './FigureSwatchSection';
import { IconDictionarySection } from './IconDictionarySection';
import styles from './KitchenSink.module.css';
import { PatternsAndBehaviorSection } from './PatternsAndBehaviorSection';
import { SharedKitSection } from './SharedKitSection';
import { TokenMatrixSection } from './TokenMatrixSection';

export function KitchenSinkApp() {
  const { t, locale, locales, setLocale } = useI18n();
  const { preference, resolved, setPreference, accent, setAccent } = useTheme();
  const [toasts, setToasts] = useState<ToastNotice[]>([]);
  const toastIdRef = useRef(1);
  const toastTimersRef = useRef(new Map<number, number>());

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
      // Match runtimeHelpers.ts: cap stack at 3, auto-dismiss 4.5s (ok/neutral) or 7s (warn/danger).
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
      const lifetimeMs = tone === 'danger' || tone === 'warn' ? 7000 : 4500;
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
            <div className={styles.swatchGroup} role="group" aria-label={t('settings.accent')}>
              {ACCENT_PRESETS.map((preset) => {
                const selected = accent === preset.id;
                const label = t(preset.labelKey);
                return (
                  <button
                    key={preset.id}
                    type="button"
                    aria-pressed={selected}
                    aria-label={label}
                    data-q-tip={label}
                    data-testid={`ks-accent-${preset.id}`}
                    className={`${styles.swatch} ${selected ? styles.swatchActive : ''}`}
                    style={{ background: resolved === 'dark' ? preset.darkFill : preset.lightFill }}
                    onClick={() => setAccent(preset.id)}
                  >
                    {selected && <Check size={12} color="var(--q-ink-on-accent)" aria-hidden="true" />}
                  </button>
                );
              })}
              <label
                className={`${styles.customWell} ${customHex ? `${styles.customWellActive} ${styles.swatchActive}` : ''}`}
                data-q-tip={t('settings.accentCustomTip')}
              >
                <input
                  type="color"
                  className={styles.customInput}
                  value={customHex ?? (resolved === 'dark' ? ACCENT_PRESETS[0].darkFill : ACCENT_PRESETS[0].lightFill)}
                  aria-label={t('settings.accentCustom')}
                  data-testid="ks-accent-custom"
                  onChange={(e) => setAccent(makeCustomAccent(e.target.value))}
                />
                {customHex ? (
                  <Check size={12} color="var(--q-ink-on-accent)" aria-hidden="true" />
                ) : (
                  <Palette size={12} aria-hidden="true" />
                )}
              </label>
            </div>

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
              onChange={(code) => void setLocale(code)}
            />
          </div>
        </header>

        <main className={styles.main}>
          <TokenMatrixSection />
          <PatternsAndBehaviorSection onRaiseToast={raiseToast} />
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
