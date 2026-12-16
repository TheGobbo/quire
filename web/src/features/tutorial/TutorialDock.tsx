import { type RefObject, useEffect, useLayoutEffect, useRef } from 'react';
import { useI18n } from '@/i18n';
import { useTopLayer } from '@/ui';
import { useTutorial } from './TutorialRuntime';
import { GuideBody, PinCard } from './tutorialView';
import styles from './Tutorial.module.css';

export { TutorialToggle } from './TutorialToggle';

/**
 * Keeps `--q-guide-lane` at the rail column's width while `on`, so centred dialogs open beside
 * the rail instead of under it.
 */
function usePublishedLane(slotRef: RefObject<HTMLElement | null>, on: boolean) {
  useLayoutEffect(() => {
    const slot = slotRef.current;
    if (!on || !slot) return;
    const root = document.documentElement;
    const publish = () => root.style.setProperty('--q-guide-lane', `${slot.offsetWidth}px`);
    publish();
    const observer = new ResizeObserver(publish);
    observer.observe(slot);
    return () => {
      observer.disconnect();
      root.style.removeProperty('--q-guide-lane');
    };
  }, [slotRef, on]);
}

/**
 * While `lit`, pins the rail at its column's place on screen. In the top layer it is no longer
 * laid out by the column, so it takes the column's box as fixed geometry.
 */
function useLitFrame(
  slotRef: RefObject<HTMLElement | null>,
  railRef: RefObject<HTMLElement | null>,
  lit: boolean,
) {
  useLayoutEffect(() => {
    const slot = slotRef.current;
    const rail = railRef.current;
    if (!lit || !slot || !rail) return;
    const place = () => {
      const r = slot.getBoundingClientRect();
      rail.style.top = `${r.top}px`;
      rail.style.left = `${r.left}px`;
      rail.style.width = `${r.width}px`;
      rail.style.height = `${r.height}px`;
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(slot);
    window.addEventListener('resize', place);
    return () => {
      observer.disconnect();
      window.removeEventListener('resize', place);
      for (const prop of ['top', 'left', 'width', 'height'] as const) rail.style.removeProperty(prop);
    };
  }, [slotRef, railRef, lit]);
}

/**
 * The tutorial rail: a column right of the workspace, between the ribbon and the status bar.
 * Beside an open dialog it stays lit above the backdrop; under a dialog too narrow to share the
 * window it folds away but keeps its column, so the book behind does not reflow.
 */
export function TutorialRail() {
  const { t } = useI18n();
  const { placement, state, actions, fold, notifySurfaceMount } = useTutorial();
  const slotRef = useRef<HTMLDivElement | null>(null);
  const railRef = useRef<HTMLElement | null>(null);
  const shown = placement.surface === 'rail';
  const lit = shown && placement.lit;
  usePublishedLane(slotRef, shown && placement.lane);
  useLitFrame(slotRef, railRef, lit);
  useTopLayer(railRef, lit, 0);
  useEffect(() => {
    if (shown) notifySurfaceMount();
  }, [shown, notifySurfaceMount]);
  if (!shown && !placement.railSlot) return null;
  return (
    <div ref={slotRef} className={styles.railSlot}>
      {shown && (
        <aside
          ref={railRef}
          className={styles.rail}
          data-lit={lit ? '' : undefined}
          role="region"
          aria-label={t('file.tutorialBook')}
          data-tutorial-guide=""
          data-tutorial-dock=""
          data-testid="tutorial-dock"
          data-q-persistent-overlay=""
        >
          <GuideBody state={state} actions={actions} onFold={fold} />
        </aside>
      )}
    </div>
  );
}

/** Phone: the same guide body, as a sheet above the status bar. */
export function TutorialPhoneDock() {
  const { t } = useI18n();
  const { placement, state, actions, fold, notifySurfaceMount } = useTutorial();
  const shown = placement.surface === 'phoneDock';
  useEffect(() => {
    if (shown) notifySurfaceMount();
  }, [shown, notifySurfaceMount]);
  if (!shown) return null;
  return (
    <section
      className={styles.phoneDock}
      aria-label={t('file.tutorialBook')}
      data-tutorial-guide=""
      data-tutorial-dock=""
      data-testid="tutorial-dock"
      data-q-toast-clear=""
    >
      <GuideBody state={state} actions={actions} onFold={fold} inlineTitle />
    </section>
  );
}

/**
 * The compact guide pinned at the top of the Craft Inspector column, so the
 * guide and the inspector share one right-hand rail.
 */
export function TutorialPin() {
  const { t } = useI18n();
  const { placement, state, actions, notifySurfaceMount, setShortInspector } = useTutorial();
  const pinRef = useRef<HTMLElement | null>(null);
  const shown = placement.surface === 'pin';
  // Resizing the chapter pane can stack the inspector without resizing the window.
  // Use the strip up to the stacked dock's 320px ceiling, including short landscape docks.
  useLayoutEffect(() => {
    const dock = pinRef.current?.parentElement;
    if (!dock) return;
    const measure = () => setShortInspector(dock.clientHeight <= 320);
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(dock);
    return () => {
      observer.disconnect();
      setShortInspector(false);
    };
  }, [setShortInspector]);
  useEffect(() => {
    if (shown) notifySurfaceMount();
  }, [shown, notifySurfaceMount]);
  if (!shown) return null;
  return (
    <section ref={pinRef} className={styles.pin} aria-label={t('file.tutorialBook')} data-tutorial-guide="" data-testid="tutorial-pin">
      <PinCard state={state} actions={actions} />
    </section>
  );
}
