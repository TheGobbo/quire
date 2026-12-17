import {
  getOptionsBound,
  normalizeLinkParts,
  type OptionsBoundsMap,
  type OptionsFieldDef,
  type OptionsSectionDef,
} from './optionsTypes';
import { findOwnerForSelector, resolveTargetView, walkSectionFields } from './useOptionsState';

export interface BoundsVerificationResult {
  boundKeys: string[];
  violations: string[];
}

/**
 * Verifies every numeric/slider/explicitly-bounded field in `sections` resolves to a valid
 * `min <= default <= max` entry in `bounds`.
 */
export function verifyOptionsBounds<V, TPart extends string = string, TView extends string = string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  bounds: OptionsBoundsMap,
): BoundsVerificationResult {
  const boundKeys: string[] = [];
  const violations: string[] = [];
  walkSectionFields(sections, ({ field }) => {
    if (field.control === 'number' || field.control === 'slider' || field.boundKey) {
      const key = field.boundKey ?? field.id;
      const bound = getOptionsBound(bounds, key);
      if (!bound) {
        violations.push(`field ${field.id} missing bound "${key}"`);
        return;
      }
      if (bound.min > bound.default || bound.default > bound.max) {
        violations.push(
          `bound "${key}" has invalid range [${bound.min}, ${bound.default}, ${bound.max}]`,
        );
        return;
      }
      boundKeys.push(key);
    }
  });
  return { boundKeys, violations };
}

export interface PartsVerificationResult {
  seenParts: Set<string>;
  violations: string[];
}

/**
 * Verifies every preview link part referenced by fields or chips exists in `validParts`.
 */
export function verifyOptionsParts<V, TPart extends string = string, TView extends string = string>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  validParts: readonly string[],
): PartsVerificationResult {
  const allowed = new Set<string>(validParts);
  const seenParts = new Set<string>();
  const violations: string[] = [];

  walkSectionFields(sections, ({ field }) => {
    for (const part of normalizeLinkParts(field.part)) {
      if (!allowed.has(part)) {
        violations.push(`orphan part "${part}" on field ${field.id}`);
      } else {
        seenParts.add(part);
      }
    }
    if (field.chips) {
      const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
      for (const chip of chips) {
        if (!chip.part) continue;
        if (!allowed.has(chip.part)) {
          violations.push(`orphan chip part "${chip.part}" on field ${field.id}`);
        } else {
          seenParts.add(chip.part);
        }
      }
    }
  });

  return { seenParts, violations };
}

/**
 * Verifies section ids are unique, field ids within each section are unique, and every field
 * exposes a non-empty accessible label (`label`, `ariaLabel`, or `control === 'custom'`).
 */
export function verifyOptionsStructure<
  V,
  TPart extends string = string,
  TView extends string = string,
>(sections: readonly OptionsSectionDef<V, TPart, TView>[], values: V): string[] {
  const violations: string[] = [];
  const sectionIds = new Set<string>();
  for (const sec of sections) {
    if (!sec.id.trim()) violations.push('empty section id');
    if (sectionIds.has(sec.id)) violations.push(`duplicate section id "${sec.id}"`);
    sectionIds.add(sec.id);
    if (!sec.label.trim()) violations.push(`section "${sec.id}" has empty label`);
  }

  const seenPerSection = new Map<string, Set<string>>();
  walkSectionFields(sections, ({ field, section }) => {
    let bucket = seenPerSection.get(section.id);
    if (!bucket) {
      bucket = new Set<string>();
      seenPerSection.set(section.id, bucket);
    }
    if (bucket.has(field.id)) {
      violations.push(`duplicate field id "${field.id}" in section "${section.id}"`);
    }
    bucket.add(field.id);

    const resolvedLabel =
      typeof field.label === 'function' ? field.label(values) : field.label;
    const hasAccessibleLabel =
      Boolean(resolvedLabel?.trim()) ||
      Boolean(field.ariaLabel?.trim()) ||
      (field.control === 'button' && Boolean(field.buttonLabel?.trim()));
    if (field.control !== 'custom' && !hasAccessibleLabel) {
      violations.push(`field "${field.id}" in section "${section.id}" missing label/ariaLabel`);
    }
  });

  return violations;
}

// A whole word or phrase, in any case, so "Off" does not match "offset".
function namesWord(text: string, phrase: string): boolean {
  const escaped = phrase.trim().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  return escaped !== '' && new RegExp(`(?<![\\p{L}\\p{N}])${escaped}(?![\\p{L}\\p{N}])`, 'iu').test(text);
}

/** Controls that hold a setting and have no built-in choice tips (`case` buttons name their case). */
const HELP_CONTROLS: ReadonlySet<string> = new Set([
  'number', 'slider', 'select', 'segment', 'switch', 'text', 'chips',
]);

/**
 * Verifies every setting drawn by a built-in control explains itself: a `title` tip on the field,
 * or on each of its choices. A `custom` control draws its own help, which a definition cannot show.
 * `selfEvident` lists the ids whose label alone says it all; listing a field that has a tip is a
 * violation too. A select's help stays the same whichever option is chosen, so it never names one
 * of its own options.
 */
