import type { ContractBounds, LayoutSpec, TypographyPatch } from '@/client/types';
import type { useI18n } from '@/i18n';
import type { QSelectOption } from '@/ui';
import type { BookPreviewLink } from './bookOptionsModel';
import styles from './BookOptions.module.css';

/** What every Book Options section receives from the body shell. */
export interface BookOptionsSectionProps {
  layout: LayoutSpec;
  bounds: ContractBounds['layout'];
  /** Shows the view that owns `link` (when the setting has one), then sends the patch. */
  apply: (link: BookPreviewLink | null, patch: TypographyPatch) => void;
  /** Shows the view that owns `link` (while a typed draft is not yet sent). */
  follow: (link: BookPreviewLink) => void;
  /** Field wrapper attributes tying a control to its preview part. */
  linkProps: (link: BookPreviewLink, target?: boolean) => {
    className: string;
    'data-link': BookPreviewLink;
    'data-link-target': '' | undefined;
  };
}

export type Translate = ReturnType<typeof useI18n>['t'];

/** Sentinel option value for "no font set" (the body font prints). */
export const MATCH_BODY = '__body__';

/** Font options led by Match body font, keeping a stored family that is not loaded. */
export function fontOptions(
  fontFamilies: readonly string[],
  current: string | null | undefined,
  t: Translate,
): QSelectOption[] {
  return [
    { value: MATCH_BODY, label: t('bookOpt.matchBodyFont') },
    ...fontFamilies.map((f) => ({ value: f, label: f })),
    ...(current && !fontFamilies.includes(current) ? [{ value: current, label: current }] : []),
  ];
}

/** Short muted reason beside or under a control; the hover tip says why. */
export function FieldReason({
  text,
  tip,
  testId,
  tone = 'muted',
}: {
  text: string;
  tip?: string;
  testId?: string;
  tone?: 'muted' | 'warn';
}) {
  return (
    <span
      className={styles.fieldReason}
      role="note"
      tabIndex={tip ? 0 : undefined}
      data-q-tip={tip}
      data-tone={tone === 'warn' ? 'warn' : undefined}
      data-testid={testId}
    >
      {text}
    </span>
  );
}
