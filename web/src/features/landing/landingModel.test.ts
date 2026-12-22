import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import type { ShelfEntry } from '@/client/shelf';
import type { TutorialProgress } from '@/features/tutorial/progress';
import { deriveLanding, type LandingInput, SHELF_CELLS } from './landingModel';

const LANDING_DIR = path.dirname(fileURLToPath(import.meta.url));

const entry = (id: string): ShelfEntry => ({
  id,
  title: `Book ${id}`,
  savedAtUnix: 1_700_000_000,
  sizeBytes: 1,
  lockState: 'idle',
  checkpoints: [],
});
const entries = (n: number) => Array.from({ length: n }, (_, i) => entry(`b${i + 1}`));
const progress = (status: 'active' | 'done', bookId: string): TutorialProgress => ({
  v: 3,
  bookId,
  step: 4,
  total: 10,
  status,
  updatedAt: 1,
});
const input = (over: Partial<LandingInput> = {}): LandingInput => ({
  entries: [],
  progress: null,
  recoveredDraft: null,
  usage: { atCapacity: false },
  native: false,
  ...over,
});
const ids = (m: ReturnType<typeof deriveLanding>) => m.books.map((b) => b.entry.id);

describe('deriveLanding mode', () => {
  it('is first-visit with no entries, no active tutorial and no recovered draft', () => {
    const m = deriveLanding(input());
    expect(m.mode).toBe('first-visit');
    expect(m.tutorial).toBe('start');
    expect(m.trailing).toBe('import');
    expect(m.head).toEqual({ formatGuide: true, tutorial: false, manage: false });
    expect(deriveLanding(input({ entries: entries(1) })).mode).toBe('shelf');
    for (const bookId of ['', 'deleted-elsewhere']) {
      expect(deriveLanding(input({ progress: progress('done', bookId) }))).toEqual(m);
      expect(deriveLanding(input({ progress: progress('active', bookId) })).mode).toBe('shelf');
    }
    expect(deriveLanding(input({ progress: progress('done', ''), entries: entries(1) })).mode).toBe('shelf');
    expect(deriveLanding(input({ progress: progress('done', ''), recoveredDraft: entry('r') })).mode).toBe('shelf');
    expect(deriveLanding(input({ recoveredDraft: entry('r') })).mode).toBe('shelf');
  });
});

describe('deriveLanding tutorial', () => {
  it('identifies the tutorial card and cover by native library identity, including legacy entries', () => {
    for (const bookKey of [undefined, 'original']) {
      for (const listedKey of [undefined, 'original', 'replacement']) {
        const listed = { ...entry('same-title'), bookKey: listedKey };
        const landing = (status: 'active' | 'done') => deriveLanding(input({
          native: true,
          entries: [listed],
          progress: { ...progress(status, listed.id), bookKey },
        }));
        const same = listedKey === bookKey;
        expect(ids(landing('active'))).toEqual(same ? [] : [listed.id]);
        expect(landing('done').books[0].cover).toBe(same ? 'tutorial' : 'leaf');
      }
    }
  });

  it('hides the active tutorial book behind its card', () => {
    const m = deriveLanding(input({ entries: entries(3), progress: progress('active', 'b2') }));
    expect(m.tutorial).toBe('active');
    expect(ids(m)).toEqual(['b1', 'b3']);
    expect(m.head).toEqual({ formatGuide: true, tutorial: false, manage: true });
    const alone = deriveLanding(input({ entries: entries(1), progress: progress('active', 'b1') }));
    expect(alone.head.manage).toBe(false);
  });

  it('keeps showing the card when the tutorial book is not on the shelf', () => {
    const m = deriveLanding(input({ entries: entries(2), progress: progress('active', 'gone') }));
    expect(m.tutorial).toBe('active');
    expect(ids(m)).toEqual(['b1', 'b2']);
  });

  it('turns the finished tutorial book into an ordinary book with the sample cover', () => {
    const m = deriveLanding(input({ entries: entries(3), progress: progress('done', 'b2') }));
    expect(m.tutorial).toBeNull();
    expect(m.books.map((b) => b.cover)).toEqual(['leaf', 'tutorial', 'leaf']);
    expect(m.head).toEqual({ formatGuide: true, tutorial: true, manage: true });
  });

  it('gives every book a leaf when the tutorial is active', () => {
    const m = deriveLanding(input({ entries: entries(2), progress: progress('active', 'b1') }));
    expect(m.books.every((b) => b.cover === 'leaf')).toBe(true);
  });
});

