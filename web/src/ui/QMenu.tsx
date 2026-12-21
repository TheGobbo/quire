import { Menu, MenuContent, MenuItem, MenuTrigger } from '@ui-sdk/react/menu';
import type { ReactNode } from 'react';
import type { QButtonSize } from './QButton';
import buttonStyles from './buttons.module.css';
import styles from './inputs.module.css';

export interface QMenuItem<T extends string = string> {
  value: T;
  label: string;
  /**
   * A second line under the label, such as why the item cannot run: hover tips stay hidden while
   * a menu is open, so the reason has to be in the item.
   */
  detail?: string;
  disabled?: boolean;
  testId?: string;
}

export interface QMenuProps<T extends string = string> {
  items: readonly QMenuItem<T>[];
  onAction: (value: T) => void;
  icon?: ReactNode;
  children?: ReactNode;
  variant?: 'ghost' | 'secondary';
  size?: QButtonSize;
  ariaLabel?: string;
  /** The trigger's tip; while `disabled` it says why, since the trigger stays focusable. */
  title?: string;
  disabled?: boolean;
  testId?: string;
  /** Extra trigger class, such as one that shows the trigger only on row hover. */
  triggerClassName?: string;
  /** Runs as the menu opens or closes, so a caller can build `items` only when it opens. */
  onOpenChange?: (open: boolean) => void;
}

/**
 * A button that opens a short list of actions. The menu handles focus, arrow keys, typeahead,
 * Escape and outside presses, and returns focus to the trigger when it closes.
 *
 * Import it from this module, not from `@/ui`: everything the barrel reaches loads on the first
 * visit, and the SDK menu would come with it for views that load later.
 */
export function QMenu<T extends string = string>({
  items,
  onAction,
  icon,
  children,
  variant = 'ghost',
  size = 'sm',
  ariaLabel,
  title,
  disabled = false,
  testId,
  triggerClassName,
  onOpenChange,
}: QMenuProps<T>) {
  const triggerClass = [
    buttonStyles.btn,
    buttonStyles[`btn-${size}`],
    buttonStyles[`btn-${variant}`],
    children === undefined && icon ? buttonStyles['btn-iconOnly'] : '',
    triggerClassName,
  ]
    .filter(Boolean)
    .join(' ');
  return (
    <Menu onAction={(value) => onAction(value as T)} onOpenChange={onOpenChange && ((open) => onOpenChange(open))}>
      <MenuTrigger
        disabled={disabled}
        focusableWhenDisabled
        aria-label={ariaLabel}
        data-q-tip={title || undefined}
        data-q-slot="button"
        data-q-variant={variant}
        data-testid={testId}
        className={triggerClass}
      >
        {icon}
        {children}
      </MenuTrigger>
      <MenuContent className={styles.menuContent} sideOffset={4} align="end">
        {items.map((item) => (
          <MenuItem
            key={item.value}
            value={item.value}
            label={item.label}
            disabled={item.disabled}
            className={styles.menuItem}
            data-testid={item.testId}
          >
            <span>{item.label}</span>
            {item.detail && <span className={styles.menuItemDetail}>{item.detail}</span>}
          </MenuItem>
        ))}
      </MenuContent>
    </Menu>
  );
}
