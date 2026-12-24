import type {
  ChapterHeadingOrnamentPosition,
  ImageDiagnostic,
  LayoutSpec,
  NumericBound,
  PageOrnamentBounds,
  PageOrnamentSpec,
} from '@/client/types';
import { dpiSeverityLabel, imageWarningHint } from '@/features/panels/inspectorWarnings';
import type { Translate } from '@/i18n';
import {
  type OptionsFieldDef,
  type OptionsNote,
  type OptionsOffResult,
  QBadge,
  QButton,
  QNumberInput,
} from '@/ui';
import { Palette } from '@/ui/icons';
import styles from './TitleOrnament.module.css';

function pageOrnament(page: 'title' | 'divider' | 'end') {
  return {
    label: 'pageDesign.tabOrnament',
    hint: 'pageDesign.ornamentHint',
    positionAria: 'pageDesign.ornamentPositionAria',
    positionHint: 'pageDesign.ornamentPositionHint',
    heightHint: 'pageDesign.ornamentHeightHint',
    testId: `${page}-ornament`,
    dialogTestId: 'book-pages',
    library: {
      label: 'pageDesign.manageOrnaments',
      tip: 'pageDesign.manageOrnamentsTip',
      testId: 'book-pages-manage-ornaments',
      always: true,
    },
  } as const;
}

/** Each image role uses its own layout settings and diagnostics. */
const TITLE_ORNAMENTS = {
  chapter_heading_ornament: {
    label: 'bookOpt.groupArt',
    hint: 'bookOpt.headingOrnamentHint',
    positionAria: 'bookOpt.headingOrnamentPositionAria',
    positionHint: 'bookOpt.headingOrnamentPositionHint',
    heightHint: 'bookOpt.headingOrnamentHeightHint',
    testId: 'heading-ornament',
    dialogTestId: 'book-opt',
    library: {
      label: 'bookOpt.addOrnamentInAssets',
      tip: 'bookOpt.addOrnamentInAssetsTip',
      testId: 'book-options-add-heading-ornament',
      /** Shown only while the library is empty, and says so in place of a reason. */
      always: false,
    },
  },
  title_page_ornament: pageOrnament('title'),
  divider_ornament: pageOrnament('divider'),
  end_page_ornament: pageOrnament('end'),
} as const;

export type TitleOrnamentRole = keyof typeof TITLE_ORNAMENTS;

type OrnamentSettings = Pick<PageOrnamentSpec, 'asset' | 'position' | 'height_mm' | 'opacity'>;
type OrnamentBounds = Pick<PageOrnamentBounds, 'height_mm' | 'opacity'>;

/**
 * Where the layout keeps a setting: a page holds its ornament as one object under its role, and a
 * chapter heading as fields that start with it. Also the id of the setting's row.
 */
const settingId = (role: TitleOrnamentRole, setting: keyof OrnamentSettings) =>
  role === 'chapter_heading_ornament' ? (`${role}_${setting}` as const) : (`${role}.${setting}` as const);

function ornamentOf(role: TitleOrnamentRole, layout: LayoutSpec): OrnamentSettings {
  if (role !== 'chapter_heading_ornament') return layout[role];
  return {
    asset: layout.chapter_heading_ornament_asset,
    position: layout.chapter_heading_ornament_position,
    height_mm: layout.chapter_heading_ornament_height_mm,
    opacity: layout.chapter_heading_ornament_opacity,
  };
}

function ornamentChange(
  role: TitleOrnamentRole,
  layout: LayoutSpec,
  change: Partial<OrnamentSettings>,
): Partial<LayoutSpec> {
  if (role !== 'chapter_heading_ornament') return { [role]: { ...layout[role], ...change } };
  return Object.fromEntries(
    Object.entries(change).map(([setting, value]) => [
      settingId(role, setting as keyof OrnamentSettings), value,
    ]),
  );
}

/**
 * Opacity art starts at when it first moves behind the title while still printing at full
 * strength, so a dark ornament does not bury the title. A UI starting point, not a core default.
 */
export const BEHIND_START_OPACITY = 0.3;

