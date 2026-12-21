import { Popover, PopoverContent, PopoverTrigger } from '@ui-sdk/react/popover';
import type { ReactNode } from 'react';
import { ChevronDown } from './icons';
import buttonStyles from './buttons.module.css';
import inputStyles from './inputs.module.css';

interface QPopoverProps {
  label: string;
  trigger: ReactNode;
  children: ReactNode;
  disabled?: boolean;
  active?: boolean;
  testId?: string;
}

/** A compact panel of controls. An outside press dismisses it without activating the page behind it. */
export function QPopover({ label, trigger, children, disabled, active, testId }: QPopoverProps) {
  return (
    <Popover modal>
      <PopoverTrigger
        disabled={disabled}
        focusableWhenDisabled
        aria-label={label}
        data-q-tip={label}
        data-q-slot="button"
        data-q-variant="ghost"
        data-active={active || undefined}
        data-testid={testId}
        className={`${buttonStyles.btn} ${buttonStyles['btn-xs']} ${buttonStyles['btn-ghost']} ${buttonStyles.popoverTrigger}`}
      >
        {trigger}
        <ChevronDown aria-hidden="true" />
      </PopoverTrigger>
      <PopoverContent data-q-slot="popover" aria-label={label} className={inputStyles.menuContent}>
        {children}
      </PopoverContent>
    </Popover>
  );
}
