import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createElement, type ReactElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { createTranslator, I18nProvider } from '@/i18n';
import enMessages from '@/i18n/locales/en.json';
import { TUTORIAL_STEP_COUNT } from './progress';
import { STEPS } from './steps';
import {
  FinishCard,
  type GuideActions,
  type GuideState,
  GuideBody,
  PinCard,
  RingFrame,
  RowChecklist,
  RowPips,
  StepMark,
  StripBar,
} from './tutorialView';

const { t } = createTranslator('en', null);
const noop = () => {};
const ACTIONS: GuideActions = {
  back: noop,
  next: noop,
  close: noop,
  toggleList: noop,
  jump: noop,
  done: noop,
  importFile: noop,
};
/** Digits, and the circled and dingbat numerals a mark could smuggle a position in through. */
const NUMERAL = /[0-9①-⓿❶-➓㉑-㉟㊱-㊿]/;
/** Callouts, popovers and notes: the guide has none, so nothing ever covers the book. */
const CALLOUT = /role="(note|tooltip|dialog|alertdialog)"|\spopover[=\s>]|callout/i;

function render(node: ReactElement): string {
  return renderToStaticMarkup(createElement(I18nProvider, { initialLocale: 'en', children: node }));
}

function text(html: string): string {
  return html.replace(/<[^>]*>/g, '');
}

function state(index: number, latched: number, listOpen = false): GuideState {
  return { index, latched, skipped: [], listOpen, coarse: false, mac: false };
}

function flatKeys(obj: Record<string, unknown>, prefix = ''): Set<string> {
  const keys = new Set<string>();
  for (const [key, value] of Object.entries(obj)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (value && typeof value === 'object') {
      for (const nested of flatKeys(value as Record<string, unknown>, path)) keys.add(nested);
    } else {
      keys.add(path);
    }
  }
  return keys;
}

describe('tutorial steps', () => {
  it('has as many steps as the landing and the stored record count', () => {
    expect(STEPS.length).toBe(TUTORIAL_STEP_COUNT);
  });

  it('names every step and row with a key that exists in en.json', () => {
    const en = flatKeys(enMessages as Record<string, unknown>);
    const used = STEPS.flatMap((step) => [
      step.title,
      step.body,
      ...(step.bodyTouch ? [step.bodyTouch] : []),
      step.task,
      ...step.rows.flatMap((row) => [row.label, ...Object.values(row.labelParams ?? {})]),
    ]);
    expect(used.filter((key) => !en.has(key))).toEqual([]);
  });
});

describe('tutorial marks', () => {
  it('draws every mark without a number', () => {
    for (const mark of ['done', 'current', 'upcoming'] as const) {
      expect(text(render(createElement(StepMark, { state: mark })))).toBe('');
    }
  });

  it('keeps row checklists, pips and the strip free of numerals at every latched count', () => {
    STEPS.forEach((step, index) => {
      for (let latched = 0; latched <= step.rows.length; latched += 1) {
        const rows = render(createElement(RowChecklist, { step, latched }));
        expect(text(rows), `${step.id} rows, ${latched} latched`).not.toMatch(NUMERAL);
        const current = rows.match(/aria-current="step"/g) ?? [];
        expect(current.length).toBe(latched < step.rows.length ? 1 : 0);

        expect(text(render(createElement(RowPips, { step, latched })))).toBe('');

        const strip = text(
          render(
            createElement(StripBar, {
              state: state(index, latched),
              actions: ACTIONS,
              phone: false,
              expanded: false,
              onExpand: noop,
            }),
          ),
        );
        const stepText = t('tutorial.stepOf', { n: index + 1, total: STEPS.length });
        expect(strip.startsWith(stepText), strip).toBe(true);
        expect(strip.slice(stepText.length), `${step.id} strip`).not.toMatch(NUMERAL);
      }
    });
  });
});

