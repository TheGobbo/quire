import React from 'react';
import { QButton } from './QButton';
import { QSegmentedControl, type QSegmentedOption } from './QToggles';
import { PREVIEW_SPINNER_DELAY_MS, useDelayedPending } from './useDelayedPending';
import styles from './overlays.module.css';

export { PREVIEW_SPINNER_DELAY_MS };

/** Replaces unusable geometry in the same stage without closing the editor. */
export function QPreviewError({ message, retryLabel, onRetry, testId }: {
  message: string;
  retryLabel: string;
  onRetry: () => void;
  testId?: string;
}) {
  return (
    <div className={styles.previewError} data-testid={testId}>
      <span role="alert">{message}</span>
      <QButton size="sm" variant="secondary" onClick={onRetry}>{retryLabel}</QButton>
    </div>
  );
}

export interface QPendingSpinnerProps {
  /** True while an async preview or dry-run reply is in flight. */
  pending: boolean;
  /** Accessible label for the spinner status region. */
  label?: string;
  /** Framed stage chip, icon only, or an inline spinner with visible text. */
  variant?: 'chip' | 'compact' | 'inline';
  /** Keep the original action visible until the delayed spinner takes its place. */
  fallback?: React.ReactNode;
  testId?: string;
  className?: string;
}

/**
 * Shared delayed pending spinner (`DA-10`): waits `PREVIEW_SPINNER_DELAY_MS` (400ms) before
 * appearing so fast replies never flicker, and uses the single shared `q-spin` animation.
 */
export function QPendingSpinner({
  pending,
  label,
  variant = 'chip',
  fallback,
  testId,
  className,
}: QPendingSpinnerProps) {
  const showSpinner = useDelayedPending(pending);
  if (!showSpinner) return fallback ?? null;

  if (variant !== 'chip') {
    return (
      <span
        data-q-slot="pending-spinner"
        className={`${styles.previewSpinnerCompactWrap} ${className ?? ''}`}
        role={label ? 'status' : undefined}
        aria-label={label}
        data-testid={testId}
      >
        <span className={styles.previewSpinnerCompact} aria-hidden="true" />
        {variant === 'inline' && label}
      </span>
    );
  }

  return (
    <span
      className={`${styles.previewSpinnerChip} ${className ?? ''}`}
      role="status"
      aria-label={label}
      data-testid={testId}
    >
      <span className={styles.previewSpinner} aria-hidden="true" />
    </span>
  );
}

export interface QPreviewStageViewSwitch<T extends string = string> {
  value: T;
  onChange: (value: T) => void;
  options: readonly QSegmentedOption<T>[];
  ariaLabel: string;
  testId?: string;
  /** Option value whose item gets the dashed off-view link outline while hovered on another view. */
  linkedValue?: T | null;
}

export interface QPreviewStageProps<TView extends string = string> {
  /** Optional view switcher rendered at the start of the header row. */
  viewSwitch?: QPreviewStageViewSwitch<TView>;
  /** Optional custom content at the start of the header row (when not using `viewSwitch`). */
  headerStart?: React.ReactNode;
  /** Optional tools at the end of the header row (e.g. "Not to scale" chip, collapse button). */
  headerEnd?: React.ReactNode;
  /**
   * True while a preview reply is in flight. Sets `aria-busy="true"` immediately and shows a
   * corner spinner after 400ms with zero dimming or contrast drop.
   */
  pending?: boolean;
  /** Accessible label for the pending spinner region. */
  pendingLabel?: string;
  /** Corner inside the stage where the delayed spinner renders. */
  spinnerCorner?: 'top-end' | 'bottom-end';
  /** Optional status chip rendered beside the reserved corner spinner slot (e.g. "Not printed"). */
  cornerExtra?: React.ReactNode;
  /** Optional reserved status/reason/warning slot under the stage so layout never jumps. */
  reasonSlot?: React.ReactNode;
  /** Hide the stage body (e.g. collapsed preview on compact phones). */
  collapsed?: boolean;
  /** Wrap stage children in a uniform cream paper sheet carrying the Paper pool-of-light halo. */
  paper?: boolean;
  /** Mark the pane with `data-agent-watch=""` (default true) so `auditLayout` flags overlaps. */
  agentWatch?: boolean;
  testId?: string;
  stageTestId?: string;
  className?: string;
  stageClassName?: string;
  /** Event handlers and data attributes placed on the stage container (e.g. `stageHandlers` from `usePreviewLinks`). */
  stageProps?:
    | React.HTMLAttributes<HTMLDivElement>
    | (React.HTMLAttributes<HTMLDivElement> & { [key: `data-${string}`]: string | undefined });
  children: React.ReactNode;
}

