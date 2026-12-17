import { createElement } from 'react';
import type {
  AccentTargets,
  BookLanguage,
  ChapterHeadingOrnamentPosition,
  ChapterLabelMode,
  ChapterLabelWord,
  ContractBounds,
  ImageDiagnostic,
  PageNumberPosition,
  TocConfig,
  TypographyPatch,
} from '@/client/types';
import type { MessageKey, useI18n } from '@/i18n';
import { languageName } from '@/i18n/languageName';
import type {
  OptionsFieldDef,
  OptionsSectionDef,
  OptionsViewResolver,
  QSelectOption,
  TextCommitField,
} from '@/ui';
import { BookOpen, Code2, DropCap, FileText, InkDrop, PageFrame, Palette, Ruler } from '@/ui/icons';
import {
  AccentInkControl,
  BlurCommitTextControl,
  CustomPagesHint,
  HeadingOrnamentAccessory,
  OpacityPercentInput,
} from './BookOptionsControls';
import {
  type AccentTargetLink,
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  hasInlineChapterGap,
  headingStackHasGap,
  ornamentPositionPatch,
  usesDefaultTocTitle,
} from './bookOptionsModel';
import {
  chapterLabelText,
  labelModeUsesWord,
  labelWordFor,
  PREVIEW_CHAPTER_NUMBER,
} from './previewType';

export type Translate = ReturnType<typeof useI18n>['t'];
export type TranslatePlural = ReturnType<typeof useI18n>['tp'];

/** The page number choices and their labels, also named by the tutorial. */
export const PAGE_NUMBER_POSITIONS = [
  { value: 'bottom_center', label: 'typeset.pageNumberBottomCenter' },
  { value: 'bottom_outer', label: 'typeset.pageNumberBottomOuter' },
  { value: 'top_outer', label: 'typeset.pageNumberTopOuter' },
] as const satisfies readonly { value: PageNumberPosition; label: MessageKey }[];

function changedMembers<T extends object>(before: T, after: T): Partial<T> | null {
  const changed: Partial<T> = {};
  for (const key in after) {
    if (after[key] !== before[key]) changed[key] = after[key];
  }
  return Object.keys(changed).length ? changed : null;
}

// QOptionsDialog shallow-merges complete groups for its preview. Only send the
// members changed from that same render, so a pending heading cannot travel with a style edit.
export function toTypographyPatch(
  values: BookOptionsFormValues,
  { toc, accent_targets, ...fields }: Partial<BookOptionsFormValues>,
): TypographyPatch | null {
  const patch: TypographyPatch = fields;
  const contents = toc && changedMembers(values.toc, toc);
  const targets = accent_targets && changedMembers(values.accent_targets, accent_targets);
  if (contents) patch.toc = contents;
  if (targets) patch.accent_targets = targets;
  return Object.keys(patch).length ? patch : null;
}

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

/** Sentinel option value for "no language chosen" (the manuscript's own language prints). */
export const AUTO_LANGUAGE = '__auto__';

/** Language choices led by Auto, keeping a stored tag outside the offered list. */
export function languageOptions(
  language: BookLanguage,
  current: string | null | undefined,
  locale: string,
  t: Translate,
): QSelectOption[] {
  const tags = new Set([...language.choices, ...(current ? [current] : [])]);
  const named = [...tags].map((value) => {
    const name = languageName(value, locale);
    return { value, label: name.charAt(0).toLocaleUpperCase(locale) + name.slice(1) };
  });
  return [
    {
      value: AUTO_LANGUAGE,
      label: t('bookOpt.languageAuto', { language: languageName(language.automatic, locale) }),
    },
    ...named.sort((a, b) => a.label.localeCompare(b.label, locale)),
  ];
}

function bookLanguageField(language: BookLanguage, locale: string, t: Translate): BookOptionsField {
  const labelFollows = (v: BookOptionsFormValues) =>
    labelModeUsesWord(v.chapter_label_mode) && !v.chapter_label_text;
  const contentsFollows = (v: BookOptionsFormValues) =>
    v.toc.enabled && usesDefaultTocTitle(v.toc.title);
  const typeset = languageName(language.typeset, locale);
  return {
    id: 'language',
    label: t('bookOpt.language'),
    title: t('bookOpt.languageHint'),
    control: 'select',
    part: ['chapterLabel', 'tocTitle'],
    view: (v, cur) => {
      const views: BookPreviewTab[] = [];
      if (labelFollows(v)) views.push('chapter');
      if (contentsFollows(v)) views.push('pages');
      return views.includes(cur) ? null : (views[0] ?? null);
    },
    testId: 'select-book-language',
    nullOptionValue: AUTO_LANGUAGE,
    options: (v) => languageOptions(language, v.language, locale, t),
    notePlacement: 'below',
    note: (v) => [
      ...(!v.language && !language.detected
        ? [
            {
              text: t('bookOpt.languageUnnamed'),
              tip: t('bookOpt.languageUnnamedTip', { language: typeset }),
              tone: 'warn' as const,
              testId: 'book-opt-reason-language-unnamed',
            },
          ]
        : []),
      ...(v.hyphenate && !language.hyphenates
        ? [
            {
              text: t('bookOpt.languageNoHyphens'),
              tip: t('bookOpt.languageNoHyphensTip', { language: typeset }),
              tone: 'warn' as const,
              testId: 'book-opt-reason-language-hyphens',
            },
          ]
        : []),
      ...(labelFollows(v) || contentsFollows(v)
        ? []
        : [
            {
              text: t('bookOpt.notInPreview'),
              tip: t('bookOpt.languageNoPreviewTip'),
              testId: 'book-opt-reason-language-preview',
            },
          ]),
    ],
  };
}