export function verifyOptionsHelp<
  V,
  TPart extends string = string,
  TView extends string = string,
>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  selfEvident: readonly string[] = [],
): string[] {
  const exempt = new Set(selfEvident);
  const violations: string[] = [];
  const explained = ({ id }: { id: string }) => {
    if (exempt.has(id)) violations.push(`field "${id}" has a help tip and needs no exemption`);
  };
  walkSectionFields(sections, ({ field }) => {
    if (!HELP_CONTROLS.has(field.control)) return;
    const title = typeof field.title === 'function' ? field.title(values, false) : field.title;
    const chips = typeof field.chips === 'function' ? field.chips(values) : field.chips;
    const options = typeof field.options === 'function' ? field.options(values) : field.options;
    if (field.control === 'select' && title) {
      for (const { label } of options ?? []) {
        if (namesWord(title, label)) violations.push(`field "${field.id}" help names its option "${label}"`);
      }
    }
    if (title?.trim()) return explained(field);
    const choices: readonly object[] = chips ?? options ?? [];
    if (choices.length > 0 && choices.every((choice) => 'title' in choice && choice.title)) {
      return explained(field);
    }
    if (!exempt.has(field.id)) violations.push(`field "${field.id}" has no help tip`);
  });
  return violations;
}

/**
 * Extracts top-level property names from an exported object type alias in generated `core.ts`.
 */
export function extractCoreStructKeys(coreTsSource: string, typeName: string): Set<string> {
  const start = coreTsSource.indexOf(`export type ${typeName} = {`);
  if (start < 0) {
    throw new Error(`generated core.ts missing ${typeName}`);
  }
  let depth = 0;
  let bodyStart = -1;
  let bodyEnd = -1;
  for (let i = start; i < coreTsSource.length; i += 1) {
    const ch = coreTsSource[i];
    if (ch === '{') {
      if (depth === 0) bodyStart = i + 1;
      depth += 1;
    } else if (ch === '}') {
      depth -= 1;
      if (depth === 0) {
        bodyEnd = i;
        break;
      }
    }
  }
  if (bodyStart < 0 || bodyEnd < 0) {
    throw new Error(`unterminated struct ${typeName} in generated core.ts`);
  }
  const body = coreTsSource.slice(bodyStart, bodyEnd).replace(/\/\*[\s\S]*?\*\//g, '');
  const keys = new Set<string>();
  for (const m of body.matchAll(/(?:^|[,{])\s*([a-z0-9_]+)\??\s*:/g)) {
    keys.add(m[1]);
  }
  return keys;
}

/**
 * Verifies static/derived option lists for each named select or segmented field match `expected`.
 */
export function verifyOptionsEnumSets<
  V,
  TPart extends string = string,
  TView extends string = string,
>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  expected: Record<string, readonly string[]>,
): string[] {
  const byId = new Map<string, readonly string[]>();
  walkSectionFields(sections, ({ field }) => {
    if (!field.options) return;
    const opts = typeof field.options === 'function' ? field.options(values) : field.options;
    byId.set(
      field.id,
      opts.map((o) => o.value),
    );
  });

  const violations: string[] = [];
  for (const [id, want] of Object.entries(expected)) {
    const got = byId.get(id);
    if (!got) {
      violations.push(`missing options for field "${id}"`);
      continue;
    }
    if (got.length !== want.length || got.some((v, idx) => v !== want[idx])) {
      violations.push(`enum options mismatch for "${id}": got [${got.join(', ')}], expected [${want.join(', ')}]`);
    }
  }
  return violations;
}

/**
 * Verifies every field matches `matcher` (or returns a violation string).
 */
export function verifyOptionsFields<
  V,
  TPart extends string = string,
  TView extends string = string,
>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  check: (field: OptionsFieldDef<V, TPart, TView>, sectionId: string) => string | null,
): string[] {
  const violations: string[] = [];
  walkSectionFields(sections, ({ field, section }) => {
    const err = check(field, section.id);
    if (err) violations.push(err);
  });
  return violations;
}

/**
 * Verifies spotlight/reveal CSS selectors route to their owning section and target preview view.
 */
export function verifyOptionsRevealSelectors<
  V,
  TPart extends string = string,
  TView extends string = string,
>(
  sections: readonly OptionsSectionDef<V, TPart, TView>[],
  values: V,
  availableViews: readonly TView[],
  fallbackView: TView,
  cases: ReadonlyArray<readonly [selector: string, expectedSection: string, expectedView: TView]>,
): string[] {
  const violations: string[] = [];
  for (const [selector, expectedSection, expectedView] of cases) {
    const hit = findOwnerForSelector(sections, values, selector);
    if (!hit) {
      violations.push(`selector ${selector} did not match any field`);
      continue;
    }
    if (hit.section.id !== expectedSection) {
      violations.push(
        `selector ${selector} routed to section "${hit.section.id}", expected "${expectedSection}"`,
      );
    }
    const resolved =
      resolveTargetView(values, fallbackView, hit.section, hit.field, availableViews) ?? fallbackView;
    if (resolved !== expectedView) {
      violations.push(
        `selector ${selector} routed to view "${resolved}", expected "${expectedView}"`,
      );
    }
  }
  return violations;
}
