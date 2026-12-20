import React from 'react';
import styles from './buttons.module.css';

export interface QBadgedIconProps {
  icon: React.ReactNode;
  /** Shown in the corner when above zero. Say what it counts in the button's tip or label. */
  count: number;
  /** `warn` when the count is a problem to fix; `accent` when it is only a count. */
  tone?: 'warn' | 'accent';
  /** A small accent dot in place of a zero count: the command is worth a look. Say why in its tip. */
  dot?: boolean;
  testId?: string;
}

/** A ribbon command icon with a small count in its top corner, like an inbox badge. */
export function QBadgedIcon({ icon, count, tone = 'warn', dot = false, testId }: QBadgedIconProps) {
  return (
    <span className={styles.badgedIcon}>
      {icon}
      {dot && count <= 0 && <span className={styles.iconDot} aria-hidden="true" data-testid={testId} />}
      {count > 0 && (
        <span
          className={`${styles.iconCountBadge} ${tone === 'accent' ? styles.iconCountBadgeAccent : ''}`}
          aria-hidden="true"
          data-testid={testId}
        >
          {count > 99 ? '99+' : count}
        </span>
      )}
    </span>
  );
}