describe('deriveLanding recovered draft', () => {
  it('leaves the recovered book out of the grid', () => {
    const m = deriveLanding(input({ entries: entries(3), recoveredDraft: entry('b2') }));
    expect(m.recovered?.id).toBe('b2');
    expect(ids(m)).toEqual(['b1', 'b3']);
  });

  it('shows the bar, not the tutorial card, when the browser ran out of memory on the tutorial book', () => {
    const m = deriveLanding(
      input({
        entries: entries(3),
        progress: progress('active', 'b2'),
        recoveredDraft: { ...entry('b2'), afterOom: true },
      }),
    );
    expect(m.recovered?.id).toBe('b2');
    expect(m.recovered?.afterOom).toBe(true);
    expect(m.tutorial).toBeNull();
    expect(ids(m)).toEqual(['b1', 'b3']);
    // The tutorial is still in progress, so the head offers no fresh start.
    expect(m.head.tutorial).toBe(false);
  });

  it('shows the tutorial card, not the bar, for an unsaved native draft of the tutorial book', () => {
    const draft = entry('draft-tutorial');
    const m = deriveLanding(
      input({
        entries: entries(2),
        progress: progress('active', draft.id),
        recoveredDraft: draft,
        native: true,
      }),
    );
    expect(m.tutorial).toBe('active');
    expect(m.recovered).toBeNull();
    expect(ids(m)).toEqual(['b1', 'b2']);
  });

  it('keeps both stand-ins when the recovered draft is a different book', () => {
    const m = deriveLanding(
      input({ entries: entries(3), progress: progress('active', 'b1'), recoveredDraft: entry('b2') }),
    );
    expect(m.tutorial).toBe('active');
    expect(m.recovered?.id).toBe('b2');
    expect(ids(m)).toEqual(['b3']);
  });
});

describe('deriveLanding grid budget', () => {
  it('shows every book when they fit the free slots', () => {
    const m = deriveLanding(input({ entries: entries(SHELF_CELLS - 1) }));
    expect(ids(m)).toEqual(['b1', 'b2', 'b3']);
    expect(m.viewAll).toBeNull();
  });

  it('swaps the last slot for View all when books overflow', () => {
    const m = deriveLanding(input({ entries: entries(5) }));
    expect(ids(m)).toEqual(['b1', 'b2']);
    expect(m.viewAll).toEqual({ hidden: 3, total: 5 });
  });

  it('reserves a cell for the active tutorial card', () => {
    const m = deriveLanding(input({ entries: entries(5), progress: progress('active', 'b1') }));
    expect(ids(m)).toEqual(['b2']);
    expect(m.viewAll).toEqual({ hidden: 3, total: 5 });
  });

  it('counts only entries shown nowhere in the hidden total', () => {
    const m = deriveLanding(
      input({ entries: entries(12), recoveredDraft: entry('b1'), usage: { atCapacity: true } }),
    );
    expect(ids(m)).toEqual(['b2', 'b3']);
    expect(m.viewAll).toEqual({ hidden: 9, total: 12 });
  });

  it('never exceeds the cell budget and never repeats an id', () => {
    for (let n = 0; n <= 14; n += 1) {
      for (const withTutorial of [false, true]) {
        for (const draftOf of ['none', 'other', 'tutorial'] as const) {
          for (const afterOom of [false, true]) {
            const list = entries(n);
            const draftEntry =
              draftOf === 'tutorial' && n > 0 ? list[0] : draftOf === 'other' && n > 1 ? list[1] : null;
            const tutorialProgress = withTutorial ? progress('active', 'b1') : null;
            const m = deriveLanding(
              input({
                entries: list,
                progress: tutorialProgress,
                recoveredDraft: draftEntry ? { ...draftEntry, afterOom } : null,
              }),
            );
            expect(m.head.formatGuide).toBe(true);
            const cells =
              m.books.length + (m.viewAll ? 1 : 0) + (m.tutorial === 'active' ? 1 : 0) + 1;
            if (m.mode === 'shelf') expect(cells).toBeLessThanOrEqual(SHELF_CELLS);
            const stands = [
              ...ids(m),
              ...(m.recovered ? [m.recovered.id] : []),
              ...(m.tutorial === 'active' && tutorialProgress ? [tutorialProgress.bookId] : []),
            ];
            expect(new Set(stands).size, `n=${n} ${draftOf} oom=${afterOom}`).toBe(stands.length);
          }
        }
      }
    }
  });
});

