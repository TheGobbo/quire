import { describe, expect, it } from 'vitest';
import type { StructureReport, VolumeSettingsView } from '@/client/types';
import { settingsKey, type StepCheckpoint, StepCheckpoints } from './stepCheckpoints';

const settings = { title: 'Book', layout: { widow_orphan_control: false }, state_version: 1 } as unknown as VolumeSettingsView;
const CAP = 6;

/** The store as the tutorial reads it, with a small history cap. */
function at(depth: number, { step = 1 as number | null, fromHistory = false, run = 1, projectGen = 1 } = {}) {
  return {
    projectGen,
    tutorialRunId: run,
    tutorialStep: step,
    structure: { undo_depth: depth, bounds: { edit: { max_undo_depth: CAP } } } as unknown as StructureReport,
    structureFromHistory: fromHistory,
    volumeSettings: { ...settings, state_version: depth + 1 },
  };
}

function mulberry32(seed: number) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * The model written out plainly: the whole history, each entry with the step it was made on, and
 * each mark pinned to the entry it stands after. A mark counts while that entry is still in
 * history at or below the current position; a step's work is its earliest entry above its
 * checkpoint made since the checkpoint was taken.
 */
class Oracle {
  entries: { id: number; step: number | null }[] = [];
  depth = 0;
  made = 0;
  step: number | null = 0;
  cps = new Map<number, { pos: number; after: number; takenAt: number; finished?: { pos: number; after: number } }>();

  private idAt(pos: number) {
    return pos === 0 ? 0 : this.entries[pos - 1].id;
  }

  private holds(mark: { pos: number; after: number }) {
    return mark.pos <= this.depth && this.idAt(mark.pos) === mark.after;
  }

  private pin() {
    return { pos: this.depth, after: this.idAt(this.depth) };
  }

  edit() {
    this.entries = [...this.entries.slice(0, this.depth), { id: ++this.made, step: this.step }];
    this.depth += 1;
    if (this.depth > CAP) {
      this.entries.shift();
      this.depth = CAP;
    }
    if (this.depth >= CAP) this.cps.clear();
  }

  undo() {
    if (this.depth > 0) this.depth -= 1;
  }

  redo() {
    if (this.depth < this.entries.length) this.depth += 1;
    if (this.depth >= CAP) this.cps.clear();
  }

  /** Forgets everything, as another run or book does. */
  reset() {
    this.cps.clear();
  }

  view(index: number): Omit<StepCheckpoint, 'settings'> | null {
    const cp = this.cps.get(index);
    if (!cp || !this.holds(cp)) return null;
    const own = this.entries.findIndex((e, i) => i + 1 > cp.pos && i < this.depth && e.step === index && e.id > cp.takenAt);
    return {
      depth: cp.pos,
      ...(own >= 0 && { worked: own + 1 }),
      ...(cp.finished && this.holds(cp.finished) && { finished: cp.finished.pos }),
    };
  }

  arrive(index: number, restart: boolean, finished: boolean): boolean {
    if (this.depth >= CAP) return false;
    const cp = this.view(index);
    if (cp?.depth === this.depth) return restart;
    if (!restart && (finished || cp?.worked !== undefined)) return false;
    this.cps.set(index, { ...this.pin(), takenAt: this.made });
    return true;
  }

  finish(index: number) {
    const cp = this.cps.get(index);
    if (cp && this.view(index) && !(cp.finished && this.holds(cp.finished))) cp.finished = this.pin();
  }
}

const STEPS = [0, 1, 2, 3];
const MOVES = ['edit', 'undo', 'redo', 'step', 'finish', 'arrive', 'repeat', 'confirm', 'run'] as const;

