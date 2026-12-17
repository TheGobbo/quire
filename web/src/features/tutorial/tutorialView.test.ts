import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createElement, type ReactElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { createTranslator, I18nProvider, type LocaleMessages } from '@/i18n';
import enMessages from '@/i18n/locales/en.json';
import { SAMPLE_MANIFEST } from './manifest';
import { TUTORIAL_STEP_COUNT } from './progress';
import { STEPS } from './steps';
import {
  FinishCard,
  type GuideActions,
  type GuideState,
  GuideBody,
  PinCard,
  RingFrame,
  RowPips,
  StepMark,
  StripBar,
} from './tutorialView';

const { t } = createTranslator('en', null);
const noop = () => {};
const ACTIONS: GuideActions = {
  back: noop,
  next: noop,
  locate: noop,
  close: noop,
  toggleList: noop,
  jump: noop,
  done: noop,
  bookshelf: noop,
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
  return { index, latched, skipped: [], orientation: null, result: null, listOpen, coarse: false, mac: false };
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

  it('keeps pips and the strip free of numerals at every latched count', () => {
    STEPS.forEach((step, index) => {
      for (let latched = 0; latched <= step.rows.length; latched += 1) {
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

describe('the guide shows only the current task', () => {
  it('gives each surface one instruction and the task\'s place among the step\'s tasks, read as a sentence', () => {
    STEPS.forEach((step, index) => {
      for (let latched = 0; latched < step.rows.length; latched += 1) {
        const props = { state: state(index, latched), actions: ACTIONS };
        for (const surface of [createElement(GuideBody, props), createElement(PinCard, props)]) {
          const html = render(surface);
          expect(html.match(/data-testid="tutorial-locate"/g) ?? [], step.id).toHaveLength(1);
          const pips = html.match(/<span[^>]*data-testid="tutorial-pips"[^>]*>/g) ?? [];
          expect(pips, step.id).toHaveLength(1);
          expect(pips[0]).toContain(`role="img"`);
          expect(pips[0]).toContain(`aria-label="${t('tutorial.taskOf', { n: latched + 1, total: step.rows.length })}"`);
        }
      }
    });
  });
});

describe('tutorial pieces', () => {
  it('offers one locator while acting and highlights Next only while reviewing a result', () => {
    for (const [index, step] of STEPS.entries()) {
      for (const result of [null, 'tutorial.result.spreads'] as const) {
        const props = { state: { ...state(index, result ? step.rows.length : 0), result }, actions: ACTIONS };
        const surfaces = [
          createElement(GuideBody, props),
          createElement(PinCard, props),
          createElement(StripBar, { ...props, phone: true, expanded: false, onExpand: noop }),
        ];
        for (const surface of surfaces) {
          const html = render(surface);
          expect(html.match(/data-testid="tutorial-locate"/g) ?? []).toHaveLength(result ? 0 : 1);
          expect(html.includes('data-tutorial-target="next"')).toBe(!!result);
          expect(html.includes('data-tutorial-target="skip"')).toBe(!result);
          expect(text(html)).toContain(t(result ? 'tour.next' : 'tutorial.skip'));
        }
      }
    }
  });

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
      createElement(FinishCard, { exported: true }),
      createElement(FinishCard, { exported: false }),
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
    const search = STEPS.findIndex((step) => step.id === 'export');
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
      expect(guide, device).toContain(t('tutorial.step.export.title'));
      expect(guide, device).not.toContain('{shortcut}');
      for (const key of ['Ctrl+K', 'Cmd+K']) {
        expect(guide.includes(key), `${device} guide ${key}`).toBe(key === shortcut);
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

  const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', { eager: true });
  const locales = Object.entries(catalogs).map(([path, catalog]) => ({
    locale: path.split('/').at(-1)!.replace('.json', ''), messages: catalog.default,
  }));
  it.each(locales)('quotes the requested text and setting exactly once in $locale', ({ locale, messages }) => {
    const { t } = createTranslator(locale, messages);
    const render = (children: ReactElement) => renderToStaticMarkup(
      createElement(I18nProvider, { initialLocale: locale, initialMessages: messages, children }),
    );
    expect(t('palette.cmd.downloadSheets.label')).toContain(t('sig.pdf'));
    const values = (html: string) =>
      [...html.matchAll(/<strong class="[^"]*value[^"]*">([^<]*)<\/strong>/g)].map((m) => m[1]);
    const targets: Record<string, string[]> = {
      'edit.fixParagraph': ['PIZZA'],
      'typeset.setPageNumbers': [t('typeset.pageNumberBottomOuter')],
      'inspect.enableWidowControl': [t('typeset.widowControl')],
      'impose.setSewingMarks': [t('impose.sewingCenter')],
      'export.downloadAnyway': [t('preflight.downloadAnyway')],
      'export.chooseCommand': [t('sig.pdf'), t('palette.cmd.downloadSheets.label')],
    };
    STEPS.forEach((step, index) => {
      const guide = render(createElement(GuideBody, { state: state(index, 0), actions: ACTIONS }));
      const expected = step.rows.map((row) => (targets[row.id] ?? []).map((text) => t('tutorial.literal', { text })));
      expect(values(guide), step.id).toEqual(expected[0]);
      step.rows.forEach((row, latched) => {
        const props = { state: state(index, latched), actions: ACTIONS };
        expect(values(render(createElement(PinCard, props))), row.id).toEqual(expected[latched]);
        for (const phone of [true, false]) {
          const strip = render(
            createElement(StripBar, { ...props, phone, expanded: false, onExpand: noop }),
          );
          expect(values(strip), row.id).toEqual(expected[latched]);
        }
      });
    });
  });

  it.each(locales)('names the action the ring asks for while a row is off its path in $locale', ({ locale, messages }) => {
    const { t } = createTranslator(locale, messages);
    const literal = (key: string) => t('tutorial.literal', { text: key });
    const asks = (id: string, extra: Partial<GuideState>) => {
      const index = STEPS.findIndex((s) => s.rows.some((r) => r.id === id));
      const latched = STEPS[index].rows.findIndex((r) => r.id === id);
      const props = { state: { ...state(index, latched), ...extra }, actions: ACTIONS };
      for (const surface of [createElement(GuideBody, props), createElement(PinCard, props)]) {
        const html = renderToStaticMarkup(
          createElement(I18nProvider, { initialLocale: locale, initialMessages: messages, children: surface }),
        );
        const button = html.match(/<button[^>]*data-testid="tutorial-locate"[^>]*>(.*?)<\/button>/)![1];
        expect(text(button)).not.toMatch(/[{}]/);
        seen.push(text(button).replace(t('tutorial.locate'), ''));
      }
      const [guide, pin] = seen.splice(0);
      expect(pin).toBe(guide);
      return guide;
    };
    const seen: string[] = [];
    expect(asks('export.open', { reopen: 'tutorial.row.closeOtherReview' }))
      .toBe(t('tutorial.row.closeOtherReview', { command: literal(t('palette.cmd.downloadSheets.label')) }));
    const fix = 'edit.fixParagraph';
    expect(asks(fix, { practice: 'open' })).toBe(t('tutorial.row.openText', { marker: literal('PIZZA') }));
    expect(asks(fix, { practice: 'chapter', firstChapter: 'Chapter I' }))
      .toBe(t('tutorial.row.openChapter', { chapter: literal('Chapter I') }));
    expect(asks(fix, { practice: 'wrong' })).toBe(t('tutorial.wrongEdit', { marker: literal('PIZZA') }));
    expect(asks(fix, { practice: 'undo' })).toBe(t('topbar.undo'));
    expect(asks(fix, { practice: 'lost' })).toBe(t('tutorial.paragraphLost'));
    expect(asks(fix, { practice: 'save' })).toBe(t('common.apply'));
  });

  it('reports actual ending counts on every surface and never claims a change on a clear revisit', () => {
    const index = STEPS.findIndex((step) => step.id === 'endings');
    for (const endings of [undefined, { before: 5, after: 2, chapters: [3, 4, 5] }]) {
      const props = { state: {
        ...state(index, STEPS[index].rows.length), result: 'tutorial.result.endings' as const, endings,
        tuneChapter: endings ? { node_id: 4, title: 'Chapter IV' } : undefined,
      }, actions: endings ? ACTIONS : { ...ACTIONS, showOverrides: noop } };
      for (const node of [
        createElement(GuideBody, props), createElement(PinCard, props),
        createElement(StripBar, { ...props, phone: true, expanded: false, onExpand: noop }),
      ]) {
        const html = render(node);
        const result = text(html);
        expect(result).toContain(endings ? t('tutorial.endings.count', { before: 5, after: 2 }) : t('tutorial.result.endings'));
        expect(result.includes('Chapter IV')).toBe(!!endings);
        expect(result.includes(t('inspector.overrideTune'))).toBe(!!endings);
        expect(html.includes('tutorial-show-overrides')).toBe(!endings);
        expect(html.includes(t('inspector.tab.overrides'))).toBe(!endings);
      }
    }
  });

  it('uses the same original marker in the instruction, the excerpt and the completed excerpt', () => {
    const index = STEPS.findIndex((s) => s.id === 'edit');
    const sample = { ...SAMPLE_MANIFEST, markerText: 'REMOVE ME',
      markerParagraph: SAMPLE_MANIFEST.markerParagraph.replace(SAMPLE_MANIFEST.markerText, 'REMOVE ME') };
    for (const saved of [false, true]) {
      const current: GuideState = { ...state(index, saved ? 1 : 0), sample, hasMarker: !saved,
        practice: saved ? 'saved' : 'open', result: saved ? 'tutorial.result.edit' : null };
      const html = render(createElement(GuideBody, { state: current, actions: ACTIONS }));
      expect(html).not.toContain('PIZZA');
      expect(html).toContain(saved ? '<del>REMOVE ME</del>' : '<mark>REMOVE ME</mark>');
      expect(html.match(/REMOVE ME/g)?.length).toBe(saved ? 1 : 2);
    }
  });

  it('shows the source sentence before editing and a single deletion after applying', () => {
    const edit = STEPS.findIndex((s) => s.id === 'edit');
    const guide = (s: GuideState) => render(createElement(GuideBody, { state: s, actions: ACTIONS }));
    const before = guide({ ...state(edit, 0), practice: 'open', hasMarker: true });
    expect(before).toContain('Otis, <mark>PIZZA</mark> the American Minister');
    expect(guide({ ...state(edit, 0), practice: 'open', hasMarker: false })).not.toContain('<blockquote');
    const saved = guide({ ...state(edit, 1), result: 'tutorial.result.edit' });
    expect(saved.match(/<blockquote/g)).toHaveLength(1);
    expect(saved).toContain('Otis, <del>PIZZA</del> the American Minister');
  });

  it('names only the isolated lines from the selected spread', () => {
    const inspect = STEPS.findIndex((s) => s.id === 'inspect');
    const widow = { page: 6, kind: 'widow' as const, snippet: 'ending' };
    const orphan = { page: 7, kind: 'orphan' as const, snippet: 'opening' };
    for (const breaks of [[widow], [orphan], [widow, orphan]]) {
      const current = { ...state(inspect, 5), result: 'tutorial.result.break' as const, breaks };
      const pinned = text(render(createElement(PinCard, { state: current, actions: ACTIONS })));
      expect(pinned.includes(t('tutorial.widow', { page: widow.page }))).toBe(breaks.includes(widow));
      expect(pinned.includes(t('tutorial.orphan', { page: orphan.page }))).toBe(breaks.includes(orphan));
    }
  });

  it('leaves the live instruction and replay to one surface when expanding the strip', () => {
    for (const phone of [false, true]) {
      for (const [index, step] of STEPS.entries()) {
        const html = render(createElement(StripBar, {
          state: state(index, 0), actions: ACTIONS, phone, expanded: true, onExpand: noop,
        }));
        expect(text(html)).toContain(t(step.title));
        expect(html).not.toContain('tutorial-locate');
      }
      const inspect = STEPS.findIndex((step) => step.id === 'inspect');
      const current = { ...state(inspect, 5), result: 'tutorial.result.break' as const,
        breaks: [{ page: 6, kind: 'widow' as const, snippet: 'ending' }] };
      const props = { state: current, actions: { ...ACTIONS, showLines: noop } };
      for (const expanded of [false, true]) {
        const html = render(createElement(StripBar, {
          ...props, phone, expanded, onExpand: noop,
          sheet: expanded ? createElement(GuideBody, props) : undefined,
        }));
        expect(html.match(/data-testid="tutorial-show-lines"/g)).toHaveLength(1);
        expect(html).toContain(t('tutorial.showLines'));
      }
    }
  });

  it('offers Redo step with its tip on every surface exactly while the runtime allows it', () => {
    const typeset = STEPS.findIndex((step) => step.id === 'typeset');
    const current = { ...state(typeset, STEPS[typeset].rows.length), result: 'tutorial.result.typeset' as const };
    for (const redoStep of [noop, undefined]) {
      const props = { state: current, actions: { ...ACTIONS, redoStep } };
      for (const html of [
        render(createElement(GuideBody, props)),
        render(createElement(PinCard, props)),
        ...[false, true].map((phone) => render(createElement(StripBar, { ...props, phone, expanded: false, onExpand: noop }))),
      ]) {
        const button = html.match(/<button[^>]*data-testid="tutorial-redo-step"[^>]*>/g) ?? [];
        expect(button).toHaveLength(redoStep ? 1 : 0);
        if (redoStep) expect(html).toContain(t('tutorial.redoStepTip'));
      }
    }
  });

  it('shows both exits on every surface and mentions a PDF only after an export', () => {
    for (const exported of [true, false]) {
      const props = { state: { ...state(STEPS.length, 0), exported }, actions: ACTIONS };
      const guide = render(createElement(GuideBody, props));
      expect(guide.includes(t('tutorial.finish.pdf'))).toBe(exported);
      for (const surface of [guide, render(createElement(PinCard, props)),
        render(createElement(StripBar, { ...props, phone: true, expanded: false, onExpand: noop }))]) {
        expect(text(surface)).toContain(t('tutorial.finish.shelf'));
        expect(text(surface)).toContain(t('tutorial.finish.explore'));
      }
    }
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
    expect(ringBlock).toContain('box-shadow: var(--ring-halo)');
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
