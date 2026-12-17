import { type RefObject, useCallback, useEffect, useLayoutEffect, useRef } from 'react';
import { useI18n } from '@/i18n';
import { useTopLayer } from '@/ui';
import { FinishDialogCandidate } from './FinishDialogCandidate';
import { TutorialBurst } from './TutorialBurst';
import { TutorialPhoneDock } from './TutorialDock';
import { TutorialRing } from './TutorialRing';
import { useTutorial } from './TutorialRuntime';
import { GuideBody, StripBar } from './tutorialView';
import styles from './Tutorial.module.css';

/**
 * Keeps `--q-guide-dock-bottom` at the strip's height while `on`, so full-screen dialogs and
 * sheets end above it.
 */
function usePublishedDockBottom(ref: RefObject<HTMLElement | null>, on: boolean) {
  const publish = useCallback(() => {
    const el = ref.current;
    if (!on || !el) return;
    const style = document.documentElement.style;
    const height = `${el.offsetHeight}px`;
    if (style.getPropertyValue('--q-guide-dock-bottom') !== height) {
      style.setProperty('--q-guide-dock-bottom', height);
    }
  }, [ref, on]);

  // A result can wrap onto more lines. Reserve its space before the sheet scrolls to
  // the changed rows next frame. ResizeObserver runs after that scroll.
  useLayoutEffect(publish);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!on || !el) return;
    const observer = new ResizeObserver(publish);
    observer.observe(el);
    return () => {
      observer.disconnect();
      document.documentElement.style.removeProperty('--q-guide-dock-bottom');
    };
  }, [ref, on, publish]);
}

/**
 * The one-line guide. In the page it sits above the status bar; at the foot of an open dialog
 * or full-screen sheet it moves to the top layer. Expand raises the full guide above it.
 */
function TutorialStrip({ layered }: { layered: boolean }) {
  const { t } = useI18n();
  const { state, actions, phone, expanded, expand, notifySurfaceMount } = useTutorial();
  const ref = useRef<HTMLDivElement | null>(null);
  useTopLayer(ref, layered, 0);
  usePublishedDockBottom(ref, layered);
  useEffect(() => {
    notifySurfaceMount();
  }, [expanded, notifySurfaceMount]);
  return (
    <div
      ref={ref}
      className={styles.strip}
      data-layered={layered ? '' : undefined}
      data-phone={phone ? '' : undefined}
      role="region"
      aria-label={t('file.tutorialBook')}
      data-tutorial-guide=""
      data-tutorial-strip=""
      data-testid="tutorial-strip"
      data-q-persistent-overlay={layered ? '' : undefined}
      data-q-toast-clear=""
    >
      <StripBar
        state={state}
        actions={actions}
        phone={phone}
        expanded={expanded}
        onExpand={expand}
        sheet={
          expanded ? (
            <div className={styles.sheet} data-tutorial-guide="" data-tutorial-dock="" data-testid="tutorial-dock">
              <GuideBody state={state} actions={actions} />
            </div>
          ) : undefined
        }
      />
    </div>
  );
}

/**
 * The guide's place in the page under the workspace: the phone dock, the strip, or the strip's
 * empty line while the strip itself shows at a dialog's foot.
 */
export function TutorialBottom() {
  const { placement, phone } = useTutorial();
  if (placement.surface === 'phoneDock') return <TutorialPhoneDock />;
  if (placement.surface === 'strip' && !placement.stripLayer) return <TutorialStrip layered={false} />;
  if (placement.stripSpacer) {
    return <div className={styles.stripSpacer} data-phone={phone ? '' : undefined} aria-hidden="true" />;
  }
  return null;
}

/**
 * Hosted inside the always-mounted `tutorial-layer-host` container so open dialogs keep it usable:
 * the ring, the strip at a dialog's foot and the finish celebration.
 */
export function TutorialLayer() {
  const { placement, burst, endBurst, notifySurfaceMount } = useTutorial();
  useEffect(() => {
    notifySurfaceMount();
  }, [notifySurfaceMount]);
  return (
    <>
      <TutorialRing />
      {burst !== null && <TutorialBurst key={burst} onDone={endBurst} />}
      {/* data-polish-tutorial-finish hook */}
      {import.meta.env.DEV && <FinishDialogCandidate />}
      {placement.surface === 'strip' && placement.stripLayer && <TutorialStrip layered />}
    </>
  );
}
