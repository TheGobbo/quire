import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import {
  normalizeNotes,
  type OptionsBoundsMap,
  type OptionsSectionDef,
  QOptionsSheet,
  resolveOffState,
} from './index';

interface DemoValues {
  font: string | null;
  enabled: boolean;
  sizePt: number;
  mode: 'a' | 'b';
  extraText: string;
  customValue: string;
  targets: { headings: boolean; rules: boolean };
}

const BOUNDS: OptionsBoundsMap<DemoValues> = {
  sizePt: { min: 6, max: 24, default: 10 },
};

const BASE_VALUES: DemoValues = {
  font: null,
  enabled: true,
  sizePt: 11,
  mode: 'a',
  extraText: 'Hello',
  customValue: '#8B2626',
  targets: { headings: true, rules: false },
};

describe('optionsTypes helpers', () => {
  it('resolves boolean, string, and structured off states cleanly', () => {
    expect(resolveOffState(undefined)).toEqual({ disabled: false, note: null });
    expect(resolveOffState(false)).toEqual({ disabled: false, note: null });
    expect(resolveOffState(true)).toEqual({ disabled: true, note: null });
    expect(resolveOffState('Requires ink')).toEqual({
      disabled: true,
      note: { text: 'Requires ink' },
    });
    expect(resolveOffState({ text: 'Off', tip: 'Details', testId: 'off-note' })).toEqual({
      disabled: true,
      note: { text: 'Off', tip: 'Details', testId: 'off-note' },
    });
  });

  it('normalizes single, array, and empty notes', () => {
    expect(normalizeNotes(null)).toEqual([]);
    expect(normalizeNotes(undefined)).toEqual([]);
    expect(normalizeNotes({ text: 'One' })).toEqual([{ text: 'One' }]);
    expect(normalizeNotes([{ text: 'A' }, { text: 'B', tone: 'warn' }])).toEqual([
      { text: 'A' },
      { text: 'B', tone: 'warn' },
    ]);
  });
});

