import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { normalizeNotes, resolveOffState } from '@/ui/options';
import {
  verifyOptionsBounds,
  verifyOptionsFields,
  verifyOptionsParts,
  verifyOptionsHelp,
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
    expect(verifyOptionsHelp(sections, VALUES)).toEqual([]);

    const bounds = verifyOptionsBounds(sections, TEST_CONTRACT_BOUNDS);
    expect(bounds.violations).toEqual([]);
    expect(bounds.boundKeys).toEqual(['split_target_pages']);

    const parts = verifyOptionsParts(sections, VALUES, SPLITS_PARTS);
    expect(parts.violations).toEqual([]);
    expect([...parts.seenParts].sort()).toEqual([...SPLITS_PARTS].sort());
  });

  it('keeps every e2e test id on its control', () => {
    const ids = fieldTestIds(makeSections());
    expect(ids).toEqual(['split-target-pages', 'split-suggest', 'split-keep-groups', 'split-subtitle-pattern']);
  });

  it('holds every editable setting while Apply runs, and none otherwise', () => {
    for (const applying of [false, true]) {
      const violations = verifyOptionsFields(makeSections({ applying }), (f) => {
        if (f.control === 'custom') return null;
        if (f.control === 'button') {
          return (f.buttonHeld?.(VALUES) ?? false) === applying ? null : `${f.id} held while applying=${applying}`;
        }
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
    const suggestRow = (overrides: Partial<SplitsOptionsContext>) => field(makeSections(overrides), 'suggest');
    const summary = (pending: boolean) => ({ books: 3, largestPages: 180, overshoot: false, pending });
    expect(suggestRow({ suggestion: summary(true) }).buttonBusy?.(VALUES)).toBe(true);
    expect(suggestRow({ suggestion: summary(false) }).buttonBusy?.(VALUES)).toBe(false);
    // Off with nothing to apply: no suggestion yet, or the bar already holds it.
    expect(resolveOffState(suggestRow({ suggestion: summary(false) }).off?.(VALUES)).disabled).toBe(false);
    expect(resolveOffState(suggestRow({ suggestion: null }).off?.(VALUES)).disabled).toBe(true);
    expect(resolveOffState(suggestRow({ suggestionApplied: true }).off?.(VALUES)).disabled).toBe(true);
    const [note] = normalizeNotes(suggestRow({ suggestion: summary(false) }).note?.(VALUES));
    expect(note).toMatchObject({ tone: 'muted', testId: 'split-suggestion-summary' });
    expect(note.text).toMatch(/^3 books/);
    expect(normalizeNotes(suggestRow({ suggestion: null }).note?.(VALUES))).toEqual([]);
    // A stale suggestion that overshoots is not shown as a current warning.
    const [staleNote] = normalizeNotes(
      suggestRow({ suggestion: { books: 3, largestPages: 900, overshoot: true, pending: true } }).note?.(VALUES),
    );
    expect(staleNote.tone).toBe('muted');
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