describe('step checkpoints', () => {
  it('match the plain history model after every move of a seeded random walk, cap included', () => {
    let capped = 0;
    let revived = 0;
    for (let seed = 1; seed <= 400; seed += 1) {
      const random = mulberry32(seed);
      const pick = <T,>(items: readonly T[]) => items[Math.floor(random() * items.length)];
      const cps = new StepCheckpoints();
      const oracle = new Oracle();
      let run = 1;
      const state = (fromHistory = false) => at(oracle.depth, { step: oracle.step, fromHistory, run });
      cps.observe(state());
      const trace: string[] = [];
      for (let move = 0; move < 80; move += 1) {
        const kind = pick(MOVES);
        trace.push(kind);
        const before = STEPS.map((index) => oracle.view(index));
        switch (kind) {
          case 'edit':
            oracle.edit();
            capped += oracle.depth === CAP ? 1 : 0;
            cps.observe(state());
            break;
          case 'undo':
            oracle.undo();
            cps.observe(state(true));
            break;
          case 'redo':
            oracle.redo();
            cps.observe(state(true));
            break;
          case 'confirm':
            // A later read of the same depth, as after an optimistic layout write.
            cps.observe(state());
            break;
          case 'step':
            oracle.step = pick([...STEPS, null]);
            cps.observe(state());
            break;
          case 'finish':
            if (oracle.step === null) break;
            oracle.finish(oracle.step);
            cps.finish(oracle.step, state());
            break;
          case 'arrive': {
            if (oracle.step === null) break;
            const finished = random() < 0.3;
            expect(cps.arrive(oracle.step, state(), { finished }), trace.join(' ')).toBe(oracle.arrive(oracle.step, false, finished));
            break;
          }
          case 'repeat': {
            // Repeat step: undo to where the step began in one rewind, then start it again.
            const cp = oracle.step === null ? null : oracle.view(oracle.step);
            if (!cp?.worked) break;
            while (oracle.depth > cp.depth) oracle.undo();
            cps.observe(state(true));
            expect(cps.arrive(oracle.step!, state(), { restart: true }), trace.join(' ')).toBe(oracle.arrive(oracle.step!, true, false));
            break;
          }
          case 'run':
            if (random() < 0.5) break;
            run += 1;
            oracle.reset();
            cps.observe(state());
            break;
        }
        if (kind === 'redo' && STEPS.some((index) => !before[index]?.finished && oracle.view(index)?.finished)) {
          revived += 1;
        }
        for (const index of STEPS) {
          const got = cps.get(index, state());
          expect(got && { depth: got.depth, worked: got.worked, finished: got.finished }, `seed ${seed}, step ${index}: ${trace.join(' ')}`)
            .toEqual(oracle.view(index));
        }
      }
    }
    // The walks reach the cap and bring marks back with Redo, so both rules are exercised.
    expect(capped).toBeGreaterThan(100);
    expect(revived).toBeGreaterThan(20);
  });

  it('sets a finished step\'s marks aside on Undo and brings them back on Redo', () => {
    const cps = new StepCheckpoints();
    cps.observe(at(2));
    cps.arrive(1, at(2));
    cps.observe(at(3));
    cps.finish(1, at(3));
    // Next, then Undo: the step's change is out of history.
    cps.observe(at(3, { step: 2 }));
    cps.arrive(2, at(3, { step: 2 }));
    cps.observe(at(2, { step: 2, fromHistory: true }));
    expect(cps.get(1, at(2, { step: 2 }))).toEqual({ depth: 2, settings: settingsKey(at(2)) });
    // Redo is no new change, though the depth rises just as one would.
    cps.observe(at(3, { step: 2, fromHistory: true }));
    expect(cps.get(1, at(3))).toMatchObject({ depth: 2, worked: 3, finished: 3 });
    expect(cps.get(2, at(3))).toMatchObject({ depth: 3 });
  });

  it('drops the marks a new change replaces, and starts the step again above another step\'s change', () => {
    const cps = new StepCheckpoints();
    cps.observe(at(2));
    cps.arrive(1, at(2));
    cps.observe(at(3));
    cps.finish(1, at(3));
    cps.observe(at(3, { step: 2 }));
    cps.arrive(2, at(3, { step: 2 }));
    cps.observe(at(2, { step: 2, fromHistory: true }));
    // A new change on the next step, then Back.
    cps.observe(at(3, { step: 2 }));
    expect(cps.get(2, at(3, { step: 2 }))).toBeNull();
    expect(cps.get(1, at(3, { step: 1 }))).toEqual({ depth: 2, settings: settingsKey(at(2)) });
    expect(cps.arrive(1, at(3))).toBe(true);
    // Repeat step can then take back only what is done on this step from here.
    cps.observe(at(4));
    expect(cps.get(1, at(4))).toMatchObject({ depth: 3, worked: 4 });
  });

  it('records a step start on its first arrival or a restart, and forgets every start with a new run or book', () => {
    const cps = new StepCheckpoints();
    cps.observe(at(2));
    expect(cps.arrive(1, at(2))).toBe(true);
    cps.observe(at(4));
    expect(cps.arrive(1, at(4))).toBe(false);
    expect(cps.get(1, at(4))?.depth).toBe(2);
    cps.observe(at(2, { fromHistory: true }));
    expect(cps.arrive(1, at(2), { restart: true })).toBe(true);
    expect(cps.get(1, at(2))?.depth).toBe(2);
    for (const other of [at(5, { run: 2 }), at(5, { projectGen: 2 })]) {
      const fresh = new StepCheckpoints();
      fresh.arrive(1, at(2));
      expect(fresh.get(1, other)).toBeNull();
      expect(fresh.arrive(1, other)).toBe(true);
      expect(fresh.get(1, other)?.depth).toBe(5);
    }
  });

  it('takes no checkpoint on an arrival that finds the step finished, since its work is already in the book', () => {
    const cps = new StepCheckpoints();
    expect(cps.arrive(1, at(2), { finished: true })).toBe(false);
    expect(cps.get(1, at(2))).toBeNull();
    expect(cps.arrive(1, at(2), { restart: true, finished: true })).toBe(true);
    expect(cps.get(1, at(2))?.depth).toBe(2);
  });

  it('compares the settings without the version every write moves', () => {
    expect(settingsKey(at(1))).toBe(settingsKey(at(7)));
    const changed = { volumeSettings: { ...settings, layout: { widow_orphan_control: true } } as unknown as VolumeSettingsView };
    expect(settingsKey(changed)).not.toBe(settingsKey(at(1)));
  });
});