/** The change for a new ornament position: moving behind at full strength also fades the art. */
export function ornamentPositionPatch(
  role: TitleOrnamentRole,
  next: ChapterHeadingOrnamentPosition,
  layout: LayoutSpec,
  { min, max }: NumericBound,
): Partial<LayoutSpec> {
  const faded = next === 'behind' && ornamentOf(role, layout).opacity >= max;
  return ornamentChange(role, layout, {
    position: next,
    ...(faded && { opacity: Math.min(max, Math.max(min, BEHIND_START_OPACITY)) }),
  });
}

export interface OpacityPercentInputProps {
  opacity: number;
  /** The setting's own range in core, from 0 to 1. */
  bound: NumericBound;
  disabled: boolean;
  ariaLabel: string;
  title: string;
  unit: string;
  testId: string;
  onChange: (nextOpacity: number) => void;
}

/** Whole-percent view of an opacity core stores from 0 to 1. */
export function OpacityPercentInput({
  opacity,
  bound,
  disabled,
  ariaLabel,
  title,
  unit,
  testId,
  onChange,
}: OpacityPercentInputProps) {
  return (
    <QNumberInput
      ariaLabel={ariaLabel}
      title={title}
      value={Math.round(opacity * 100)}
      min={Math.round(bound.min * 100)}
      max={Math.round(bound.max * 100)}
      step={5}
      integer
      disabled={disabled}
      unit={unit}
      testId={testId}
      onChange={(pct) => onChange(pct / 100)}
    />
  );
}

interface OrnamentAccessoryProps {
  role: TitleOrnamentRole;
  showLibrary: boolean;
  dpi: ImageDiagnostic | null;
  disabled: boolean;
  t: Translate;
  onOpenAssets: () => void;
}

/** Under the ornament select: the way to the ornament library, and a resolution warning. */
function OrnamentAccessory({
  role,
  showLibrary,
  dpi,
  disabled,
  t,
  onOpenAssets,
}: OrnamentAccessoryProps) {
  if (!showLibrary && !dpi) return null;
  const { library, testId, dialogTestId } = TITLE_ORNAMENTS[role];
  return (
    <div className={styles.accessory}>
      {showLibrary && (
        <QButton
          variant="secondary"
          size="xs"
          icon={<Palette size={13} aria-hidden="true" />}
          disabled={disabled}
          title={t(library.tip)}
          testId={library.testId}
          onClick={onOpenAssets}
        >
          {t(library.label)}
        </QButton>
      )}
      {dpi && (
        <QBadge
          tone={dpi.severity === 'critical' ? 'danger' : 'warn'}
          focusable
          title={imageWarningHint(dpi, t) ?? dpiSeverityLabel(dpi.severity, t)}
          testId={`${dialogTestId}-${testId}-dpi`}
        >
          {dpi.effective_dpi != null
            ? t('images.dpiValue', { dpi: Math.floor(dpi.effective_dpi) })
            : dpiSeverityLabel(dpi.severity, t)}
        </QBadge>
      )}
    </div>
  );
}

export interface TitleOrnamentContext<TPart extends string> {
  role: TitleOrnamentRole;
  bounds: OrnamentBounds;
  /** The ornament library's ids. */
  ornaments: readonly string[];
  artworkDiagnostics: readonly ImageDiagnostic[];
  t: Translate;
  onOpenAssets: () => void;
  /** The preview part every row links to. */
  part?: TPart;
  /** Turns the whole group off, with its reason. */
  off?: (layout: LayoutSpec) => OptionsOffResult;
  note?: (layout: LayoutSpec) => OptionsNote | null;
}

