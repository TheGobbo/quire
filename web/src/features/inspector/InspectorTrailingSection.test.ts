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

function renderSection(nudgePreview: NudgeReport | null, items: ShortTrailingPage[]): string {
  const handle = createStudioStore({
    createClient: async () => createMockClient(),
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  const section = createElement(InspectorTrailingSection, {
    items,
    totalPages: 22,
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
  return renderToStaticMarkup(
    createElement(I18nProvider, {
      initialLocale: 'en',
      children: createElement(StudioStoreContext.Provider, { value: handle.store }, section),
    }),
  );
}

function renderSummary(nudgePreview: NudgeReport): string {
  const html = renderSection(nudgePreview, nudgePreview.after_short_trailing > 0 ? [SHORT] : []);
  // The result line and what follows it, as text: attributes (hover tips) are left out.
  const start = html.indexOf('data-testid="nudge-preview-summary"');
  expect(start).toBeGreaterThan(-1);
  return html.slice(start).replace(/<[^>]+>/g, ' ');
}

describe('InspectorTrailingSection chapter outcomes', () => {
  it('keeps trial precision in the visible row and its accessible description', () => {
    const trial = { ...UNRESOLVED, leading_delta_pt: -0.035, tracking_em: 0.0135 };
    const html = renderSection(report(true, [trial], 1), [SHORT]);
    expect(html).toContain('−0.035 pt · +0.0135 em');
    expect(html).toContain('letter spacing +0.0135\u00a0em');
  });

  it('marks a short page without implying a result before Check or after Apply', () => {
    for (const state of [null, report(false, [UNRESOLVED], 1)]) {
      const html = renderSection(state, [SHORT]);
      expect(html).toMatch(/data-q-slot="badge"[^>]*badge-warn[^>]*><svg/);
      expect(html).not.toContain('trailing-outcome-');
      expect(html).not.toContain('role="note"');
    }
  });

  it('shows an outcome per chapter, with a focusable tip only for attempted adjustments', () => {
    const second = { ...SHORT, node_id: 6, title: 'Chapter 6', page: 17 };
    const resolved = { ...UNRESOLVED, node_id: second.node_id, title: second.title, resolved: true };
    const mixed = renderSection(
      { ...report(true, [resolved, UNRESOLVED], 1), before_short_trailing: 2 },
      [SHORT, second],
    );
    expect(mixed).toMatch(/trailing-outcome-4"[^>]*role="note"[^>]*badge-warn[^>]*>Unchanged</);
    expect(mixed).toMatch(/trailing-outcome-6"[^>]*role="note"[^>]*badge-ok[^>]*>Fixed</);

    const noAdjustment = renderSection(report(true, [], 1), [SHORT]);
    expect(noAdjustment).toMatch(/trailing-outcome-4"[^>]*badge-warn[^>]*>Unchanged</);
    expect(noAdjustment).not.toContain('role="note"');
  });
});

describe('InspectorTrailingSection result line', () => {
  // Invariant: a Preview or an Apply that resolved no chapter says so, since it changed nothing.
  it('says none resolved after an Apply that resolved no chapter, as after a Preview', () => {
    for (const actions of [[], [UNRESOLVED]]) {
      for (const dryRun of [true, false]) {
        const summary = renderSummary(report(dryRun, actions, 1));
        expect(summary).toContain(dryRun ? 'Preview:' : 'Done:');
        expect(summary).toContain('None fixed at these limits.');
        expect(summary).not.toContain('→');
      }
    }
  });

  it('keeps the note off a run that resolved a chapter', () => {
    const resolved = { ...UNRESOLVED, resolved: true };
    expect(renderSummary(report(true, [resolved], 0))).not.toContain('None fixed');
    expect(renderSummary(report(false, [resolved], 0))).not.toContain('None fixed');
  });

  it('counts the short pages it fixed and gives only the totals that changed', () => {
    const resolved = { ...UNRESOLVED, resolved: true };
    const text = (changes: Partial<NudgeReport>) => {
      const run = { ...report(false, [resolved], 0), before_short_trailing: 3, ...changes };
      return renderSection(run, [SHORT]).split('data-testid="nudge-preview-summary"')[1].split('data-testid=')[0]
        .replace(/^[^>]*>/, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').replace(/ <div.*$/, '').trim();
    };
    expect(text({ after_short_trailing: 2, after_pages: 21 })).toBe('Done: 1 of 3 short pages fixed 22 → 21 pages');
    expect(text({ after_pages: 1021, before_pages: 1024, after_sheets: 5 }))
      .toBe('Done: 3 short pages fixed 1,024 → 1,021 pages 6 → 5 sheets');
    expect(text({ before_short_trailing: 1 })).toBe('Done: 1 short page fixed');
  });

  it('names the dry run Check and sets a run\'s result apart as a line of its own', () => {
    const tag = (html: string, testId: string) =>
      html.match(new RegExp(`<[^>]*data-testid="${testId}"[^>]*>`))?.[0] ?? '';
    const classes = (html: string) => tag(html, 'nudge-preview-summary').match(/class="([^"]*)"/)?.[1].split(' ') ?? [];
    const idle = renderSection(null, [SHORT]);
    expect(idle).toMatch(/data-testid="inspector-nudge-preview"[^>]*>(<[^>]*>)*[^<]*Check/);
    expect(idle).not.toContain('>Preview<');
    const resolved = { ...UNRESOLVED, resolved: true };
    for (const run of [report(true, [resolved], 0), report(false, [resolved], 0)]) {
      const shown = classes(renderSection(run, [SHORT]));
      expect(shown.length).toBe(2);
      expect(shown).toEqual(expect.arrayContaining(classes(idle)));
    }
    expect(classes(idle).length).toBe(1);
  });
});
