import { useEffect, useState, type ReactNode } from 'react';
import { humanizeError } from '@/client/humanizeError';
import type { StructureReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow } from '@/state/studioStore';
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
  const { structure, projectGen, client } = useStudioShallow((s) => ({
    structure: source ?? s.structure,
    projectGen: s.projectGen,
    client: s.client,
  }));
  const [loaded, setLoaded] = useState<{
    gen: number;
    version: number;
    report?: StructureReport;
    error?: unknown;
  } | null>(null);
  const total = structure?.tree_truncated ? structure.total_nodes : 0;
  const version = structure?.state_version;
  useEffect(() => {
    if (!total || !client || version === undefined) return;
    let live = true;
    client.inspectStructure(0, total + 1).then(
      (report) => {
        if (live) setLoaded({ gen: projectGen, version, report });
      },
      (error: unknown) => {
        if (live) setLoaded({ gen: projectGen, version, error });
      },
    );
    return () => {
      live = false;
    };
  }, [client, projectGen, version, total]);

  const full = loaded?.gen === projectGen && loaded.version === version ? loaded : null;
  const report = structure?.tree_truncated ? full?.report : structure;
  const visible = useDelayedPending(Boolean(structure && !report && !full?.error), BUSY_CARD_DELAY_MS);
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
      {full?.error ? (
        <div className={styles.statusError} role="alert" data-testid={`${testId}-load-error`}>
          <TriangleAlert size={13} aria-hidden="true" />
          <span>{humanizeError(full.error, t).message}</span>
        </div>
      ) : (
        <div className={styles.loadingStage} data-testid={`${testId}-loading`}>
          {visible && <QBusyCard label={t('pane.loadingChapters')} timed />}
        </div>
      )}
    </QDialog>
  );
}