/**
 * Shared fixed-height, non-shifting preview stage (`DA-10`):
 * - `data-agent-watch=""` so `auditLayout()` guards against overlays covering the preview.
 * - `aria-busy="true"` immediately while pending, with a 400ms delayed corner spinner and zero
 *   dimming/opacity drop on the figure.
 * - Optional view switcher, end tools ("Not to scale"), and reserved reason slot.
 */
export function QPreviewStage<TView extends string = string>({
  viewSwitch,
  headerStart,
  headerEnd,
  pending = false,
  pendingLabel,
  spinnerCorner = 'top-end',
  cornerExtra,
  reasonSlot,
  collapsed = false,
  paper = false,
  agentWatch = true,
  testId,
  stageTestId,
  className,
  stageClassName,
  stageProps,
  children,
}: QPreviewStageProps<TView>) {
  const showSpinner = useDelayedPending(pending);

  const hasHeader = Boolean(viewSwitch || headerStart || headerEnd);

  return (
    <div
      className={`${styles.previewPane} ${className ?? ''}`}
      data-testid={testId}
      data-q-slot="preview-pane"
      data-collapsed={collapsed ? 'true' : undefined}
      data-agent-watch={agentWatch ? '' : undefined}
    >
      {hasHeader && (
        <div className={styles.previewRow} data-q-slot="preview-row">
          <div className={styles.previewRowStart}>
            {viewSwitch ? (
              <QSegmentedControl
                value={viewSwitch.value}
                onChange={viewSwitch.onChange}
                options={viewSwitch.options}
                ariaLabel={viewSwitch.ariaLabel}
                testId={viewSwitch.testId}
                linkedValue={viewSwitch.linkedValue}
                labels="fit"
              />
            ) : (
              headerStart
            )}
          </div>
          {headerEnd && <div className={styles.previewTools}>{headerEnd}</div>}
        </div>
      )}
      {!collapsed && (
        <div
          {...stageProps}
          className={`${styles.previewStage} ${paper ? styles.previewStagePaper : ''} ${stageClassName ?? ''}`}
          data-testid={stageTestId}
          data-q-slot="preview-stage"
          aria-busy={pending ? true : undefined}
        >
          {paper ? (
            <div className={styles.previewPaper} data-q-slot="preview-paper">
              {children}
            </div>
          ) : (
            children
          )}
          <div
            className={`${styles.previewCorner} ${
              spinnerCorner === 'bottom-end' ? styles.previewCornerBottom : ''
            }`}
            data-q-slot="preview-corner"
            aria-hidden={!showSpinner && !cornerExtra ? 'true' : undefined}
          >
            <span className={styles.previewCornerSlot}>
              {showSpinner && (
                <span
                  className={styles.previewSpinnerChip}
                  role="status"
                  aria-label={pendingLabel}
                  data-testid="preview-pending-spinner"
                >
                  <span className={styles.previewSpinner} aria-hidden="true" />
                </span>
              )}
            </span>
            {cornerExtra}
          </div>
        </div>
      )}
      {!collapsed && reasonSlot !== undefined && (
        <div className={styles.previewReasonSlot} data-q-slot="preview-reason">
          {reasonSlot}
        </div>
      )}
    </div>
  );
}
