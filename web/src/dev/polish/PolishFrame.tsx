import { useLayoutEffect, useMemo } from 'react';
import { useI18n } from '@/i18n';
import { HoverTipLayer, QUiLabelsProvider, type QUiLabels } from '@/ui';
import styles from './polish.module.css';
import { POLISH_TOPICS, polishAttribute } from './topic';

/**
 * Pins the frame's theme, accent and variant to its URL. `ThemeProvider` writes the stored
 * preference to `<html>` after every render, so the pin is re-applied whenever it drifts.
 */
function useLockedRoom(attributes: Record<string, string | null>): void {
  useLayoutEffect(() => {
    const root = document.documentElement;
    const apply = () => {
      for (const [name, value] of Object.entries(attributes)) {
        if (value === null) {
          if (root.hasAttribute(name)) root.removeAttribute(name);
        } else if (root.getAttribute(name) !== value) {
          root.setAttribute(name, value);
        }
      }
    };
    apply();
    const observer = new MutationObserver(apply);
    observer.observe(root, { attributes: true, attributeFilter: Object.keys(attributes) });
    return () => observer.disconnect();
  }, [attributes]);
}

/** One document of the polish page: a topic's specimen in one theme and accent. */
export function PolishFrame() {
  const { t } = useI18n();
  const params = useMemo(() => new URLSearchParams(window.location.search), []);
  const topic = POLISH_TOPICS.find((item) => item.id === params.get('frame'));
  const theme = params.get('theme') === 'dark' ? 'dark' : 'light';
  const accent = params.get('accent') ?? 'garnet';
  const only = params.get('v');

  const locked = useMemo(
    () => ({
      'data-theme': theme,
      'data-accent': accent === 'garnet' ? null : accent,
      ...(topic && only ? { [polishAttribute(topic.id)]: only === 'a' ? null : only } : {}),
    }),
    [theme, accent, topic, only],
  );
  useLockedRoom(locked);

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

  if (!topic) return null;
  const single = topic.candidates.find((c) => c.id === only);

  return (
    <QUiLabelsProvider value={uiLabels}>
      {single ? (
        <div className={styles.frameSingle}>{topic.render(single)}</div>
      ) : (
        <div
          className={styles.cells}
          style={{ gridTemplateColumns: `repeat(auto-fill, minmax(${topic.cellMinWidth ?? 300}px, 1fr))` }}
        >
          {topic.candidates.map((candidate) => (
            <section key={candidate.id} className={styles.cell}>
              <h2 className={styles.cellTitle}>
                <b>{candidate.id.toUpperCase()}</b> {candidate.label}
              </h2>
              <div {...{ [polishAttribute(topic.id)]: candidate.id }}>{topic.render(candidate)}</div>
            </section>
          ))}
        </div>
      )}
      <HoverTipLayer />
    </QUiLabelsProvider>
  );
}
