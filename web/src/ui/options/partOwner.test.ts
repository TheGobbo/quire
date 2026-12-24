import { describe, expect, it } from 'vitest';
import type { OptionsSectionDef } from './optionsTypes';
import { findOwnerForSelector, findPartOwner, walkShownFields } from './useOptionsState';

type Part = 'art' | 'glyph' | 'rule' | 'gone';

interface Values {
  hasLibrary: boolean;
  art: string | null;
  showRuleSection: boolean;
}

const glyph = { id: 'glyph', label: 'Glyph', control: 'text', part: 'glyph', partTarget: true, testId: 'input-glyph' } as const;

// The same glyph field sits under the art picker while a library exists and stands alone otherwise,
// the shape Book Options uses for its scene break.
const SECTIONS: OptionsSectionDef<Values, Part>[] = [
  {
    id: 'scene',
    label: 'Scene',
    items: [
      {
        id: 'art',
        label: 'Art',
        control: 'select',
        part: 'art',
        show: (v) => v.hasLibrary,
        sub: [
          { ...glyph, show: (v) => !v.art },
          { id: 'height', label: 'Height', control: 'number', part: 'art', partTarget: true, show: (v) => Boolean(v.art) },
          { id: 'tint', label: 'Tint', control: 'text', part: 'gone', show: () => false },
        ],
      },
      { ...glyph, id: 'glyph_standalone', show: (v) => !v.hasLibrary },
    ],
  },
  {
    id: 'rules',
    label: 'Rules',
    show: (v) => v.showRuleSection,
    items: [{ id: 'rule', label: 'Rule', control: 'switch', part: 'rule', partTarget: true }],
  },
];

const shownIds = (values: Values) => {
  const ids: string[] = [];
  walkShownFields(SECTIONS, values, ({ field, shown }) => {
    if (shown) ids.push(field.id);
  });
  return ids;
};

describe('options part owner', () => {
  it('counts a field as shown only when its section, group, ancestors and itself show', () => {
    expect(shownIds({ hasLibrary: false, art: null, showRuleSection: false })).toEqual(['glyph_standalone']);
    expect(shownIds({ hasLibrary: true, art: 'vine', showRuleSection: true })).toEqual(['art', 'height', 'rule']);
  });

  it('never leads a part click to a field under a hidden parent', () => {
    const noLibrary = { hasLibrary: false, art: null, showRuleSection: true };
    expect(findPartOwner(SECTIONS, noLibrary, 'glyph')?.field.id).toBe('glyph_standalone');
    const library = { hasLibrary: true, art: null, showRuleSection: true };
    expect(findPartOwner(SECTIONS, library, 'glyph')?.field.id).toBe('glyph');
  });

  it('prefers a shown part target, then a shown owner, then the nearest shown ancestor', () => {
    const withArt = { hasLibrary: true, art: 'vine', showRuleSection: true };
    expect(findPartOwner(SECTIONS, withArt, 'art')?.field.id).toBe('height');
    const noArt = { hasLibrary: true, art: null, showRuleSection: true };
    expect(findPartOwner(SECTIONS, noArt, 'art')?.field.id).toBe('art');
    expect(findPartOwner(SECTIONS, noArt, 'gone')?.field.id).toBe('art');
    expect(findPartOwner(SECTIONS, { ...noArt, showRuleSection: false }, 'rule')).toBeNull();
  });

  it('reveals a selector on its shown field, or on the nearest shown ancestor of a hidden one', () => {
    const noLibrary = { hasLibrary: false, art: null, showRuleSection: true };
    expect(findOwnerForSelector(SECTIONS, noLibrary, '[data-testid="input-glyph"]')?.field.id).toBe(
      'glyph_standalone',
    );
    const withArt = { hasLibrary: true, art: 'vine', showRuleSection: true };
    expect(findOwnerForSelector(SECTIONS, withArt, '[data-field="art"] [data-q-slot="select"] button')?.field.id)
      .toBe('art');
    const owner = findOwnerForSelector(SECTIONS, withArt, '[data-testid="input-glyph"]');
    expect(owner?.field.id).toBe('art');
    expect(owner?.section.id).toBe('scene');
  });
});
