import { describe, expect, it } from 'vitest';
import type { StructureReport, VolumeSettingsView } from '@/client/types';
import { ENGINE_MAX_UNDO_DEPTH } from '@/state/store/helpers';
import { settingsKey, StepCheckpoints } from './stepCheckpoints';

const settings = { title: 'Book', layout: { widow_orphan_control: false }, state_version: 1 } as unknown as VolumeSettingsView;

function at(depth: number, run = 1, projectGen = 1) {
  return {
    projectGen,
    tutorialRunId: run,
    structure: { undo_depth: depth } as StructureReport,
    volumeSettings: { ...settings, state_version: depth + 1 },
  };
}

describe('step checkpoints', () => {
  it('keeps a step start only while every later depth stays at or above it and below the cap', () => {
    for (const start of [0, 3]) {
      for (const path of [[start, start + 2, start + 1, start], [start + 1, start - 1, start + 2], [start + 5, ENGINE_MAX_UNDO_DEPTH, start + 1]]) {
        const cps = new StepCheckpoints();
        cps.arrive(2, at(start));
        let reachable = true;
        for (const depth of path) {
          cps.observe(at(depth));
          reachable &&= depth >= start && depth < ENGINE_MAX_UNDO_DEPTH;
        }
        const last = path.at(-1)!;
        expect(cps.get(2, at(last))?.depth ?? null, `${start} via ${path.join(',')}`).toBe(reachable ? start : null);
      }
    }
  });

  it('records a step start on its first arrival or a restart, and forgets every start with a new run or book', () => {
    const cps = new StepCheckpoints();
    expect(cps.arrive(1, at(2))).toBe(true);
    expect(cps.arrive(1, at(4))).toBe(false);
    expect(cps.get(1, at(4))?.depth).toBe(2);
    expect(cps.arrive(1, at(3), { restart: true })).toBe(true);
    expect(cps.get(1, at(4))?.depth).toBe(3);
    // A retired start comes back only with an unfinished step: a finished one's work is in history.
    cps.observe(at(1));
    expect(cps.arrive(1, at(5), { finished: true })).toBe(false);
    expect(cps.get(1, at(5))).toBeNull();
    expect(cps.arrive(1, at(1))).toBe(true);
    expect(cps.get(1, at(1))?.depth).toBe(1);
    for (const other of [at(5, 2), at(5, 1, 2)]) {
      const fresh = new StepCheckpoints();
      fresh.arrive(1, at(2));
      expect(fresh.get(1, other)).toBeNull();
      expect(fresh.arrive(1, other)).toBe(true);
      expect(fresh.get(1, other)?.depth).toBe(5);
    }
  });

  it('keeps a finished mark only with the checkpoint it was made on', () => {
    const cps = new StepCheckpoints();
    cps.arrive(1, at(2));
    cps.finish(1, at(3));
    expect(cps.get(1, at(3))?.finished).toBe(true);
    cps.arrive(1, at(2), { restart: true });
    expect(cps.get(1, at(2))?.finished).toBeUndefined();
    cps.finish(1, at(3));
    cps.observe(at(1));
    cps.arrive(1, at(1));
    expect(cps.get(1, at(1))?.finished).toBeUndefined();
  });

  it('compares the settings without the version every write moves', () => {
    expect(settingsKey(at(1))).toBe(settingsKey(at(7)));
    const changed = { volumeSettings: { ...settings, layout: { widow_orphan_control: true } } as unknown as VolumeSettingsView };
    expect(settingsKey(changed)).not.toBe(settingsKey(at(1)));
  });
});
