import { useCallback, useEffect, useRef } from 'react';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
import { modalDialogOpen, QButton } from '@/ui';
import { Ruler, X } from '@/ui/icons';
import { InspectorBody } from './InspectorBody';
import styles from './Inspector.module.css';

/**
 * Craft Inspector right-hand workspace dock (`Variant A`, `DA-10`).
 * Shares the single right-hand workspace slot with EditToolPanel and mounts pure `InspectorBody`.
 */
export function CraftInspectorDock() {
  const { t } = useI18n();
  const { structure, inspectorOpen, compileState, structuralBusy, setInspectorOpen } =
    useStudioShallow((s) => ({
      structure: s.structure,
      inspectorOpen: s.inspectorOpen,
      compileState: s.compileState,
      structuralBusy: s.structuralBusy,
      setInspectorOpen: s.setInspectorOpen,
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

  // Unified Escape order: last (yields to popups, drags, modal dialogs, mobile left drawer, block editor).
  useEffect(() => {
    if (!inspectorOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      if (modalDialogOpen(e)) return;
      if (document.querySelector('[data-testid="left-pane-backdrop"]')) return;
      const active = document.activeElement;
      if (
        active instanceof HTMLElement &&
        active.closest('[data-testid="block-editor-textarea"], [data-q-block-editor]')
      ) {
        return;
      }
      e.preventDefault();
      closeDock();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [inspectorOpen, closeDock]);

  if (!structure || !inspectorOpen) return null;

  const isBusy = compileState === 'compiling' || structuralBusy;

  return (
    <aside
      className={styles.dock}
      data-testid="craft-inspector"
      aria-label={t('status.inspectorToggle')}
      aria-busy={isBusy ? true : undefined}
    >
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
      <InspectorBody />
    </aside>
  );
}