describe('deriveLanding trailing cell and head actions', () => {
  it('shows Shelf full only for the browser shelf at capacity', () => {
    const full = { atCapacity: true };
    expect(deriveLanding(input({ entries: entries(2), usage: full })).trailing).toBe('full');
    expect(deriveLanding(input({ entries: entries(2), usage: full, native: true })).trailing).toBe(
      'import',
    );
    expect(deriveLanding(input({ entries: entries(2) })).trailing).toBe('import');
  });

  it('offers Manage but no Tutorial when the browser shelf is full', () => {
    const m = deriveLanding(input({ entries: entries(12), usage: { atCapacity: true } }));
    expect(m.head).toEqual({ formatGuide: true, tutorial: false, manage: true });
  });

  it('keeps Tutorial on a full native library', () => {
    const m = deriveLanding(
      input({ entries: entries(12), usage: { atCapacity: true }, native: true }),
    );
    expect(m.head.tutorial).toBe(true);
  });

  it('offers Manage on a full shelf even while the tutorial is active', () => {
    const m = deriveLanding(
      input({
        entries: entries(12),
        progress: progress('active', 'b1'),
        usage: { atCapacity: true },
      }),
    );
    expect(m.head).toEqual({ formatGuide: true, tutorial: false, manage: true });
  });

  it('offers no Manage without entries', () => {
    const m = deriveLanding(input({ recoveredDraft: entry('r') }));
    expect(m.head.manage).toBe(false);
  });

  it('never shows Start tutorial and the recovery bar simultaneously', () => {
    for (let n = 0; n <= 4; n += 1) {
      for (const withProgress of [false, true]) {
        for (const withDraft of [false, true]) {
          for (const atCapacity of [false, true]) {
            const list = entries(n);
            const m = deriveLanding(
              input({
                entries: list,
                progress: withProgress ? progress('active', list[0]?.id ?? 'b1') : null,
                recoveredDraft: withDraft ? (list[0] ?? entry('r')) : null,
                usage: { atCapacity },
              }),
            );
            expect(m.tutorial === 'start' && m.recovered !== null).toBe(false);
          }
        }
      }
    }
  });
});

describe('Studio landing theme and interaction invariants', () => {
  const css = readFileSync(path.join(LANDING_DIR, 'StudioLanding.module.css'), 'utf8');
  const landingTsx = readFileSync(path.join(LANDING_DIR, 'StudioLanding.tsx'), 'utf8');

  it('uses only semantic tokens with endpaper ground, no bench paper halo in card wells, and no raw colors', () => {
    expect(landingTsx).toContain('endpaper.css');
    expect(landingTsx).toContain('q-ground-endpaper');
    expect(css).toContain('--q-bg-workbench');
    expect(css).toContain('--q-grad-bench');
    expect(css).toContain('--q-shadow-paper');
    expect(css).not.toContain('--q-shadow-paper-bench');
    expect(css).not.toContain('--q-paper-halo');
    expect(css).not.toContain('inset 5px 0 8px');
    expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|lab|lch)\(/);
  });

  it('preserves drag-over border contract, inert dashed shelf-full cell, and thumb edge/hyphenation', () => {
    const dropRule = /\.importCard\[data-drop-active\]\s*\{([^}]+)\}/.exec(css)?.[1] ?? '';
    expect(dropRule).toContain('solid var(--q-accent)');
    expect(dropRule).toContain('outline: none');
    expect(dropRule).toContain('box-shadow: none');
    expect(css).toContain('--q-accent-subtle');

    const fullRule = /\.fullCell\s*\{([^}]+)\}/.exec(css)?.[1] ?? '';
    expect(fullRule).toContain('cursor: not-allowed');
    expect(fullRule).toContain('dashed var(--q-border-strong)');
    expect(css).not.toMatch(/\.fullCell(?::hover|\[data-drop-active\])/);

    expect(css).toContain('hyphens: auto');
    expect(css).toContain('--q-paper-edge');
  });
});
