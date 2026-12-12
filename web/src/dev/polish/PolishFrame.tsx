import { useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { useI18n } from '@/i18n';
import { HoverTipLayer, QUiLabelsProvider, type QUiLabels } from '@/ui';
import styles from './polish.module.css';
import { POLISH_TOPICS, polishAttribute, type PolishRoom } from './topic';

/** What a frame shows. The page posts a new one as `{ polishView }` when the owner switches. */
export interface PolishFrameView extends PolishRoom {
  /** One candidate, with its attribute on `<html>`; `null` shows every candidate in cells. */
  candidate: string | null;
}

function viewFromUrl(): PolishFrameView {
  const params = new URLSearchParams(window.location.search);
  return {
    theme: params.get('theme') === 'dark' ? 'dark' : 'light',
    accent: params.get('accent') ?? 'garnet',
    candidate: params.get('v'),
  };
}

/** The frame's view: its URL first, then whatever the page posts, so a switch needs no reload. */
function usePolishFrameView(): PolishFrameView {
  const [view, setView] = useState(viewFromUrl);
  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      if (event.origin !== window.location.origin) return;
      const next = (event.data as { polishView?: Partial<PolishFrameView> } | null)?.polishView;
      if (!next) return;
      setView({
        theme: next.theme === 'dark' ? 'dark' : 'light',
        accent: typeof next.accent === 'string' ? next.accent : 'garnet',
        candidate: typeof next.candidate === 'string' ? next.candidate : null,
      });
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, []);
  return view;
}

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
  const topicId = useMemo(() => new URLSearchParams(window.location.search).get('frame'), []);
  const topic = POLISH_TOPICS.find((item) => item.id === topicId);
  const { theme, accent, candidate: only } = usePolishFrameView();

  const locked = useMemo(
    () => ({
      'data-theme': theme,
      'data-accent': accent === 'garnet' ? null : accent,
      ...(topic ? { [polishAttribute(topic.id)]: only && only !== 'a' ? only : null } : {}),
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

  if (!topic?.render) return null;
  const render = topic.render;
  const single = topic.candidates.find((c) => c.id === only);

  return (
    <QUiLabelsProvider value={uiLabels}>
      {single ? (
        <div className={styles.frameSingle}>{render(single)}</div>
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
              <div {...{ [polishAttribute(topic.id)]: candidate.id }}>{render(candidate)}</div>
            </section>
          ))}
        </div>
      )}
      <HoverTipLayer />
    </QUiLabelsProvider>
  );
}