describe('tutorial pieces', () => {
  it('renders the ring as an empty, hidden frame', () => {
    const html = render(
      createElement(RingFrame, { box: { top: 10, left: 20, width: 120, height: 32 } }),
    );
    expect(html).toMatch(/^<div [^>]*><\/div>$/);
    expect(html).toContain('aria-hidden="true"');
    expect(html).toContain('data-testid="tutorial-ring"');
    expect(text(html)).toBe('');
  });

  it('has no callout, note or popover in any piece', () => {
    const pieces: ReactElement[] = [
      createElement(FinishCard, { coarse: false, mac: false }),
      createElement(FinishCard, { coarse: true, mac: false }),
      createElement(RingFrame, { box: { top: 0, left: 0, width: 10, height: 10 } }),
    ];
    for (let index = 0; index <= STEPS.length; index += 1) {
      for (const listOpen of [false, true]) {
        const s = state(index, 0, listOpen);
        pieces.push(createElement(GuideBody, { state: s, actions: ACTIONS, onFold: noop }));
        pieces.push(createElement(PinCard, { state: s, actions: ACTIONS }));
        for (const phone of [false, true]) {
          for (const expanded of [false, true]) {
            pieces.push(
              createElement(StripBar, {
                state: s,
                actions: ACTIONS,
                phone,
                expanded,
                onExpand: noop,
                sheet: expanded
                  ? createElement(GuideBody, { state: s, actions: ACTIONS })
                  : undefined,
              }),
            );
          }
        }
      }
    }
    for (const piece of pieces) expect(render(piece)).not.toMatch(CALLOUT);
  });

  it('names the search shortcut each device has, and on touch the search icon alone', () => {
    const search = STEPS.findIndex((step) => step.id === 'search');
    const devices = [
      { coarse: false, mac: false, shortcut: 'Ctrl+K' },
      { coarse: false, mac: true, shortcut: 'Cmd+K' },
      { coarse: true, mac: false, shortcut: null },
      { coarse: true, mac: true, shortcut: null },
    ];
    for (const { coarse, mac, shortcut } of devices) {
      const device = `coarse ${coarse}, mac ${mac}`;
      const s = { ...state(search, 0), coarse, mac };
      const guide = text(render(createElement(GuideBody, { state: s, actions: ACTIONS })));
      const finish = text(render(createElement(FinishCard, { coarse, mac })));
      expect(guide, device).toContain(t('tutorial.step.search.title'));
      expect(guide, device).not.toContain('{shortcut}');
      for (const key of ['Ctrl+K', 'Cmd+K']) {
        expect(guide.includes(key), `${device} guide ${key}`).toBe(key === shortcut);
        expect(finish.includes(key), `${device} finish ${key}`).toBe(key === shortcut);
      }
    }
  });

  it('points the step button at the step list only while that list is on screen', () => {
    const button = (html: string) => html.match(/<button[^>]*data-testid="tutorial-step-button"[^>]*>/)?.[0] ?? '';
    for (const listOpen of [false, true]) {
      const s = state(1, 0, listOpen);
      for (const html of [
        render(createElement(GuideBody, { state: s, actions: ACTIONS, onFold: noop })),
        render(createElement(PinCard, { state: s, actions: ACTIONS })),
      ]) {
        const controls = button(html).match(/aria-controls="([^"]+)"/)?.[1];
        const listId = html.match(/<ul[^>]*id="([^"]+)"[^>]*data-testid="tutorial-step-list"/)?.[1];
        expect(button(html)).toContain(`aria-expanded="${listOpen}"`);
        expect(controls).toBe(listOpen ? listId : undefined);
        if (listOpen) expect(controls).toBeTruthy();
      }
    }
  });

  it('marks exactly the setting values a step asks for, in its task and in its rows', () => {
    const valueText = (html: string) =>
      [...html.matchAll(/<(strong|span) class="[^"]*value[^"]*">([^<]*)<\/\1>/g)].map((m) => m[2]);
    STEPS.forEach((step, index) => {
      const values = step.rows.flatMap((row) => (row.labelParams?.value ? [t(row.labelParams.value)] : []));
      const html = render(createElement(GuideBody, { state: state(index, 0), actions: ACTIONS }));
      const marked = valueText(html);
      // Each value shows marked once in the task and once in its row, and nothing else is marked.
      expect([...new Set(marked)].sort(), step.id).toEqual([...new Set(values)].sort());
      for (const value of values) expect(marked.filter((m) => m === value).length, value).toBe(2);
    });
  });

  it('renders plain task copy without a visible eyebrow or tinted task header', () => {
    const html = render(
      createElement(GuideBody, { state: state(0, 0), actions: ACTIONS, onFold: noop }),
    );
    expect(html).not.toContain('eyebrow');
    expect(html).not.toContain('taskLabel');
    expect(html).toContain(`<span class="q-sr-only">${t('tutorial.yourTask')}</span>`);
    expect(html).not.toContain('nextReady');
  });

  it('keeps Ring target styling as a hugging border with no focus-state variant, natural-width Next, and clean done marks in Tutorial.module.css', () => {
    const css = readFileSync(
      resolve(dirname(fileURLToPath(import.meta.url)), 'Tutorial.module.css'),
      'utf8',
    );
    const ringBlock = css.match(/\.ring\s*\{[^}]*\}/)?.[0] ?? '';
    // The line is the box's own border, so the fitted box is the line's outer edge.
    expect(ringBlock).toContain('border: var(--q-border-w-strong) solid var(--q-target-ring)');
    expect(ringBlock).toContain('outline: none');
    expect(ringBlock).toContain('box-shadow: var(--q-target-shadow)');
    expect(css).not.toContain('data-target-focused');
    expect(css).not.toContain('tutorial-breathe');

    const nextBlock = css.match(/\.next\s*\{[^}]*\}/)?.[0] ?? '';
    expect(nextBlock).toContain('flex: none');
    expect(nextBlock).toContain('min-width: var(--q-btn-min-w)');
    expect(nextBlock).toContain('margin-inline-start: auto');

    const doneMarkBlock = css.match(/\.mark\[data-state='done'\]\s*\{[^}]*\}/)?.[0] ?? '';
    expect(doneMarkBlock).toContain('color: var(--q-ok)');
    expect(doneMarkBlock).not.toContain('border:');
    expect(doneMarkBlock).not.toContain('--q-ok-subtle');
  });
});
