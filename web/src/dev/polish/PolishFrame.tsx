import { useEffect, useLayoutEffect, useMemo, useState } from 'react';
import { useI18n } from '@/i18n';
import { HoverTipLayer, QUiLabelsProvider, type QUiLabels } from '@/ui';
import styles from './polish.module.css';
import {
  lockPolishRoot,
  parsePolishView,
  POLISH_TOPICS,
  polishAttribute,
  polishRootAttributes,
  type PolishFrameView,
} from './topic';

/** The frame's view: its URL first, then whatever the board posts, so a switch needs no reload. */
function usePolishFrameView(): PolishFrameView {
  const [view, setView] = useState<PolishFrameView>(() => {
    const params = new URLSearchParams(window.location.search);
    return parsePolishView({
      theme: params.get('theme'),
      accent: params.get('accent'),
      candidate: params.get('v'),
    })!;
  });
  useEffect(() => {
    const onMessage = (event: MessageEvent) => {
      if (event.origin !== window.location.origin) return;
      const next = parsePolishView((event.data as { polishView?: unknown } | null)?.polishView);
      if (next) setView(next);
    };
    window.addEventListener('message', onMessage);
    return () => window.removeEventListener('message', onMessage);
  }, []);
  return view;
}

/** One document of the polish page: a topic's specimen in one theme and accent. */
export function PolishFrame() {
  const { t } = useI18n();
  const topicId = useMemo(() => new URLSearchParams(window.location.search).get('frame'), []);
  const topic = POLISH_TOPICS.find((item) => item.id === topicId);
  const view = usePolishFrameView();
  const only = view.candidate;
  const topicKey = topic?.id ?? null;
  useLayoutEffect(() => lockPolishRoot(polishRootAttributes(topicKey, view)), [topicKey, view]);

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
          style={{ gridTemplateColumns: `repeat(auto-fill, minmax(min(100%, ${topic.cellMinWidth ?? 300}px), 1fr))` }}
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