const TARGET_CHIPS: ReadonlyArray<{
  link: AccentTargetLink;
  key: keyof AccentTargets;
  view: OptionsViewResolver<BookOptionsFormValues, BookPreviewTab>;
  label:
    | 'bookOpt.accentHeadings'
    | 'bookOpt.accentDropCaps'
    | 'bookOpt.accentRules'
    | 'bookOpt.accentRunningHeads';
  tip:
    | 'bookOpt.accentHeadingsTip'
    | 'bookOpt.accentDropCapsTip'
    | 'bookOpt.accentRulesTip'
    | 'bookOpt.accentRunningHeadsTip';
  testId: string;
}> = [
  {
    link: 'accentHeadings',
    key: 'headings',
    view: 'chapter',
    label: 'bookOpt.accentHeadings',
    tip: 'bookOpt.accentHeadingsTip',
    testId: 'chip-accent-headings',
  },
  {
    link: 'accentDropCap',
    key: 'drop_cap',
    view: 'chapter',
    label: 'bookOpt.accentDropCaps',
    tip: 'bookOpt.accentDropCapsTip',
    testId: 'chip-accent-drop-cap',
  },
  {
    link: 'accentRules',
    key: 'rules',
    view: (_v, cur) => (cur === 'pages' ? 'chapter' : null),
    label: 'bookOpt.accentRules',
    tip: 'bookOpt.accentRulesTip',
    testId: 'chip-accent-rules',
  },
  {
    link: 'accentRunningHead',
    key: 'running_head',
    view: 'body',
    label: 'bookOpt.accentRunningHeads',
    tip: 'bookOpt.accentRunningHeadsTip',
    testId: 'chip-accent-running-head',
  },
];

export interface BookOptionsBuilderContext {
  bounds: ContractBounds['layout'];
  effectiveChapterBreakSpaceMm?: number;
  fontFamilies: readonly string[];
  ornaments: readonly string[];
  initialsByLetter: Readonly<Record<string, string>>;
  artworkDiagnostics: readonly ImageDiagnostic[];
  defaultChapterLabel: ChapterLabelWord;
  /** Contents heading the book prints while its title is the default. */
  defaultTocTitle: string;
  language: BookLanguage | null;
  locale: string;
  bookHasGroups: boolean;
  maxTocLevel: number;
  customPageCount: number;
  labelTextField: TextCommitField;
  inkField: TextCommitField;
  sceneBreakField: TextCommitField;
  tocTitleField: TextCommitField;
  t: Translate;
  tp: TranslatePlural;
  onOpenAssets: () => void;
  onOpenBookPages: () => void;
}

export type BookOptionsSection = OptionsSectionDef<
  BookOptionsFormValues,
  BookPreviewLink,
  BookPreviewTab
>;

export type BookOptionsField = OptionsFieldDef<
  BookOptionsFormValues,
  BookPreviewLink,
  BookPreviewTab
>;

/**
 * Pure Book Options sections definition typed against `LayoutSpec` (+ `TocConfig`),
 * `ContractBounds['layout']`, `BookPreviewLink`, and `BookPreviewTab`.
 * Zero hardcoded numeric min/max literals: every numeric field binds `ContractBounds`.
 */
