import React from 'react';
import styles from './ui.module.css';

export interface QBadgedIconProps {
  icon: React.ReactNode;
  /** Shown in the corner when above zero. Say what it counts in the button's tip or label. */
  count: number;
  testId?: string;
}

/** A ribbon command icon with a small count in its top corner, like an inbox badge. */
export function QBadgedIcon({ icon, count, testId }: QBadgedIconProps) {
  return (
    <span className={styles.badgedIcon}>
      {icon}
      {count > 0 && (
        <span className={styles.iconCountBadge} aria-hidden="true" data-testid={testId}>
          {count > 99 ? '99+' : count}
        </span>
      )}
    </span>
  );
}
