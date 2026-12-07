import { Component, createRef, type ReactNode } from 'react';
import styles from './QErrorBoundary.module.css';

export interface QErrorBoundaryLabels {
  title: string;
  body: string;
  reload: string;
  resetStorage: string;
  resetConfirmTitle: string;
  resetConfirmBody: string;
  resetConfirmAction: string;
  cancel: string;
}

export interface QErrorBoundaryProps {
  children: ReactNode;
  labels: QErrorBoundaryLabels;
  onResetStorage?: () => Promise<void> | void;
  onReload?: () => void;
}

interface QErrorBoundaryState {
  error: Error | null;
  confirmingReset: boolean;
  resetting: boolean;
}

export class QErrorBoundary extends Component<QErrorBoundaryProps, QErrorBoundaryState> {
  override state: QErrorBoundaryState = {
    error: null,
    confirmingReset: false,
    resetting: false,
  };

  static getDerivedStateFromError(error: Error): QErrorBoundaryState {
    return { error, confirmingReset: false, resetting: false };
  }

  private resetButtonRef = createRef<HTMLButtonElement>();
  private cancelButtonRef = createRef<HTMLButtonElement>();

  private reloadPage = () => {
    if (this.props.onReload) {
      this.props.onReload();
    } else {
      window.location.reload();
    }
  };

  private handleReload = () => {
    this.reloadPage();
  };

  private handleRequestReset = () => {
    this.setState({ confirmingReset: true }, () => {
      this.cancelButtonRef.current?.focus();
    });
  };

  private handleCancelReset = () => {
    this.setState({ confirmingReset: false }, () => {
      this.resetButtonRef.current?.focus();
    });
  };

  private handleConfirmReset = async () => {
    this.setState({ resetting: true });
    try {
      await this.props.onResetStorage?.();
    } catch {
      // Best-effort cleanup before reloading.
    }
    this.reloadPage();
  };

  override render(): ReactNode {
    if (!this.state.error) {
      return this.props.children;
    }
    const { labels, onResetStorage } = this.props;
    const { confirmingReset, resetting } = this.state;
    return (
      <div role="alert" data-testid="studio-error-boundary" className={styles.backdrop}>
        <div className={styles.card}>
          <h1 className={styles.title}>{labels.title}</h1>
          <p className={styles.body}>{labels.body}</p>
          <div className={styles.actions}>
            <button
              type="button"
              data-testid="error-boundary-reload"
              disabled={resetting}
              onClick={this.handleReload}
              className={`${styles.button} ${styles.primary}`}
            >
              {labels.reload}
            </button>
            {onResetStorage && !confirmingReset && (
              <button
                ref={this.resetButtonRef}
                type="button"
                data-testid="error-boundary-reset"
                disabled={resetting}
                onClick={this.handleRequestReset}
                className={`${styles.button} ${styles.secondary}`}
              >
                {labels.resetStorage}
              </button>
            )}
          </div>
          {onResetStorage && confirmingReset && (
            <div data-testid="error-boundary-reset-confirm" className={styles.confirmBox}>
              <h2 className={styles.confirmTitle}>{labels.resetConfirmTitle}</h2>
              <p className={styles.confirmBody}>{labels.resetConfirmBody}</p>
              <div className={styles.actions}>
                <button
                  type="button"
                  data-testid="error-boundary-reset-confirm-action"
                  disabled={resetting}
                  onClick={() => void this.handleConfirmReset()}
                  className={`${styles.button} ${styles.danger}`}
                >
                  {labels.resetConfirmAction}
                </button>
                <button
                  ref={this.cancelButtonRef}
                  type="button"
                  data-testid="error-boundary-reset-cancel"
                  disabled={resetting}
                  onClick={this.handleCancelReset}
                  className={`${styles.button} ${styles.secondary}`}
                >
                  {labels.cancel}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    );
  }
}
