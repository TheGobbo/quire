// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, expect, it } from 'vitest';
import { I18nProvider } from '@/i18n';
import { STEPS } from './steps';
import { GuideBody, type GuideActions, type GuideState, PinCard, StripBar } from './tutorialView';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const host = document.body.appendChild(document.createElement('div'));
const root = createRoot(host);
afterEach(() => act(() => root.render(<></>)));

const none = () => {};
const actions: GuideActions = {
  back: none, next: none, locate: none, close: none, toggleList: none, jump: none, done: none, bookshelf: undefined,
};
const endingsStep = STEPS.findIndex((step) => step.id === 'endings');
const state: GuideState = {
  index: endingsStep,
  orientation: null,
  result: 'tutorial.result.endings',
  endings: { before: 2, after: 1, chapters: [4] },
  endingMove: { nodeId: 4, chapter: 'Chapter II', lines: 3, from: 10, to: 9, blank: true },
  latched: STEPS[endingsStep].rows.length,
  skipped: [],
  listOpen: false,
  coarse: false,
  mac: false,
};

const move = () => host.querySelector('[data-testid="tutorial-ending-move"]');

it('leaves the moved ending out of the strip at the foot of the sheet, where the page note says it', () => {
  // The strip shares a short window with the Inspector: one more line hides the row to tune.
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <StripBar state={state} actions={actions} phone expanded={false} onExpand={none} />
    </I18nProvider>,
  ));
  expect(host.querySelector('[data-testid="tutorial-result"]')).not.toBeNull();
  expect(move()).toBeNull();
});

it('keeps the moved ending on the card pinned above the Inspector', () => {
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <PinCard state={state} actions={actions} />
    </I18nProvider>,
  ));
  expect(move()?.textContent).toBe('“Chapter II” now ends on page 9, so page 10 stays blank.');
});

it('keeps the moved ending in the expanded guide: the rail, the phone dock and the raised sheet', () => {
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <GuideBody state={state} actions={actions} />
    </I18nProvider>,
  ));
  expect(move()?.textContent).toBe('“Chapter II” now ends on page 9, so page 10 stays blank.');
});

it('says only where the chapter now ends when its old page does not print blank', () => {
  const kept: GuideState = { ...state, endingMove: { ...state.endingMove!, blank: false } };
  act(() => root.render(
    <I18nProvider initialLocale="en">
      <PinCard state={kept} actions={actions} />
    </I18nProvider>,
  ));
  expect(move()?.textContent).toBe('“Chapter II” now ends on page 9.');
  expect(move()?.getAttribute('data-q-tip')).toBeNull();
});
