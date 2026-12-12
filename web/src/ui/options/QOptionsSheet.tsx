import { QSectionHeading } from '../QPrimitives';
import { QOptionsField, QOptionsNote } from './QOptionsField';
import {
  isOptionsGroup,
  type OptionsBoundsMap,
  type OptionsFieldDef,
  type OptionsGroupDef,
  type OptionsLinkResolver,
  type OptionsSectionDef,
  type OptionsViewResolver,
  resolveOffState,
} from './optionsTypes';
import styles from './options.module.css';

export interface QOptionsSheetProps<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
> {
  section: OptionsSectionDef<V, TPart, TView>;
  values: NoInfer<V>;
  bounds?: OptionsBoundsMap;
  onChange: (
    patch: Partial<NoInfer<V>>,
    field?: OptionsFieldDef<NoInfer<V>, TPart, TView>,
  ) => void;
  linkProps?: OptionsLinkResolver<TPart>;
  onPartHover?: (part: TPart | null) => void;
  onFieldFocus?: (
    field: OptionsFieldDef<NoInfer<V>, TPart, TView>,
    partOverride?: TPart,
    viewOverride?: OptionsViewResolver<NoInfer<V>, TView>,
  ) => void;
  onFieldBlur?: () => void;
  /** Omit the section heading when an outer shell renders it instead. */
  hideHeading?: boolean;
  className?: string;
}

function renderGroup<V extends object, TPart extends string, TView extends string>(
  group: OptionsGroupDef<V, TPart, TView>,
  values: V,
  bounds: OptionsBoundsMap | undefined,
  onChange: (patch: Partial<V>, field: OptionsFieldDef<V, TPart, TView>) => void,
  linkProps: OptionsLinkResolver<TPart> | undefined,
  onPartHover: ((part: TPart | null) => void) | undefined,
  onFieldFocus:
    | ((
        field: OptionsFieldDef<V, TPart, TView>,
        partOverride?: TPart,
        viewOverride?: OptionsViewResolver<V, TView>,
      ) => void)
    | undefined,
  onFieldBlur: (() => void) | undefined,
) {
  if (group.show && !group.show(values)) return null;
  const visibleFields = group.fields.filter((f) => !f.show || f.show(values));
  if (visibleFields.length === 0) return null;
  const off = resolveOffState(group.off?.(values));

  return (
    <div
      key={group.id}
      className={styles.optGroup}
      role="group"
      aria-label={group.label}
      data-group={group.id}
      data-off={off.disabled ? '' : undefined}
      data-testid={group.testId}
    >
      <p className={styles.optGroupLabel}>{group.label}</p>
      <div className={styles.optSubs} aria-disabled={off.disabled ? 'true' : undefined}>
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
            onPartHover={onPartHover}
            onFieldFocus={onFieldFocus}
            onFieldBlur={onFieldBlur}
          />
        ))}
      </div>
      {off.note && (
        <p className={styles.optGroupWhy}>
          <QOptionsNote note={off.note} />
        </p>
      )}
    </div>
  );
}

/**
 * Property-sheet renderer for one options section. Every row aligns on one label column and one
 * control edge, with indented sub-setting threads and single-dimmed off groups.
 */
export function QOptionsSheet<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
>({
  section,
  values,
  bounds,
  onChange,
  linkProps,
  onPartHover,
  onFieldFocus,
  onFieldBlur,
  hideHeading = false,
  className,
}: QOptionsSheetProps<V, TPart, TView>) {
  const handleChange = (patch: Partial<V>, field: OptionsFieldDef<V, TPart, TView>) => {
    onChange(patch, field);
  };

  return (
    <section
      className={`${styles.optSection} ${className ?? ''}`}
      data-q-slot="options-sheet"
      data-section={section.id}
      data-testid={section.testId}
    >
      {!hideHeading && (
        <QSectionHeading ruled icon={section.icon}>
          {section.label}
        </QSectionHeading>
      )}
      <div className={styles.optSheet}>
        {section.items.map((item) => {
          if (isOptionsGroup(item)) {
            return renderGroup(
              item,
              values,
              bounds,
              handleChange,
              linkProps,
              onPartHover,
              onFieldFocus,
              onFieldBlur,
            );
          }
          return (
            <QOptionsField
              key={item.id}
              field={item}
              values={values}
              bounds={bounds}
              onChange={handleChange}
              linkProps={linkProps}
              onPartHover={onPartHover}
              onFieldFocus={onFieldFocus}
              onFieldBlur={onFieldBlur}
            />
          );
        })}
        {section.after?.(values)}
      </div>
    </section>
  );
}
