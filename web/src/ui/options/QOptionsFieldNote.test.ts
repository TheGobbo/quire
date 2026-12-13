import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { createPressTracker } from './QOptionsFieldNote';

function setup() {
  const target = new EventTarget();
  const queued: (() => void)[] = [];
  const tracker = createPressTracker(target, (run) => queued.push(run));
  const fire = (type: string) => target.dispatchEvent(new Event(type));
  const runDeferred = () => queued.splice(0).forEach((run) => run());
  return { tracker, fire, runDeferred };
}

describe('createPressTracker', () => {
  it('holds from the press until the click after the release has gone out', () => {
    const { tracker, fire, runDeferred } = setup();
    expect(tracker.isPressing()).toBe(false);
    fire('pointerdown');
    expect(tracker.isPressing()).toBe(true);
    fire('pointerup');
    // The click follows the release in the same input task, before the deferral.
    expect(tracker.isPressing()).toBe(true);
    runDeferred();
    expect(tracker.isPressing()).toBe(false);
  });

  it('keeps holding when a new press starts before the last release settles', () => {
    const { tracker, fire, runDeferred } = setup();
    fire('pointerdown');
    fire('pointerup');
    fire('pointerdown');
    runDeferred();
    expect(tracker.isPressing()).toBe(true);
  });

  it('ends a press that was cancelled or left the window', () => {
    const { tracker, fire, runDeferred } = setup();
    fire('pointerdown');
    fire('pointercancel');
    runDeferred();
    expect(tracker.isPressing()).toBe(false);
    fire('pointerdown');
    fire('blur');
    runDeferred();
    expect(tracker.isPressing()).toBe(false);
  });

  it('tells subscribers when a press starts and ends', () => {
    const { tracker, fire, runDeferred } = setup();
    const seen: boolean[] = [];
    tracker.subscribe(() => seen.push(tracker.isPressing()));
    fire('pointerdown');
    fire('pointerup');
    runDeferred();
    expect(seen).toEqual([true, false]);
  });
});

const WEB_SRC = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

function sourceFiles(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === 'wasm-pkg' ? [] : sourceFiles(full);
    return /\.tsx$/.test(entry.name) && !/\.test\./.test(entry.name) ? [full] : [];
  });
}

/** Alerts beside fields that are not a field's own note, each with why it may stand alone. */
const NOT_FIELD_NOTES: Record<string, string> = {
  'features/importCombine/CombineImportBody.tsx': 'import errors, a banner over the file list',
  'features/presets/PresetBody.tsx': 'apply error, a banner after Apply',
  'features/canvas/TextEditView.tsx': 'block save error, shown after Save',
  'features/ribbon/StructureTab.tsx': 'group gap warning over the node picker',
  'ui/QOverlays.tsx': 'the unsaved-change guard',
  'ui/options/QOptionsFieldNote.tsx': 'the shared field note itself',
};

describe('field notes', () => {
  it('go through QFieldNote, so none appears or goes in the middle of a click', () => {
    const handRolled = sourceFiles(WEB_SRC)
      .map((file) => path.relative(WEB_SRC, file).split(path.sep).join('/'))
      .filter((rel) => !(rel in NOT_FIELD_NOTES) && !rel.startsWith('dev/'))
      .filter((rel) => {
        const source = readFileSync(path.join(WEB_SRC, rel), 'utf8');
        return /<(QInput|QNumberInput|QTextArea)\b/.test(source) && /role="alert"/.test(source);
      });
    expect(handRolled).toEqual([]);
  });
});
