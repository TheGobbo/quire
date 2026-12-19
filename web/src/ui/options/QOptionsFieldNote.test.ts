import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { createPressTracker } from './QOptionsFieldNote';

function setup(startsHold?: (event: PointerEvent) => boolean) {
  const target = new EventTarget();
  const queued: (() => void)[] = [];
  const tracker = createPressTracker(target, { defer: (run) => queued.push(run), startsHold });
  const fire = (type: string, init: Partial<PointerEvent> = {}) =>
    target.dispatchEvent(Object.assign(new Event(type), init));
  const press = (init: Partial<PointerEvent> = {}) =>
    fire('pointerdown', { button: 0, isPrimary: true, ...init });
  const runDeferred = () => queued.splice(0).forEach((run) => run());
  return { target, tracker, fire, press, runDeferred };
}

describe('createPressTracker', () => {
  it('holds from the press until the click after the release has gone out', () => {
    const { tracker, fire, press, runDeferred } = setup();
    expect(tracker.isPressing()).toBe(false);
    press();
    expect(tracker.isPressing()).toBe(true);
    fire('pointerup');
    // The click follows the release in the same input task, before the deferral.
    expect(tracker.isPressing()).toBe(true);
    runDeferred();
    expect(tracker.isPressing()).toBe(false);
  });

  it('keeps holding when a new press starts before the last release settles', () => {
    const { tracker, fire, press, runDeferred } = setup();
    press();
    fire('pointerup');
    press();
    runDeferred();
    expect(tracker.isPressing()).toBe(true);
  });

  it('never holds for a secondary button or a second finger', () => {
    const { tracker, press } = setup();
    press({ button: 2 });
    expect(tracker.isPressing()).toBe(false);
    press({ button: 1 });
    expect(tracker.isPressing()).toBe(false);
    press({ isPrimary: false });
    expect(tracker.isPressing()).toBe(false);
  });

  it.each(['pointercancel', 'contextmenu', 'keydown', 'visibilitychange'])(
    'ends a hold at once on %s, which no click follows',
    (type) => {
      const { tracker, fire, press } = setup();
      press();
      fire(type);
      expect(tracker.isPressing()).toBe(false);
    },
  );

  it('ends a hold when the window loses focus, not when a field does', () => {
    const { target, tracker, press } = setup();
    press();
    const field = new EventTarget();
    const fieldBlur = new Event('blur');
    Object.defineProperty(fieldBlur, 'target', { value: field });
    target.dispatchEvent(fieldBlur);
    expect(tracker.isPressing()).toBe(true);
    target.dispatchEvent(new Event('blur'));
    expect(tracker.isPressing()).toBe(false);
  });

  it('holds only for the presses it is told to, and lets go when disposed', () => {
    const onPart = (event: PointerEvent) => (event as unknown as { part?: boolean }).part === true;
    const { tracker, fire, press } = setup(onPart);
    press();
    expect(tracker.isPressing()).toBe(false);
    press({ part: true } as Partial<PointerEvent>);
    expect(tracker.isPressing()).toBe(true);
    tracker.dispose();
    expect(tracker.isPressing()).toBe(false);
    press({ part: true } as Partial<PointerEvent>);
    fire('pointerup');
    expect(tracker.isPressing()).toBe(false);
  });

  it('tells subscribers when a press starts and ends', () => {
    const { tracker, fire, press, runDeferred } = setup();
    const seen: boolean[] = [];
    tracker.subscribe(() => seen.push(tracker.isPressing()));
    press();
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
  'features/ribbon/StructureDialogs.tsx': 'group gap warning over the node picker',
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
