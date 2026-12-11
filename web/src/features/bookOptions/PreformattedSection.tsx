import type { LayoutSpec } from '@/client/types';
import { useI18n } from '@/i18n';
import { type OptionsSectionDef, QOptionsSheet } from '@/ui';
import { Code2 } from '@/ui/icons';
import { type BookOptionsSectionProps, fontOptions, MATCH_BODY } from './sectionKit';

export interface PreformattedSectionProps extends Pick<BookOptionsSectionProps, 'layout' | 'apply'> {
  fontFamilies: string[];
}

type PreformattedValues = Pick<LayoutSpec, 'monospace_font'>;

/** The monospace font for preformatted text. The preview prints none, so it says so. */
export function PreformattedSection({ layout, apply, fontFamilies }: PreformattedSectionProps) {
  const { t } = useI18n();

  const section: OptionsSectionDef<PreformattedValues> = {
    id: 'preformatted',
    label: t('bookOpt.sectionPreformatted'),
    icon: <Code2 size={15} aria-hidden="true" />,
    layout: 'grid',
    items: [
      {
        id: 'monospace_font',
        label: t('bookOpt.monospaceFont'),
        title: t('bookOpt.monospaceFontHint'),
        control: 'select',
        nullOptionValue: MATCH_BODY,
        testId: 'select-code-font',
        options: (v) => fontOptions(fontFamilies, v.monospace_font, t),
        notePlacement: 'beside',
        note: (v) => [
          ...(!v.monospace_font
            ? [
                {
                  text: t('bookOpt.monospaceColumnsWarn'),
                  tip: t('bookOpt.monospaceColumnsWarnTip'),
                  tone: 'warn' as const,
                  testId: 'book-opt-reason-monospace-columns',
                },
              ]
            : []),
          {
            text: t('bookOpt.notInPreview'),
            tip: t('bookOpt.monospaceFontNoPreviewTip'),
            testId: 'book-opt-reason-code-font',
          },
        ],
      },
    ],
  };

  return (
    <QOptionsSheet
      section={section}
      values={{ monospace_font: layout.monospace_font }}
      onChange={(patch) => apply(null, patch)}
    />
  );
}
