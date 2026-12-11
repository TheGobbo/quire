import { QSectionHeading, QSubGroup } from '../QPrimitives';
import { QOptionsField, QOptionsNote } from './QOptionsField';
import {
  isOptionsGroup,
  type OptionsBoundsMap,
  type OptionsGroupDef,
  type OptionsLinkResolver,
  type OptionsSectionDef,
  resolveOffState,
} from './optionsTypes';
import styles from './sheet.module.css';

export interface QOptionsSheetProps<V extends object> {
  section: OptionsSectionDef<V>;
  values: NoInfer<V>;
  bounds?: OptionsBoundsMap<NoInfer<V>>;
  onChange: (patch: Partial<NoInfer<V>>) => void;
  linkProps?: OptionsLinkResolver;
  /** Omit the section heading when an outer shell renders it instead. */
  hideHeading?: boolean;
  className?: string;
}

function renderGroup<V extends object>(
  group: OptionsGroupDef<V>,
  values: V,
  bounds: OptionsBoundsMap<V> | undefined,
  onChange: (patch: Partial<V>) => void,
  linkProps: OptionsLinkResolver | undefined,
) {
  if (group.show && !group.show(values)) return null;
  const visibleFields = group.fields.filter((f) => !f.show || f.show(values));
  if (visibleFields.length === 0) return null;
  const off = resolveOffState(group.off?.(values));

  return (
    <QSubGroup key={group.id} label={group.label} off={off.disabled} testId={group.testId}>
      <div className={styles.subGroupBody}>
        {off.note && (
          <div className={styles.subGroupReason}>
            <QOptionsNote note={off.note} />
          </div>
        )}
        <div className={styles.sheetGrid} data-q-options-grid="">
          {visibleFields.map((field) => (
            <QOptionsField
              key={field.id}
              field={field}
              values={values}
              bounds={bounds}
              onChange={onChange}
              parentDisabled={off.disabled}
              suppressOffNote={off.disabled}
              linkProps={linkProps}
            />
          ))}
        </div>
      </div>
    </QSubGroup>
  );
}

/**
 * Pattern-agnostic options property sheet for a single section. Renders a ruled section header,
 * top-level fields (2-column grid or vertical stack), grouped sub-settings, single-reason off
 * propagation, and inline notes without committing to any outer dialog navigation pattern.
 */
export function QOptionsSheet<V extends object>({
  section,
  values,
  bounds,
  onChange,
  linkProps,
  hideHeading = false,
  className,
}: QOptionsSheetProps<V>) {
  const layout = section.layout ?? 'grid';

  // Partition contiguous runs of fields vs explicit `QSubGroup` blocks so fields share one grid
  // while groups span full width cleanly.
  const runs: Array<
    | { kind: 'fields'; items: Array<Exclude<(typeof section.items)[number], OptionsGroupDef<V>>> }
    | { kind: 'group'; group: OptionsGroupDef<V> }
  > = [];

  for (const item of section.items) {
    if (isOptionsGroup(item)) {
      runs.push({ kind: 'group', group: item });
    } else {
      const prev = runs.at(-1);
      if (prev && prev.kind === 'fields') prev.items.push(item);
      else runs.push({ kind: 'fields', items: [item] });
    }
  }

  return (
    <div
      className={`${styles.sheetSection} ${className ?? ''}`}
      data-q-slot="options-sheet"
      data-testid={section.testId}
    >
      {!hideHeading && (
        <QSectionHeading ruled icon={section.icon}>
          {section.label}
        </QSectionHeading>
      )}
      {runs.map((run, idx) => {
        if (run.kind === 'group') {
          return renderGroup(run.group, values, bounds, onChange, linkProps);
        }
        const visible = run.items.filter((f) => !f.show || f.show(values));
        if (visible.length === 0) return null;
        return (
          <div
            key={`run-${idx}`}
            className={layout === 'stack' ? styles.sheetStack : styles.sheetGrid}
            data-q-options-grid={layout === 'stack' ? undefined : ''}
          >
            {visible.map((field) => (
              <QOptionsField
                key={field.id}
                field={field}
                values={values}
                bounds={bounds}
                onChange={onChange}
                linkProps={linkProps}
              />
            ))}
          </div>
        );
      })}
    </div>
  );
}