describe('QOptionsSheet', () => {
  it('renders rows from a definition with bounds, custom renderers, chips, and preview links', () => {
    const section: OptionsSectionDef<DemoValues> = {
      id: 'demo',
      label: 'Demo Section',
      testId: 'sheet-demo',
      items: [
        {
          id: 'font',
          label: 'Code font',
          control: 'select',
          nullOptionValue: '__body__',
          testId: 'select-demo-font',
          options: [
            { value: '__body__', label: 'Match body' },
            { value: 'Mono', label: 'Mono' },
          ],
          notePlacement: 'beside',
          note: (v) => [
            ...(!v.font
              ? [{ text: 'May misalign columns', tone: 'warn' as const, testId: 'note-warn' }]
              : []),
            { text: 'Not in preview', tip: 'No code sample in preview', testId: 'note-info' },
          ],
        },
        {
          id: 'customValue',
          control: 'custom',
          part: 'accentInk',
          partTarget: true,
          render: ({ values }) => <span data-testid="custom-swatch">{values.customValue}</span>,
        },
        {
          id: 'targets',
          label: 'Apply to',
          labelId: 'demo-apply-label',
          control: 'chips',
          reserveNoteSlot: true,
          chips: [
            {
              id: 'headings',
              label: 'Headings',
              pressed: (v) => v.targets.headings,
              part: 'accentHeadings',
              testId: 'chip-demo-headings',
              onToggle: () => {},
            },
            {
              id: 'rules',
              label: 'Rules',
              pressed: (v) => v.targets.rules,
              part: 'accentRules',
              testId: 'chip-demo-rules',
              onToggle: () => {},
            },
          ],
        },
      ],
    };

    const html = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={BASE_VALUES}
        bounds={BOUNDS}
        onChange={() => {}}
        linkProps={(part, target) => ({
          'data-link': part,
          'data-link-target': target ? '' : undefined,
        })}
      />,
    );

    expect(html).toContain('data-testid="sheet-demo"');
    expect(html).toContain('Demo Section');
    expect(html).toContain('data-testid="select-demo-font"');
    expect(html).toContain('data-testid="note-warn"');
    expect(html).toContain('data-tone="warn"');
    expect(html).toContain('data-testid="note-info"');
    expect(html).toContain('data-link="accentInk"');
    expect(html).toContain('data-link-target=""');
    expect(html).toContain('data-testid="custom-swatch"');
    expect(html).toContain('#8B2626');
    expect(html).toContain('id="demo-apply-label"');
    expect(html).toContain('data-link="accentHeadings"');
    expect(html).toContain('data-testid="chip-demo-headings"');
    expect(html).toContain('data-testid="chip-demo-rules"');
  });

  it('disables all sub-settings when a parent is off and states the off reason exactly once', () => {
    const section: OptionsSectionDef<DemoValues> = {
      id: 'sub-demo',
      label: 'Headers',
      items: [
        {
          id: 'enabled',
          label: 'Running heads',
          control: 'switch',
          testId: 'switch-demo-heads',
          subLabel: 'Running head style',
          subTestId: 'group-demo-heads',
          subOff: (v) =>
            v.enabled
              ? false
              : {
                  text: 'Turn on Running heads to edit',
                  tip: 'Enable the switch above',
                  testId: 'reason-heads-off',
                },
          sub: [
            {
              id: 'sizePt',
              label: 'Size',
              control: 'number',
              step: 0.5,
              unit: 'pt',
              testId: 'input-demo-size',
              off: () => 'Per-child reason must be suppressed when parent is off',
            },
            {
              id: 'mode',
              label: 'Mode',
              control: 'segment',
              testId: 'seg-demo-mode',
              options: [
                { value: 'a', label: 'Alpha' },
                { value: 'b', label: 'Beta' },
              ],
            },
          ],
        },
      ],
    };

    const offHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={{ ...BASE_VALUES, enabled: false }}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );

    // Off sub-group dims itself, states the reason once, and suppresses child-level off notes.
    expect(offHtml).toContain('data-testid="group-demo-heads"');
    expect(offHtml).toContain('data-off=""');
    expect(offHtml.match(/Turn on Running heads to edit/g)).toHaveLength(1);
    expect(offHtml).not.toContain('Per-child reason must be suppressed');
    expect(offHtml).toContain('data-testid="input-demo-size"');
    expect(offHtml).toMatch(/data-testid="input-demo-size"[^>]*disabled=""/);
    expect(offHtml).toMatch(/data-testid="seg-demo-mode"[^>]*data-disabled=""/);

    // When enabled, the parent off reason disappears, child-level off reason surfaces, and enabled siblings unlock.
    const onHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={{ ...BASE_VALUES, enabled: true }}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(onHtml).not.toContain('Turn on Running heads to edit');
    expect(onHtml).toContain('Per-child reason must be suppressed when parent is off');
    expect(onHtml).not.toMatch(/data-testid="seg-demo-mode"[^>]*data-disabled=""/);

    // Bounds propagate min/max directly to bounded controls (slider exposes aria-valuemin/max).
    const sliderSection: OptionsSectionDef<DemoValues> = {
      id: 'bounded',
      label: 'Bounded',
      items: [
        {
          id: 'sizePt',
          label: 'Size slider',
          control: 'slider',
          testId: 'slider-demo-size',
        },
      ],
    };
    const sliderHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={sliderSection}
        values={BASE_VALUES}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(sliderHtml).toContain('min="6"');
    expect(sliderHtml).toContain('max="24"');
  });

  it('honors show predicates on fields and groups and supports off groups', () => {
    const section: OptionsSectionDef<DemoValues> = {
      id: 'conditional',
      label: 'Conditional',
      items: [
        {
          id: 'extraText',
          label: 'Hidden text',
          control: 'text',
          testId: 'input-hidden-text',
          show: (v) => v.mode === 'b',
        },
        {
          kind: 'group',
          id: 'grp',
          label: 'Grouped settings',
          testId: 'group-explicit',
          off: (v) => (!v.enabled ? 'Group disabled once' : false),
          fields: [
            {
              id: 'sizePt',
              label: 'Group size',
              control: 'number',
              testId: 'input-group-size',
            },
          ],
        },
      ],
    };

    const hiddenHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={{ ...BASE_VALUES, mode: 'a', enabled: false }}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(hiddenHtml).not.toContain('input-hidden-text');
    expect(hiddenHtml).toContain('data-testid="group-explicit"');
    expect(hiddenHtml.match(/Group disabled once/g)).toHaveLength(1);
    expect(hiddenHtml).toMatch(/data-testid="input-group-size"[^>]*disabled=""/);

    const shownHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={{ ...BASE_VALUES, mode: 'b', enabled: true }}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(shownHtml).toContain('data-testid="input-hidden-text"');
    expect(shownHtml).not.toContain('Group disabled once');
  });

  it('suppresses subOff note when the parent field itself is already disabled', () => {
    const section: OptionsSectionDef<DemoValues> = {
      id: 'parent-off',
      label: 'Parent off',
      items: [
        {
          id: 'enabled',
          label: 'Parent toggle',
          control: 'switch',
          off: () => 'Parent unavailable',
          subLabel: 'Child settings',
          subOff: () => 'Sub unavailable',
          sub: [
            {
              id: 'sizePt',
              label: 'Child size',
              control: 'number',
              testId: 'input-parent-off-child',
            },
          ],
        },
      ],
    };

    const html = renderToStaticMarkup(
      <QOptionsSheet
        section={section}
        values={BASE_VALUES}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(html).toContain('Parent unavailable');
    expect(html).not.toContain('Sub unavailable');
    expect(html).toMatch(/data-testid="input-parent-off-child"[^>]*disabled=""/);
  });
});