export function buildBookOptionsSections(
  ctx: BookOptionsBuilderContext,
): readonly BookOptionsSection[] {
  const {
    bounds,
    effectiveChapterBreakSpaceMm,
    fontFamilies,
    ornaments,
    initialsByLetter,
    artworkDiagnostics,
    defaultChapterLabel,
    defaultTocTitle,
    language,
    locale,
    bookHasGroups,
    maxTocLevel,
    customPageCount,
    labelTextField,
    inkField,
    sceneBreakField,
    tocTitleField,
    t,
    tp,
    onOpenAssets,
    onOpenBookPages,
  } = ctx;

  const caseLabels = {
    asWritten: t('bookOpt.caseAsWritten'),
    uppercase: t('bookOpt.caseUppercase'),
    smallCaps: t('bookOpt.caseSmallCaps'),
  };

  const labelPlaceholder = `${defaultChapterLabel.before.trim()}${defaultChapterLabel.after}`;

  const sceneBreakGlyphField: BookOptionsField = {
    id: 'scene_break_glyph',
    label: t('typeset.sceneBreak'),
    ariaLabel: t('typeset.sceneBreak'),
    control: 'custom',
    part: 'sceneBreak',
    partTarget: true,
    view: 'body',
    testId: 'input-scene-break-glyph',
    show: (v) => !v.scene_break_asset,
    render: ({ values, disabled }) =>
      createElement(BlurCommitTextControl, {
        field: sceneBreakField,
        committedValue: values.scene_break_glyph,
        ariaLabel: t('typeset.sceneBreak'),
        title: t('bookOpt.sceneBreakHint'),
        disabled,
        testId: 'input-scene-break-glyph',
        errorTestId: 'scene-break-glyph-error',
      }),
  };

  const hasOrnamentChoices = (v: BookOptionsFormValues) =>
    ornaments.length > 0 || Boolean(v.scene_break_asset);

  return [
    {
      id: 'opener',
      label: t('bookOpt.sectionOpener'),
      icon: createElement(FileText, { size: 15, 'aria-hidden': 'true' }),
      view: 'chapter',
      items: [
        {
          id: 'chapter_start',
          label: t('typeset.chapterStart'),
          title: t('bookOpt.chapterStartHint'),
          control: 'select',
          part: 'chapterStart',
          partTarget: true,
          testId: 'select-chapter-start',
          options: [
            { value: 'recto', label: t('typeset.chapterStartRecto') },
            { value: 'next_page', label: t('typeset.chapterStartNext') },
            { value: 'same_page', label: t('typeset.chapterStartSame') },
          ],
        },
        {
          id: 'chapter_top_space_mm',
          label: t('typeset.chapterTopSpace'),
          title: t('bookOpt.chapterTopSpaceHint'),
          control: 'number',
          step: 2,
          unit: t('unit.mm'),
          part: 'chapterSink',
          partTarget: true,
          testId: 'input-chapter-top-space',
        },
        {
          id: 'chapter_break_space_mm',
          label: t('typeset.chapterBreakSpace'),
          title: t('bookOpt.chapterBreakSpaceHint'),
          control: 'number',
          step: 2,
          unit: t('unit.mm'),
          part: 'inlineGap',
          partTarget: true,
          testId: 'input-chapter-break-space',
          show: hasInlineChapterGap,
          note: (v) =>
            effectiveChapterBreakSpaceMm !== undefined &&
            effectiveChapterBreakSpaceMm !== v.chapter_break_space_mm
              ? {
                  text: t('bookOpt.chapterBreakEffective', {
                    value: effectiveChapterBreakSpaceMm,
                    unit: t('unit.mm'),
                  }),
                  testId: 'book-opt-reason-chapter-break',
                }
              : null,
        },
        {
          id: 'chapter_heading_style',
          label: t('typeset.headingStyle'),
          title: t('bookOpt.headingHint'),
          control: 'select',
          part: 'chapterHeading',
          partTarget: true,
          testId: 'select-heading-style',
          options: [
            { value: 'centered', label: t('typeset.headingCentered') },
            { value: 'left', label: t('typeset.headingLeft') },
            { value: 'ornamental', label: t('typeset.headingOrnamental') },
          ],
        },
        {
          id: 'chapter_heading_font',
          label: t('bookOpt.headingFont'),
          title: t('bookOpt.headingFontHint'),
          control: 'select',
          nullOptionValue: MATCH_BODY,
          part: 'chapterHeading',
          testId: 'select-heading-font',
          options: (v) => fontOptions(fontFamilies, v.chapter_heading_font, t),
          notePlacement: 'below',
          note: () => ({
            text: t('bookOpt.notInPreview'),
            tip: t('bookOpt.headingFontNoPreviewTip'),
            testId: 'book-opt-reason-heading-font',
          }),
        },
        {
          id: 'chapter_label_mode',
          label: t('bookOpt.groupLabel'),
          title: t('bookOpt.labelHint'),
          control: 'select',
          part: 'chapterLabel',
          partTarget: true,
          testId: 'select-chapter-label-mode',
          options: (v) => {
            const shown = labelTextField.draft ?? v.chapter_label_text ?? '';
            const word = labelWordFor(shown, defaultChapterLabel);
            const modes: readonly ChapterLabelMode[] = [
              'none',
              'number',
              'roman',
              'labeled_number',
              'labeled_roman',
            ];
            return modes.map((mode) => ({
              value: mode,
              label:
                chapterLabelText(mode, word, PREVIEW_CHAPTER_NUMBER) ?? t('bookOpt.labelOff'),
            }));
          },
          subLabel: t('bookOpt.groupLabel'),
          subTestId: 'book-opt-group-label',
          subOff: (v) =>
            v.chapter_label_mode === 'none'
              ? {
                  text: t('bookOpt.labelOffReason'),
                  testId: 'book-opt-reason-label-text',
                }
              : false,
          sub: [
            {
              id: 'chapter_label_text',
              label: t('bookOpt.labelText'),
              ariaLabel: t('bookOpt.labelText'),
              control: 'custom',
              part: 'chapterLabel',
              testId: 'input-chapter-label-text',
              off: (v) =>
                v.chapter_label_mode !== 'none' && !labelModeUsesWord(v.chapter_label_mode)
                  ? {
                      text: t('bookOpt.labelNumberOnly'),
                      testId: 'book-opt-reason-label-text',
                    }
                  : false,
              render: ({ values, disabled }) =>
                createElement(BlurCommitTextControl, {
                  field: labelTextField,
                  committedValue: values.chapter_label_text ?? '',
                  ariaLabel: t('bookOpt.labelText'),
                  title: t('bookOpt.labelTextHint'),
                  placeholder: labelPlaceholder,
                  disabled,
                  testId: 'input-chapter-label-text',
                  errorTestId: 'chapter-label-text-error',
                }),
            },
          ],
        },
        {
          kind: 'group',
          id: 'title',
          label: t('bookOpt.groupTitle'),
          testId: 'book-opt-group-title',
          fields: [
            {
              id: 'chapter_title_size_pt',
              label: t('bookOpt.size'),
              title: t('bookOpt.titleSizeHint', {
                min: bounds.chapter_title_size_pt.min,
                max: bounds.chapter_title_size_pt.max,
              }),
              control: 'number',
              step: 0.5,
              unit: t('unit.pt'),
              part: 'chapterTitle',
              partTarget: true,
              testId: 'input-chapter-title-size',
            },
            {
              id: 'chapter_title_case',
              label: t('bookOpt.case'),
              ariaLabel: t('bookOpt.titleCaseAria'),
              control: 'case',
              caseLabels,
              part: 'chapterTitle',
              testId: 'case-chapter-title',
            },
            {
              id: 'chapter_title_tracking_em',
              label: t('bookOpt.tracking'),
              title: t('bookOpt.trackingHint', {
                min: bounds.chapter_title_tracking_em.min,
                max: bounds.chapter_title_tracking_em.max,
              }),
              control: 'number',
              step: 0.01,
              unit: t('unit.em'),
              part: 'chapterTitle',
              testId: 'input-chapter-title-tracking',
            },
          ],
        },
        {
          id: 'chapter_heading_ornament_asset',
          label: t('bookOpt.groupArt'),
          title: t('bookOpt.headingOrnamentHint'),
          control: 'select',
          nullOptionValue: '__none__',
          part: 'chapterHeadingOrnament',
          partTarget: true,
          testId: 'select-heading-ornament',
          off: (v) => ornaments.length === 0 && !v.chapter_heading_ornament_asset,
          options: (v) => {
            const art = v.chapter_heading_ornament_asset ?? null;
            return [
              { value: '__none__', label: t('bookOpt.headingOrnamentNone') },
              ...ornaments.map((id) => ({ value: id, label: id })),
              ...(art && !ornaments.includes(art) ? [{ value: art, label: art }] : []),
            ];
          },
          after: ({ values }) => {
            const art = values.chapter_heading_ornament_asset ?? null;
            const canPickArt = ornaments.length > 0 || Boolean(art);
            const artDpi = art
              ? (artworkDiagnostics.find(
                  (d) =>
                    d.role === 'chapter_heading_ornament' &&
                    d.asset_id === art &&
                    d.severity !== 'ok',
                ) ?? null)
              : null;
            return createElement(HeadingOrnamentAccessory, {
              canPickArt,
              artDpi,
              t,
              onOpenAssets,
            });
          },
          notePlacement: 'below',
          note: (v) => {
            const art = v.chapter_heading_ornament_asset ?? null;
            const replacesRule =
              Boolean(art) &&
              v.chapter_heading_style === 'ornamental' &&
              v.chapter_heading_ornament_position === 'below';
            return replacesRule
              ? {
                  text: t('bookOpt.headingOrnamentReplacesRule'),
                  tip: t('bookOpt.headingOrnamentReplacesRuleTip'),
                  testId: 'book-opt-reason-heading-ornament-rule',
                }
              : null;
          },
          subLabel: t('bookOpt.groupArt'),
          subTestId: 'book-opt-group-art',
          subOff: (v) => {
            const hasArt = Boolean(v.chapter_heading_ornament_asset);
            if (hasArt) return false;
            return ornaments.length > 0
              ? {
                  text: t('bookOpt.headingOrnamentPickReason'),
                  testId: 'book-opt-reason-heading-ornament',
                }
              : true;
          },
          sub: [
            {
              id: 'chapter_heading_ornament_position',
              label: t('bookOpt.position'),
              ariaLabel: t('bookOpt.headingOrnamentPositionAria'),
              title: t('bookOpt.headingOrnamentPositionHint'),
              control: 'segment',
              part: 'chapterHeadingOrnament',
              testId: 'select-heading-ornament-position',
              options: [
                {
                  value: 'above',
                  label: t('bookOpt.headingOrnamentAbove'),
                  testId: 'heading-ornament-position-above',
                },
                {
                  value: 'below',
                  label: t('bookOpt.headingOrnamentBelow'),
                  testId: 'heading-ornament-position-below',
                },
                {
                  value: 'behind',
                  label: t('bookOpt.headingOrnamentBehind'),
                  testId: 'heading-ornament-position-behind',
                },
              ],
              set: (next, v) =>
                ornamentPositionPatch(
                  next as ChapterHeadingOrnamentPosition,
                  v.chapter_heading_ornament_opacity,
                  bounds,
                ),
            },
            {
              id: 'chapter_heading_ornament_height_mm',
              label: t('bookOpt.height'),
              title: t('bookOpt.headingOrnamentHeightHint', {
                min: bounds.chapter_heading_ornament_height_mm.min,
                max: bounds.chapter_heading_ornament_height_mm.max,
              }),
              control: 'number',
              step: 1,
              unit: t('unit.mm'),
              part: 'chapterHeadingOrnament',
              testId: 'input-heading-ornament-height',
            },
            {
              id: 'chapter_heading_ornament_opacity',
              label: t('bookOpt.opacity'),
              ariaLabel: t('bookOpt.opacity'),
              control: 'custom',
              boundKey: 'chapter_heading_ornament_opacity',
              part: 'chapterHeadingOrnament',
              testId: 'input-heading-ornament-opacity',
              off: (v) =>
                Boolean(v.chapter_heading_ornament_asset) &&
                v.chapter_heading_ornament_position !== 'behind'
                  ? {
                      text: t('bookOpt.opacityBehindOnly'),
                      tip: t('bookOpt.opacityBehindOnlyTip'),
                      testId: 'book-opt-reason-ornament-opacity',
                    }
                  : false,
              render: ({ values, disabled, onChange }) =>
                createElement(OpacityPercentInput, {
                  opacity: values.chapter_heading_ornament_opacity,
                  bounds,
                  disabled,
                  ariaLabel: t('bookOpt.opacity'),
                  title: t('bookOpt.opacityHint'),
                  unit: t('unit.percent'),
                  onChange: (chapter_heading_ornament_opacity) =>
                    onChange({ chapter_heading_ornament_opacity }),
                }),
            },
          ],
        },
        {
          id: 'chapter_ornament_gap_mm',
          label: t('bookOpt.gap'),
          title: t('bookOpt.headingGapHint'),
          control: 'number',
          step: 0.5,
          unit: t('unit.mm'),
          part: 'chapterGap',
          partTarget: true,
          testId: 'input-chapter-ornament-gap',
          off: (v) =>
            !headingStackHasGap(v)
              ? {
                  text: t('bookOpt.gapStackOnly'),
                  tip: t('bookOpt.gapStackOnlyTip'),
                  testId: 'book-opt-reason-ornament-gap',
                }
              : false,
        },
        {
          id: 'chapter_after_space_mm',
          label: t('bookOpt.spaceBelow'),
          title: t('bookOpt.spaceBelowHint'),
          control: 'number',
          step: 1,
          unit: t('unit.mm'),
          part: 'chapterAfter',
          partTarget: true,
          testId: 'input-chapter-after-space',
        },
      ],
    },

    {
      id: 'accent',
      label: t('bookOpt.sectionAccent'),
      icon: createElement(InkDrop, { size: 15, 'aria-hidden': 'true' }),
      view: (_v, cur) => (cur === 'pages' ? 'chapter' : null),
      items: [
        {
          id: 'accent_color',
          label: t('bookOpt.ink'),
          labelId: 'book-opt-ink-label',
          control: 'custom',
          wide: true,
          part: ['accentInk', 'accentHeadings', 'accentDropCap', 'accentRules'],
          partTarget: true,
          testId: 'accent-custom-picker',
          render: ({ values, onChange }) =>
            createElement(AccentInkControl, {
              values,
              customField: inkField,
              t,
              onSelectInk: (accent_color) => onChange({ accent_color }),
            }),
        },
        {
          id: 'accent_targets',
          label: t('bookOpt.applyTo'),
          labelId: 'book-opt-apply-label',
          control: 'chips',
          wide: true,
          reserveNoteSlot: true,
          off: (v) =>
            (v.accent_color ?? null) === null
              ? {
                  text: t('bookOpt.applyToOff'),
                  tip: t('bookOpt.applyToOffTip'),
                  testId: 'book-opt-reason-accent-targets',
                }
              : false,
          chips: TARGET_CHIPS.map((c) => ({
            id: c.key,
            label: t(c.label),
            title: (_v, disabled) => (disabled ? t('bookOpt.applyToOffTip') : t(c.tip)),
            pressed: (v) => v.accent_targets[c.key],
            swatch: (v) => v.accent_color,
            part: c.link,
            view: c.view,
            testId: c.testId,
            onToggle: (on, v) => ({
              accent_targets: { ...v.accent_targets, [c.key]: on },
            }),
          })),
        },
      ],
    },

    {
      id: 'heads',
      label: t('bookOpt.sectionRunningHeads'),
      icon: createElement(BookOpen, { size: 15, 'aria-hidden': 'true' }),
      view: 'body',
      items: [
        {
          id: 'running_headers',
          label: t('typeset.runningHeaders'),
          title: t('bookOpt.headersHint'),
          control: 'switch',
          part: 'runningHeaders',
          partTarget: true,
          testId: 'switch-headers',
          subLabel: t('bookOpt.groupRunningHead'),
          subTestId: 'book-opt-group-running-head',
          subOff: (v) =>
            !v.running_headers
              ? {
                  text: t('bookOpt.headersOffReason'),
                  tip: t('bookOpt.headersOffReasonTip'),
                  testId: 'book-opt-reason-running-head',
                }
              : false,
          sub: [
            {
              id: 'running_head_recto',
              label: t('bookOpt.rectoShows'),
              title: t('bookOpt.rectoShowsHint'),
              control: 'select',
              part: 'runningHeaders',
              testId: 'select-running-head-recto',
              options: [
                { value: 'chapter', label: t('bookOpt.rectoChapter') },
                { value: 'part_and_chapter', label: t('bookOpt.rectoPartChapter') },
                { value: 'book', label: t('bookOpt.rectoBook') },
              ],
            },
            {
              id: 'running_head_size_pt',
              label: t('bookOpt.size'),
              title: t('bookOpt.runningHeadSizeHint', {
                min: bounds.running_head_size_pt.min,
                max: bounds.running_head_size_pt.max,
              }),
              control: 'number',
              step: 0.5,
              unit: t('unit.pt'),
              part: 'runningHeaders',
              testId: 'input-running-head-size',
            },
            {
              id: 'running_head_case',
              label: t('bookOpt.case'),
              ariaLabel: t('bookOpt.runningHeadCaseAria'),
              control: 'case',
              caseLabels,
              part: 'runningHeaders',
              testId: 'case-running-head',
            },
            {
              id: 'running_head_tracking_em',
              label: t('bookOpt.tracking'),
              title: t('bookOpt.trackingHint', {
                min: bounds.running_head_tracking_em.min,
                max: bounds.running_head_tracking_em.max,
              }),
              control: 'number',
              step: 0.01,
              unit: t('unit.em'),
              part: 'runningHeaders',
              testId: 'input-running-head-tracking',
            },
            {
              id: 'running_head_italic',
              label: t('bookOpt.italic'),
              title: t('bookOpt.italicHint'),
              control: 'switch',
              part: 'runningHeaders',
              testId: 'toggle-running-head-italic',
            },
          ],
        },
        {
          id: 'page_number_position',
          label: t('typeset.pageNumberPosition'),
          title: t('bookOpt.pageNumberHint'),
          control: 'select',
          part: 'pageNumbers',
          partTarget: true,
          testId: 'select-page-number-position',
          options: PAGE_NUMBER_POSITIONS.map(({ value, label }) => ({ value, label: t(label) })),
        },
      ],
    },

    {
      id: 'margins',
      label: t('bookOpt.sectionMargins'),
      icon: createElement(Ruler, { size: 15, 'aria-hidden': 'true' }),
      view: 'body',
      items: [
        {
          id: 'margin_inner_mm',
          label: t('typeset.marginInner'),
          ariaLabel: t('palette.cmd.marginInner.beacon'),
          title: t('tip.marginInner'),
          control: 'number',
          step: 0.5,
          unit: t('unit.mm'),
          part: 'marginInner',
          partTarget: true,
          testId: 'input-margin-inner-dialog',
        },
        {
          id: 'margin_outer_mm',
          label: t('typeset.marginOuter'),
          ariaLabel: t('palette.cmd.marginOuter.beacon'),
          title: t('tip.marginOuter'),
          control: 'number',
          step: 0.5,
          unit: t('unit.mm'),
          part: 'marginOuter',
          partTarget: true,
          testId: 'input-margin-outer-dialog',
        },
        {
          id: 'margin_top_mm',
          label: t('typeset.marginTop'),
          ariaLabel: t('palette.cmd.marginTop.beacon'),
          title: t('tip.marginTop'),
          control: 'number',
          step: 0.5,
          unit: t('unit.mm'),
          part: 'marginTop',
          partTarget: true,
          testId: 'input-margin-top-dialog',
        },
        {
          id: 'margin_bottom_mm',
          label: t('typeset.marginBottom'),
          ariaLabel: t('palette.cmd.marginBottom.beacon'),
          title: t('tip.marginBottom'),
          control: 'number',
          step: 0.5,
          unit: t('unit.mm'),
          part: 'marginBottom',
          partTarget: true,
          testId: 'input-margin-bottom-dialog',
        },
      ],
    },

    {
      id: 'openings',
      label: t('bookOpt.sectionOpenings'),
      icon: createElement(DropCap, { size: 15, 'aria-hidden': 'true' }),
      view: 'chapter',
      items: [
        {
          id: 'drop_cap',
          label: t('typeset.dropCap'),
          title: t('bookOpt.dropCapHint'),
          control: 'select',
          part: 'dropCap',
          partTarget: true,
          testId: 'select-drop-cap',
          get: (v) =>
            v.drop_cap.mode === 'woodcut_images'
              ? 'woodcut'
              : v.drop_cap.mode === 'typographic'
                ? 'typographic'
                : 'none',
          set: (next, v) => {
            if (next === 'woodcut') {
              const saved = v.drop_cap.mode === 'woodcut_images' ? v.drop_cap.assets_by_letter : {};
              return {
                drop_cap: {
                  mode: 'woodcut_images',
                  assets_by_letter: { ...initialsByLetter, ...saved },
                  lines: bounds.drop_cap_lines.default,
                  gap_mm: bounds.drop_cap_gap_mm.default,
                },
              };
            }
            if (next === 'typographic') {
              return {
                drop_cap: {
                  mode: 'typographic',
                  lines: bounds.drop_cap_lines.default,
                  gap_mm: bounds.drop_cap_gap_mm.default,
                },
              };
            }
            return { drop_cap: { mode: 'none' } };
          },
          options: (v) => [
            { value: 'none', label: t('typeset.dropCapNone') },
            { value: 'typographic', label: t('typeset.dropCapTypographic') },
            ...(Object.keys(initialsByLetter).length > 0 || v.drop_cap.mode === 'woodcut_images'
              ? [{ value: 'woodcut', label: t('typeset.dropCapWoodcut') }]
              : []),
          ],
          subLabel: t('typeset.dropCap'),
          // Locked decision (NOTES.md §12): Drop cap off dims its sub-group silently (no new off-reason copy).
          subOff: (v) => v.drop_cap.mode === 'none',
          sub: [
            {
              id: 'drop_cap.lines',
              boundKey: 'drop_cap_lines',
              label: t('bookOpt.dropCapLines'),
              title: t('bookOpt.dropCapLinesHint', {
                min: bounds.drop_cap_lines.min,
                max: bounds.drop_cap_lines.max,
              }),
              control: 'number',
              step: 1,
              integer: true,
              part: 'dropCap',
              testId: 'input-drop-cap-lines',
              get: (v) => (v.drop_cap.mode === 'none' ? bounds.drop_cap_lines.default : v.drop_cap.lines),
              set: (next, v) =>
                v.drop_cap.mode === 'none'
                  ? {}
                  : { drop_cap: { ...v.drop_cap, lines: Number(next) } },
            },
            {
              id: 'drop_cap.gap_mm',
              boundKey: 'drop_cap_gap_mm',
              label: t('bookOpt.dropCapGap'),
              title: t('bookOpt.dropCapGapHint'),
              control: 'number',
              step: 0.5,
              unit: t('unit.mm'),
              part: 'dropCap',
              testId: 'input-drop-cap-gap',
              get: (v) => (v.drop_cap.mode === 'none' ? bounds.drop_cap_gap_mm.default : v.drop_cap.gap_mm),
              set: (next, v) =>
                v.drop_cap.mode === 'none'
                  ? {}
                  : { drop_cap: { ...v.drop_cap, gap_mm: Number(next) } },
            },
            {
              id: 'drop_cap.font_family',
              label: t('bookOpt.dropCapFont'),
              title: t('bookOpt.dropCapFontHint'),
              control: 'select',
              nullOptionValue: MATCH_BODY,
              part: 'dropCap',
              testId: 'select-drop-cap-font',
              get: (v) =>
                v.drop_cap.mode === 'typographic' ? (v.drop_cap.font_family ?? null) : null,
              set: (next, v) =>
                v.drop_cap.mode === 'typographic'
                  ? {
                      drop_cap: {
                        ...v.drop_cap,
                        font_family: next === null ? null : String(next),
                      },
                    }
                  : {},
              options: (v) =>
                fontOptions(
                  fontFamilies,
                  v.drop_cap.mode === 'typographic' ? v.drop_cap.font_family : null,
                  t,
                ),
              off: (v) =>
                v.drop_cap.mode === 'woodcut_images' ? t('bookOpt.dropCapTypographicOnly') : false,
              notePlacement: 'below',
              note: (v) =>
                v.drop_cap.mode === 'typographic'
                  ? {
                      text: t('bookOpt.notInPreview'),
                      tip: t('bookOpt.dropCapFontNoPreviewTip'),
                      testId: 'book-opt-reason-drop-cap-font',
                    }
                  : null,
            },
          ],
        },
        {
          id: 'opening_lead_in',
          label: t('bookOpt.groupLeadIn'),
          title: t('bookOpt.leadInHint'),
          control: 'select',
          part: 'leadIn',
          partTarget: true,
          testId: 'select-lead-in',
          options: [
            { value: 'none', label: t('bookOpt.leadInOff') },
            { value: 'first_line', label: t('bookOpt.leadInFirstLine') },
            { value: 'words', label: t('bookOpt.leadInWords') },
          ],
          subLabel: t('bookOpt.groupLeadIn'),
          subTestId: 'book-opt-group-lead-in',
          subOff: (v) =>
            v.opening_lead_in === 'none'
              ? {
                  text: t('bookOpt.leadInOffReason'),
                  testId: 'book-opt-reason-lead-in',
                }
              : false,
          sub: [
            {
              id: 'opening_lead_in_style',
              label: t('bookOpt.leadInStyle'),
              title: t('bookOpt.leadInStyleHint'),
              control: 'select',
              part: 'leadIn',
              testId: 'select-lead-in-style',
              options: [
                { value: 'small_caps', label: t('bookOpt.caseSmallCaps') },
                { value: 'uppercase', label: t('bookOpt.caseUppercase') },
                { value: 'bold_uppercase', label: t('bookOpt.leadInBoldUppercase') },
              ],
            },
            {
              id: 'opening_lead_in_words',
              label: t('bookOpt.leadInWordCount'),
              title: t('bookOpt.leadInWordCountHint', {
                min: bounds.opening_lead_in_words.min,
                max: bounds.opening_lead_in_words.max,
              }),
              control: 'number',
              step: 1,
              integer: true,
              part: 'leadIn',
              testId: 'input-lead-in-words',
              off: (v) =>
                v.opening_lead_in === 'first_line'
                  ? {
                      text: t('bookOpt.leadInWordsOnly'),
                      testId: 'book-opt-reason-lead-in',
                    }
                  : false,
            },
          ],
        },
        {
          id: 'scene_break_asset',
          label: t('bookOpt.sceneBreakOrnament'),
          title: t('bookOpt.ornamentHint'),
          control: 'select',
          nullOptionValue: '__none__',
          part: 'sceneBreak',
          view: 'body',
          testId: 'select-scene-break-ornament',
          show: hasOrnamentChoices,
          options: (v) => [
            { value: '__none__', label: t('bookOpt.textGlyphFallback') },
            ...ornaments.map((id) => ({ value: id, label: id })),
            ...(v.scene_break_asset && !ornaments.includes(v.scene_break_asset)
              ? [{ value: v.scene_break_asset, label: v.scene_break_asset }]
              : []),
          ],
          sub: [
            sceneBreakGlyphField,
            {
              id: 'scene_break_height_mm',
              label: t('bookOpt.ornamentHeight'),
              title: t('bookOpt.ornamentHeightHint', {
                min: bounds.scene_break_height_mm.min,
                max: bounds.scene_break_height_mm.max,
              }),
              control: 'number',
              step: 1,
              unit: t('unit.mm'),
              part: 'sceneBreak',
              partTarget: true,
              view: 'body',
              testId: 'input-scene-break-height',
              show: (v) => Boolean(v.scene_break_asset),
              get: (v) => v.scene_break_height_mm ?? bounds.scene_break_height_mm.default,
            },
          ],
        },
        {
          ...sceneBreakGlyphField,
          id: 'scene_break_glyph_standalone',
          show: (v) => !hasOrnamentChoices(v),
        },
        {
          id: 'manage_assets',
          control: 'button',
          buttonLabel: t('file.manageAssets'),
          buttonIcon: createElement(Palette, { size: 13, 'aria-hidden': 'true' }),
          title: t('tip.assets'),
          testId: 'book-options-open-assets',
          onAction: () => onOpenAssets(),
        },
      ],
    },

    {
      id: 'pre',
      label: t('bookOpt.sectionPreformatted'),
      icon: createElement(Code2, { size: 15, 'aria-hidden': 'true' }),
      items: [
        {
          id: 'monospace_font',
          label: t('bookOpt.monospaceFont'),
          title: t('bookOpt.monospaceFontHint'),
          control: 'select',
          nullOptionValue: MATCH_BODY,
          testId: 'select-code-font',
          options: (v) => fontOptions(fontFamilies, v.monospace_font, t),
          notePlacement: 'below',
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
    },

    {
      id: 'pages',
      label: t('bookOpt.sectionBookPages'),
      icon: createElement(PageFrame, { size: 15, 'aria-hidden': 'true' }),
      view: 'pages',
      items: [
        {
          id: 'page_direction',
          label: t('typeset.direction'),
          title: t('bookOpt.directionHint'),
          control: 'select',
          part: 'binding',
          partTarget: true,
          testId: 'select-page-direction',
          options: [
            { value: 'ltr', label: t('typeset.dirLtr') },
            { value: 'rtl', label: t('typeset.dirRtl') },
          ],
        },
        {
          id: 'text_direction',
          label: t('typeset.textDirection'),
          title: t('bookOpt.textDirHint'),
          control: 'select',
          part: 'textFlow',
          partTarget: true,
          view: (v, cur) => (cur === 'pages' && !v.toc.enabled ? 'chapter' : null),
          testId: 'select-text-direction',
          options: [
            { value: 'ltr', label: t('typeset.textLtr') },
            { value: 'rtl', label: t('typeset.textRtl') },
          ],
        },
        ...(language ? [bookLanguageField(language, locale, t)] : []),
        {
          id: 'include_title_page',
          label: t('typeset.titlePage'),
          title: t('bookOpt.titlePageHint'),
          control: 'switch',
          part: 'titlePage',
          partTarget: true,
          testId: 'switch-title-page',
        },
        {
          id: 'toc.enabled',
          label: t('typeset.toc'),
          title: t('bookOpt.tocHint'),
          control: 'switch',
          part: 'toc',
          partTarget: true,
          testId: 'switch-toc-enabled',
          get: (v) => v.toc.enabled,
          set: (next, v) => {
            const enabled = Boolean(next);
            const nextToc: TocConfig = {
              ...v.toc,
              enabled,
              ...(enabled && bookHasGroups && v.toc.depth === 1 ? { depth: 2 } : {}),
            };
            return { toc: nextToc };
          },
          subLabel: t('typeset.toc'),
          subOff: (v) => (!v.toc.enabled ? t('bookOpt.tocDisabledReason') : false),
          sub: [
            {
              id: 'toc.title',
              label: t('typeset.tocTitle'),
              ariaLabel: t('typeset.tocTitle'),
              control: 'custom',
              part: 'tocTitle',
              partTarget: true,
              testId: 'input-toc-title',
              render: ({ values, disabled }) =>
                createElement(BlurCommitTextControl, {
                  field: tocTitleField,
                  committedValue: values.toc.title,
                  ariaLabel: t('typeset.tocTitle'),
                  title: t('bookOpt.tocTitleHint'),
                  placeholder: defaultTocTitle,
                  disabled,
                  testId: 'input-toc-title',
                  errorTestId: 'toc-title-error',
                }),
            },
            {
              id: 'toc.style',
              label: t('typeset.tocStyle'),
              title: t('bookOpt.tocStyleHint'),
              control: 'select',
              part: 'tocStyle',
              partTarget: true,
              testId: 'select-toc-style',
              get: (v) => v.toc.style,
              set: (next, v) => ({ toc: { ...v.toc, style: next as TocConfig['style'] } }),
              options: [
                { value: 'classic', label: t('bookOpt.tocStyleClassic') },
                { value: 'clean', label: t('bookOpt.tocStyleClean') },
                { value: 'compact', label: t('bookOpt.tocStyleCompact') },
              ],
            },
            {
              id: 'toc.depth',
              label: t('typeset.tocDepth'),
              title: t('bookOpt.tocDepthHint'),
              control: 'select',
              part: 'tocDepth',
              partTarget: true,
              testId: 'select-toc-depth',
              get: (v) => String(v.toc.depth),
              set: (next, v) => ({ toc: { ...v.toc, depth: Number(next) } }),
              options: bookHasGroups
                ? [
                    { value: '1', label: t('bookOpt.tocDepthGrouped1') },
                    { value: '2', label: t('bookOpt.tocDepthGrouped2') },
                    { value: '3', label: t('bookOpt.tocDepthGrouped3') },
                  ]
                : [
                    { value: '1', label: t('bookOpt.tocDepthFlat1') },
                    { value: '2', label: t('bookOpt.tocDepthFlat2') },
                    { value: '3', label: t('bookOpt.tocDepthFlat3') },
                  ],
              notePlacement: 'below',
              note: (v) =>
                v.toc.enabled && maxTocLevel > 0 && maxTocLevel < v.toc.depth
                  ? {
                      text: t('bookOpt.tocDepthNoEffect'),
                      tip: t('bookOpt.tocDepthNoEffectTip', { level: maxTocLevel }),
                      testId: 'book-opt-reason-toc-depth',
                    }
                  : null,
            },
          ],
        },
        {
          id: 'include_end_page',
          label: t('bookOpt.endPageLabel'),
          title: t('bookOpt.endPageHint'),
          control: 'switch',
          part: 'endPage',
          partTarget: true,
          testId: 'switch-end-page',
          get: (v) => Boolean(v.include_end_page),
        },
        {
          id: 'customize_pages',
          control: 'button',
          buttonLabel: t('pageDesign.dialogTitle'),
          buttonIcon: createElement(PageFrame, { size: 13, 'aria-hidden': 'true' }),
          title: t('tip.bookPages'),
          testId: 'book-options-customize-pages',
          onAction: () => onOpenBookPages(),
          after: () =>
            customPageCount > 0
              ? createElement(CustomPagesHint, {
                  text: tp('bookOpt.customPagesCount', customPageCount),
                })
              : null,
        },
      ],
    },
  ];
}
