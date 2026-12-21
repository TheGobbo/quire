import type {
  ChapterHeadingOrnamentPosition,
  ContractBounds,
  ImageDiagnostic,
  LayoutSpec,
  NumericBound,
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

/**
 * What differs between the ornament of a chapter heading and of a divider page, by the role of its
 * image in core's diagnostics. Each holds the same four settings under its own names, so both
 * dialogs build their rows with `titleOrnamentField`.
 */
const TITLE_ORNAMENTS = {
  chapter_heading_ornament: {
    asset: 'chapter_heading_ornament_asset',
    position: 'chapter_heading_ornament_position',
    height: 'chapter_heading_ornament_height_mm',
    opacity: 'chapter_heading_ornament_opacity',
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
  divider_ornament: {
    asset: 'divider_ornament_asset',
    position: 'divider_ornament_position',
    height: 'divider_ornament_height_mm',
    opacity: 'divider_ornament_opacity',
    label: 'pageDesign.tabOrnament',
    hint: 'pageDesign.ornamentHint',
    positionAria: 'pageDesign.ornamentPositionAria',
    positionHint: 'pageDesign.ornamentPositionHint',
    heightHint: 'pageDesign.ornamentHeightHint',
    testId: 'divider-ornament',
    dialogTestId: 'book-pages',
    library: {
      label: 'pageDesign.manageOrnaments',
      tip: 'pageDesign.manageOrnamentsTip',
      testId: 'book-pages-manage-ornaments',
      always: true,
    },
  },
} as const;

export type TitleOrnamentRole = keyof typeof TITLE_ORNAMENTS;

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
  bounds: ContractBounds['layout'],
): Partial<LayoutSpec> {
  const { position, opacity } = TITLE_ORNAMENTS[role];
  const { min, max } = bounds[opacity];
  if (next !== 'behind' || layout[opacity] < max) return { [position]: next };
  return { [position]: next, [opacity]: Math.min(max, Math.max(min, BEHIND_START_OPACITY)) };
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
  bounds: ContractBounds['layout'];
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
  const { asset, position, height, opacity, library, testId, dialogTestId, ...copy } =
    TITLE_ORNAMENTS[role];
  const artOf = (v: LayoutSpec) => v[asset] ?? null;
  return {
    id: asset,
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
        id: position,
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
          ornamentPositionPatch(role, next as ChapterHeadingOrnamentPosition, v, bounds),
      },
      {
        id: height,
        label: t('bookOpt.height'),
        title: t(copy.heightHint, { min: bounds[height].min, max: bounds[height].max }),
        control: 'number',
        step: 1,
        unit: t('unit.mm'),
        part,
        testId: `input-${testId}-height`,
      },
      {
        id: opacity,
        label: t('bookOpt.opacity'),
        ariaLabel: t('bookOpt.opacity'),
        control: 'custom',
        boundKey: opacity,
        part,
        testId: `input-${testId}-opacity`,
        off: (v) =>
          artOf(v) !== null &&
          v[position] !== 'behind' && {
            text: t('bookOpt.opacityBehindOnly'),
            tip: t('bookOpt.opacityBehindOnlyTip'),
            testId: `${dialogTestId}-reason-ornament-opacity`,
          },
        render: ({ values, disabled, onChange }) => (
          <OpacityPercentInput
            opacity={values[opacity]}
            bound={bounds[opacity]}
            disabled={disabled}
            ariaLabel={t('bookOpt.opacity')}
            title={t('bookOpt.opacityHint')}
            unit={t('unit.percent')}
            testId={`input-${testId}-opacity`}
            onChange={(next) => onChange({ [opacity]: next })}
          />
        ),
      },
    ],
  };
}
