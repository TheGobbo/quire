import { Component, type ErrorInfo, type ReactNode, Suspense } from 'react';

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
