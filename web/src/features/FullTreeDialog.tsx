import type { ReactNode } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type { StructureReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useFullTree } from './useFullTree';
import { BUSY_CARD_DELAY_MS, QBusyCard, QDialog, type QDialogProps, useDelayedPending } from '@/ui';
import { TriangleAlert } from '@/ui/icons';
import styles from './FullTreeDialog.module.css';

interface FullTreeDialogProps {
  /** Pin the chapter order for a draft whose split points are positions in this tree. */
  source?: StructureReport;
  title: string;
  testId: string;
  size?: QDialogProps['size'];
  onClose: () => void;
  children: (structure: StructureReport) => ReactNode;
}

/** Read the whole tree for this dialog only. Cancel keeps the sidebar's loaded window intact. */
export function FullTreeDialog({ source, title, testId, size, onClose, children }: FullTreeDialogProps) {
  const { t } = useI18n();
  const { structure, report, error } = useFullTree(source);
  const visible = useDelayedPending(Boolean(structure && !report && !error), BUSY_CARD_DELAY_MS);
  if (!structure) return null;
  if (report) return children(report);
  return (
    <QDialog
      bodyLayout="fill"
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={title}
      size={size}
      testId={`${testId}-dialog`}
    >
      {error ? (
        <div className={styles.statusError} role="alert" data-testid={`${testId}-load-error`}>
          <TriangleAlert size={13} aria-hidden="true" />
          <span>{humanizeError(error, t).message}</span>
        </div>
      ) : (
        <div className={styles.loadingStage} aria-busy="true" data-testid={`${testId}-loading`}>
          {visible && <QBusyCard label={t('pane.loadingChapters')} timed />}
        </div>
      )}
    </QDialog>
  );
}