/** The select for a title's ornament, with its position, height, and opacity under it. */
export function titleOrnamentField<TPart extends string = never, TView extends string = string>({
  role,
  bounds,
  ornaments,
  artworkDiagnostics,
  t,
  onOpenAssets,
  part,
  off,
  note,
}: TitleOrnamentContext<TPart>): OptionsFieldDef<LayoutSpec, TPart, TView> {
  const { library, testId, dialogTestId, ...copy } = TITLE_ORNAMENTS[role];
  const artOf = (v: LayoutSpec) => ornamentOf(role, v).asset ?? null;
  // A heading's ranges sit beside the rest of the layout's; a page's go by the setting alone.
  const row = (setting: keyof OrnamentSettings) => ({
    id: settingId(role, setting),
    boundKey: role === 'chapter_heading_ornament' ? settingId(role, setting) : setting,
    get: (v: LayoutSpec) => ornamentOf(role, v)[setting],
    set: (next: unknown, v: LayoutSpec) => ornamentChange(role, v, { [setting]: next }),
  });
  const { id, get, set } = row('asset');
  return {
    id,
    get,
    set,
    label: t(copy.label),
    title: t(copy.hint),
    control: 'select',
    nullOptionValue: '__none__',
    part,
    partTarget: true,
    testId: `select-${testId}`,
    off: (v) =>
      off?.(v) ||
      (ornaments.length === 0 &&
        !artOf(v) &&
        (!library.always || {
          text: t('assets.empty'),
          testId: `${dialogTestId}-reason-no-ornaments`,
        })),
    options: (v) => {
      const art = artOf(v);
      return [
        { value: '__none__', label: t('bookOpt.headingOrnamentNone') },
        ...ornaments.map((id) => ({ value: id, label: id })),
        ...(art && !ornaments.includes(art) ? [{ value: art, label: art }] : []),
      ];
    },
    after: ({ values }) => {
      const art = artOf(values);
      return (
        <OrnamentAccessory
          role={role}
          showLibrary={library.always || (ornaments.length === 0 && !art)}
          dpi={
            artworkDiagnostics.find(
              (d) => d.role === role && d.asset_id === art && d.severity !== 'ok',
            ) ?? null
          }
          disabled={Boolean(off?.(values))}
          t={t}
          onOpenAssets={onOpenAssets}
        />
      );
    },
    notePlacement: 'below',
    note,
    subLabel: t(copy.label),
    subTestId: `${dialogTestId}-group-art`,
    subOff: (v) => {
      if (artOf(v)) return false;
      return ornaments.length > 0
        ? {
            text: t('bookOpt.headingOrnamentPickReason'),
            testId: `${dialogTestId}-reason-${testId}`,
          }
        : true;
    },
    sub: [
      {
        id: settingId(role, 'position'),
        get: (v) => ornamentOf(role, v).position,
        label: t('bookOpt.position'),
        ariaLabel: t(copy.positionAria),
        title: t(copy.positionHint),
        control: 'segment',
        part,
        testId: `select-${testId}-position`,
        options: [
          {
            value: 'above',
            label: t('bookOpt.headingOrnamentAbove'),
            testId: `${testId}-position-above`,
          },
          {
            value: 'below',
            label: t('bookOpt.headingOrnamentBelow'),
            testId: `${testId}-position-below`,
          },
          {
            value: 'behind',
            label: t('bookOpt.headingOrnamentBehind'),
            testId: `${testId}-position-behind`,
          },
        ],
        set: (next, v) =>
          ornamentPositionPatch(role, next as ChapterHeadingOrnamentPosition, v, bounds.opacity),
      },
      {
        ...row('height_mm'),
        label: t('bookOpt.height'),
        title: t(copy.heightHint, { min: bounds.height_mm.min, max: bounds.height_mm.max }),
        control: 'number',
        step: 1,
        unit: t('unit.mm'),
        part,
        testId: `input-${testId}-height`,
      },
      {
        ...row('opacity'),
        label: t('bookOpt.opacity'),
        ariaLabel: t('bookOpt.opacity'),
        control: 'custom',
        part,
        testId: `input-${testId}-opacity`,
        off: (v) =>
          artOf(v) !== null &&
          ornamentOf(role, v).position !== 'behind' && {
            text: t('bookOpt.opacityBehindOnly'),
            tip: t('bookOpt.opacityBehindOnlyTip'),
            testId: `${dialogTestId}-reason-ornament-opacity`,
          },
        render: ({ values, disabled, onChange }) => (
          <OpacityPercentInput
            opacity={ornamentOf(role, values).opacity}
            bound={bounds.opacity}
            disabled={disabled}
            ariaLabel={t('bookOpt.opacity')}
            title={t('bookOpt.opacityHint')}
            unit={t('unit.percent')}
            testId={`input-${testId}-opacity`}
            onChange={(next) => onChange(ornamentChange(role, values, { opacity: next }))}
          />
        ),
      },
    ],
  };
}
