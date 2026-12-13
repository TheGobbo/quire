import type { ReactElement } from 'react';
import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { normalizeNotes, resolveOffState } from '@/ui/options';
import {
  verifyOptionsBounds,
  verifyOptionsFields,
  verifyOptionsParts,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import {
  buildSplitsSections,
  SPLITS_PARTS,
  type SplitsFormValues,
  type SplitsOptionsContext,
  type SplitsSection,
} from './splits.options';

const i18n = createTranslator('en', null);

const VALUES: SplitsFormValues = {
  targetPages: 300,
  keepGroups: true,
  subtitlePattern: 'Book {n} of {total}',
};

function makeSections(overrides: Partial<SplitsOptionsContext> = {}): readonly SplitsSection[] {
  return buildSplitsSections({
    i18n,
    applying: false,
    suggestion: { books: 3, largestPages: 180, overshoot: false, pending: false },
    suggestionApplied: false,
    insideGroupTitle: null,
    onSuggest: () => {},
    ...overrides,
  });
}

function field(sections: readonly SplitsSection[], id: string) {
  const found = sections[0].items.find((item) => item.id === id);
  if (!found || 'kind' in found) throw new Error(`missing field ${id}`);
  return found;
}

describe('Split into Books options definition contracts', () => {
  it('passes structure, ContractBounds and preview-part invariants', () => {
    const sections = makeSections();
    expect(verifyOptionsStructure(sections, VALUES)).toEqual([]);

    const bounds = verifyOptionsBounds(sections, TEST_CONTRACT_BOUNDS);
    expect(bounds.violations).toEqual([]);
    expect(bounds.boundKeys).toEqual(['split_target_pages']);

    const parts = verifyOptionsParts(sections, VALUES, SPLITS_PARTS);
    expect(parts.violations).toEqual([]);
    expect([...parts.seenParts].sort()).toEqual([...SPLITS_PARTS].sort());
  });

  it('keeps every e2e test id on its control', () => {
    const ids = fieldTestIds(makeSections());
    expect(ids).toEqual(['split-target-pages', 'split-keep-groups', 'split-subtitle-pattern']);
  });

  it('holds every editable setting while Apply runs, and none otherwise', () => {
    for (const applying of [false, true]) {
      const violations = verifyOptionsFields(makeSections({ applying }), (f) => {
        if (f.control === 'custom') return null;
        const off = resolveOffState(f.off?.(VALUES)).disabled;
        return off === applying ? null : `${f.id} off=${off} while applying=${applying}`;
      });
      expect(violations).toEqual([]);
    }
  });

  it('warns under Keep groups only while it is on and a split falls inside a group', () => {
    const keepGroupsNotes = (insideGroupTitle: string | null, keepGroups: boolean) => {
      const f = field(makeSections({ insideGroupTitle }), 'keepGroups');
      return normalizeNotes(f.note?.({ ...VALUES, keepGroups }));
    };
    expect(keepGroupsNotes(null, true)).toEqual([]);
    expect(keepGroupsNotes('Part One', false)).toEqual([]);
    const [note] = keepGroupsNotes('Part One', true);
    expect(note.tone).toBe('warn');
    expect(note.text).toContain('Part One');
  });

  it('holds Suggest busy until the suggestion is the one for the settings shown, and reads it out under the button', () => {
    const suggestRow = (pending: boolean) =>
      field(makeSections({ suggestion: { books: 3, largestPages: 180, overshoot: false, pending } }), 'suggest');
    const button = (pending: boolean) =>
      suggestRow(pending).render?.({} as never) as ReactElement<{ busy: boolean; testId: string }>;
    expect(button(true).props).toMatchObject({ busy: true, testId: 'split-suggest' });
    expect(button(false).props.busy).toBe(false);
    const [note] = normalizeNotes(suggestRow(false).note?.(VALUES));
    expect(note).toMatchObject({ tone: 'muted', testId: 'split-suggestion-summary' });
    expect(note.text).toMatch(/^3 books/);
    expect(normalizeNotes(field(makeSections({ suggestion: null }), 'suggest').note?.(VALUES))).toEqual([]);
  });

  it('shows the chapter list after the settings only when the caller places it there', () => {
    expect(makeSections()[0].after).toBeUndefined();
    const list = 'chapter list';
    expect(makeSections({ after: list })[0].after?.(VALUES)).toBe(list);
  });
});

function fieldTestIds(sections: readonly SplitsSection[]): string[] {
  return sections[0].items.flatMap((item) => ('kind' in item || !item.testId ? [] : [item.testId]));
}
