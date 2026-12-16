import { useLayoutEffect, useRef } from 'react';
import { useI18n } from '@/i18n';
import { BookOpen, FileEdit, Layers } from '@/ui/icons';
import styles from './Tutorial.module.css';

export type Orientation = 'intro' | 'map' | null;

export function OrientationCard({ stage, touch, suspended }: {
  stage: NonNullable<Orientation>;
  touch: boolean;
  suspended: boolean;
}) {
  const { t } = useI18n();
  const card = useRef<HTMLDivElement>(null);

  // Only the illuminated guide takes input. Do not change a sibling already owned by a modal.
  useLayoutEffect(() => {
    if (suspended) return;
    const guide = card.current?.closest('[data-tutorial-guide]');
    const shell = guide?.closest('[data-quire-studio]');
    if (!guide || !shell) return;
    const background: HTMLElement[] = [];
    for (let el: Element = guide; el !== shell && el.parentElement; el = el.parentElement) {
      for (const sibling of el.parentElement.children) {
        if (sibling instanceof HTMLElement && sibling !== el && !sibling.inert) {
          sibling.inert = true;
          background.push(sibling);
        }
      }
    }
    return () => { for (const el of background) el.inert = false; };
  }, [suspended]);

  return (
    <div ref={card} data-q-modal-shortcuts="" data-testid="tutorial-orientation" data-stage={stage} aria-live="polite">
      {stage === 'intro' ? (
        <p className={styles.text}>{t(touch ? 'tutorial.intro.touch' : 'tutorial.intro.body')}</p>
      ) : (
        <dl className={styles.views}>
          <div><dt><FileEdit />{t('topbar.viewEdit')}</dt><dd>{t('tutorial.views.text')}</dd></div>
          <div><dt><BookOpen />{t('topbar.viewSpread')}</dt><dd>{t('tutorial.views.spread')}</dd></div>
          <div><dt><Layers />{t('topbar.viewImposed')}</dt><dd>{t('tutorial.views.sheets')}</dd></div>
        </dl>
      )}
    </div>
  );
}
