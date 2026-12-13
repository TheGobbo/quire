import { lazy, type ReactNode, Suspense, useCallback, useEffect, useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { modalDialogOpen, QButton, QSheet, useBackDismiss, usePhoneLayout } from '@/ui';
import { Ruler, X } from '@/ui/icons';
import styles from './Inspector.module.css';

const InspectorBody = lazy(() =>
  import('./InspectorBody').then((m) => ({ default: m.InspectorBody })),
);

/**
 * Craft Inspector right-hand workspace dock on desktop/tablet/short-landscape and full-screen
 * `QSheet` on portrait phone (`DA-10`). Mounts the exact same `InspectorBody` in both shells.
 * `topSlot` sits above the dock header in the same 348px column (desktop only), so a guide that
 * shares the right rail never needs a second column beside the inspector.
 */
export function CraftInspectorDock({ topSlot }: { topSlot?: ReactNode }) {
  const { t } = useI18n();
  const isPhone = usePhoneLayout();
  const {
    structure,
    inspectorOpen,
    inspectorPeek,
    compileState,
    structuralBusy,
    setInspectorOpen,
    returnToInspectorFromPeek,
  } = useStudioShallow((s) => ({
    structure: s.structure,
    inspectorOpen: s.inspectorOpen,
    inspectorPeek: s.inspectorPeek,
    compileState: s.compileState,
    structuralBusy: s.structuralBusy,
    setInspectorOpen: s.setInspectorOpen,
    returnToInspectorFromPeek: s.returnToInspectorFromPeek,
  }));

  const openerRef = useRef<HTMLElement | null>(null);

  // Capture opener when transitioning closed -> open so closing returns focus cleanly.
  useEffect(() => {
    if (inspectorOpen) {
      const active = document.activeElement;
      openerRef.current = active instanceof HTMLElement ? active : null;
    }
  }, [inspectorOpen]);

  const closeDock = useCallback(() => {
    setInspectorOpen(false);
    window.requestAnimationFrame(() => {
      const target = openerRef.current;
      if (target && target.isConnected && target.getClientRects().length > 0) {
        target.focus();
      } else {
        document.querySelector<HTMLElement>('[data-testid="status-inspector-toggle"]')?.focus();
      }
    });
  }, [setInspectorOpen]);

  // Desktop Escape order: yields to popups, drags, modal dialogs, mobile left drawer, block editor.
  useEffect(() => {
    if (!inspectorOpen || isPhone) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      if (modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"], [data-testid="quick-find-bar"]')) {
        return;
      }
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      closeDock();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [inspectorOpen, isPhone, closeDock]);

  // Phone Peek: browser Back or Escape returns to the Craft Inspector sheet.
  const phonePeeking = Boolean(isPhone && structure && inspectorPeek !== null);
  useBackDismiss(phonePeeking, returnToInspectorFromPeek);

  useEffect(() => {
    if (!phonePeeking) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      returnToInspectorFromPeek();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [phonePeeking, returnToInspectorFromPeek]);

  if (!structure || !inspectorOpen) return null;

  const isBusy = compileState === 'compiling' || structuralBusy;

  if (isPhone) {
    return (
      <QSheet
        open={inspectorPeek === null}
        size="full"
        onOpenChange={(open) => {
          if (!open) closeDock();
        }}
        title={t('status.inspectorToggle')}
        icon={<Ruler size={16} aria-hidden="true" />}
        closeAriaLabel={t('inspector.closeAria')}
        closeTestId="craft-inspector-close"
        testId="craft-inspector"
        bodyScrollable={false}
      >
        <Suspense fallback={null}>
          <InspectorBody phoneMode />
        </Suspense>
      </QSheet>
    );
  }

  return (
    <aside
      className={styles.dock}
      data-testid="craft-inspector"
      aria-label={t('status.inspectorToggle')}
      aria-busy={isBusy ? true : undefined}
    >
      {topSlot}
      <div className={styles.dockHeader}>
        <div className={styles.dockHeaderTitle}>
          <Ruler size={16} aria-hidden="true" />
          <h2 className={styles.dockTitle}>{t('status.inspectorToggle')}</h2>
        </div>
        <QButton
          variant="ghost"
          size="xs"
          icon={<X size={14} />}
          ariaLabel={t('inspector.closeAria')}
          title={t('common.close')}
          testId="craft-inspector-close"
          onClick={closeDock}
        />
      </div>
      <Suspense fallback={null}>
        <InspectorBody />
      </Suspense>
    </aside>
  );
}
