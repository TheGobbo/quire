import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import type { NudgeAction, NudgeReport, ShortTrailingPage } from '@/client/types';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient } from '@/state/store/testHarness';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { StudioStoreContext } from '@/state/studioStore';
import { InspectorTrailingSection } from './InspectorTrailingSection';

const SHORT: ShortTrailingPage = { node_id: 4, title: 'Chapter 4', page: 10, trailing_lines: 2, trailing_fill_ratio: 0.1 };

function report(dryRun: boolean, actions: NudgeAction[], shortAfter: number): NudgeReport {
  return {
    dry_run: dryRun,
    volume_id: 0,
    before_pages: 22,
    after_pages: 22,
    before_short_trailing: 1,
    after_short_trailing: shortAfter,
    before_sheets: 6,
    after_sheets: 6,
    actions,
    state_version: 1,
  };
}

const UNRESOLVED: NudgeAction = {
  node_id: 4,
  title: 'Chapter 4',
  before_trailing_lines: 2,
  leading_delta_pt: -0.05,
  tracking_em: 0,
  resolved: false,
};

function renderSummary(nudgePreview: NudgeReport): string {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const section = createElement(InspectorTrailingSection, {
    items: nudgePreview.after_short_trailing > 0 ? [SHORT] : [],
    bounds: TEST_CONTRACT_BOUNDS.nudge,
    maxLeading: 0.05,
    maxTracking: 0,
    onLimitsChange: () => {},
    nudgePreview,
    busyMode: null,
    held: false,
    holdTip: '',
    onRunNudge: async () => {},
    onTuneChapter: () => {},
    activeSpreadPage: 1,
    resetKey: 'k',
  });
  const html = renderToStaticMarkup(
    createElement(I18nProvider, {
      initialLocale: 'en',
      children: createElement(StudioStoreContext.Provider, { value: handle.store }, section),
    }),
  );
  // The result line and what follows it, as text: attributes (hover tips) are left out.
  const start = html.indexOf('data-testid="nudge-preview-summary"');
  expect(start).toBeGreaterThan(-1);
  return html.slice(start).replace(/<[^>]+>/g, ' ');
}

describe('InspectorTrailingSection result line', () => {
  // Invariant: a Preview or an Apply that resolved no chapter says so, since it changed nothing.
  it('says none resolved after an Apply that resolved no chapter, as after a Preview', () => {
    for (const actions of [[], [UNRESOLVED]]) {
      expect(renderSummary(report(true, actions, 1))).toContain('None resolved at these limits.');
      const applied = renderSummary(report(false, actions, 1));
      expect(applied).toContain('Applied:');
      expect(applied).toContain('None resolved at these limits.');
    }
  });

  it('keeps the note off a run that resolved a chapter', () => {
    const resolved = { ...UNRESOLVED, resolved: true };
    expect(renderSummary(report(true, [resolved], 0))).not.toContain('None resolved');
    expect(renderSummary(report(false, [resolved], 0))).not.toContain('None resolved');
  });
});
