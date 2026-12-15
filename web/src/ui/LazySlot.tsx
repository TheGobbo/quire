import { Component, type ErrorInfo, type ReactNode, Suspense } from 'react';
import { useUiLabels } from './labels';
import { QDialog } from './QOverlays';
import { QBusyCard } from './QBusyCard';
import { useDelayedPending } from './useDelayedPending';

export type LazySlotResetKey = string | number | boolean | null | undefined;

export interface LazySlotProps {
  children: ReactNode;
  fallback?: ReactNode;
  errorFallback?: ReactNode;
  resetKey?: LazySlotResetKey;
  onError?: (error: unknown) => void;
}

interface LazySlotState {
  hasError: boolean;
  lastResetKey: LazySlotResetKey;
}

/**
 * Local error and suspense boundary for lazily loaded UI chunks. Keeps a failed chunk load
 * (offline navigation or stale deploy hash) from crashing the top-level error boundary or losing
 * the open book, and resets automatically whenever `resetKey` changes.
 */
export class LazySlot extends Component<LazySlotProps, LazySlotState> {
  override state: LazySlotState = {
    hasError: false,
    lastResetKey: this.props.resetKey,
  };

  static getDerivedStateFromError(): Partial<LazySlotState> {
    return { hasError: true };
  }

  static getDerivedStateFromProps(
    props: LazySlotProps,
    state: LazySlotState,
  ): LazySlotState | null {
    if (!Object.is(props.resetKey, state.lastResetKey)) {
      return { hasError: false, lastResetKey: props.resetKey };
    }
    return null;
  }

  override componentDidCatch(error: Error, _info: ErrorInfo): void {
    this.props.onError?.(error);
  }

  override render(): ReactNode {
    if (this.state.hasError) {
      return this.props.errorFallback ?? null;
    }
    return <Suspense fallback={this.props.fallback ?? null}>{this.props.children}</Suspense>;
  }
}

interface LoadingDialogProps {
  title: string;
  onClose: () => void;
}

function LoadingDialog({ title, onClose }: LoadingDialogProps) {
  const { loading } = useUiLabels();
  const showCard = useDelayedPending(true);
  return (
    <QDialog
      open
      size="sm"
      title={title}
      description={showCard ? undefined : loading}
      deferContent={!showCard}
      bodyLayout="fill"
      testId="loading-dialog"
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <div aria-busy="true">{showCard && <QBusyCard label={loading} timed />}</div>
    </QDialog>
  );
}

type LazyDialogSlotProps = LoadingDialogProps & Pick<LazySlotProps, 'children' | 'resetKey' | 'onError'>;

/** Own focus, Escape, Back and file drops from the first request, even on a cold import. */
export function LazyDialogSlot({ children, resetKey, onError, ...dialog }: LazyDialogSlotProps) {
  return (
    <LazySlot
      resetKey={resetKey}
      onError={(error) => {
        dialog.onClose();
        onError?.(error);
      }}
      fallback={<LoadingDialog {...dialog} />}
    >
      {children}
    </LazySlot>
  );
}
