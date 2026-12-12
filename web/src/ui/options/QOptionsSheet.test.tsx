import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import {
  extractTestIdFromSelector,
  findFieldOwner,
  findSectionForSelector,
  normalizeLinkParts,
  normalizeNotes,
  type OptionsBoundsMap,
  type OptionsSectionDef,
  QOptionsDialog,
  QOptionsSheet,
  resolveOffState,
  resolveTargetView,
  walkSectionFields,
} from './index';

type DemoPart = 'accentInk' | 'accentHeadings' | 'accentRules' | 'runningHeads';
type DemoView = 'chapter' | 'body' | 'pages';

interface DemoValues {
  font: string | null;
  enabled: boolean;
  sizePt: number;
  mode: 'a' | 'b';
  textCase: 'as_written' | 'uppercase' | 'small_caps';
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
  textCase: 'as_written',
  extraText: 'Hello',
  customValue: '#8B2626',
  targets: { headings: true, rules: false },
};

describe('optionsTypes and useOptionsState helpers', () => {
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

  it('normalizes notes and single or multi-part preview link keys', () => {
    expect(normalizeNotes(null)).toEqual([]);
    expect(normalizeNotes(undefined)).toEqual([]);
    expect(normalizeNotes({ text: 'One' })).toEqual([{ text: 'One' }]);
    expect(normalizeNotes([{ text: 'A' }, { text: 'B', tone: 'warn' }])).toEqual([
      { text: 'A' },
      { text: 'B', tone: 'warn' },
    ]);
    expect(normalizeLinkParts(undefined)).toEqual([]);
    expect(normalizeLinkParts<DemoPart>('accentInk')).toEqual(['accentInk']);
    expect(normalizeLinkParts<DemoPart>(['accentHeadings', 'accentRules'])).toEqual([
      'accentHeadings',
      'accentRules',
    ]);
  });

  it('walks nested sub-fields and resolves selector owners and preview views', () => {
    const sections: readonly OptionsSectionDef<DemoValues, DemoPart, DemoView>[] = [
      {
        id: 'opener',
        label: 'Opener',
        view: 'chapter',
        items: [
          {
            id: 'font',
            label: 'Font',
            control: 'select',
            testId: 'select-font',
            options: [{ value: 'a', label: 'A' }],
          },
          {
            id: 'enabled',
            label: 'Running heads',
            control: 'switch',
            testId: 'switch-heads',
            view: 'body',
            sub: [
              {
                id: 'sizePt',
                label: 'Size',
                control: 'number',
                testId: 'input-size',
                part: 'runningHeads',
              },
            ],
          },
        ],
      },
      {
        id: 'pages',
        label: 'Pages',
        view: (v) => (v.enabled ? 'pages' : 'chapter'),
        items: [
          {
            id: 'targets',
            label: 'Apply to',
            control: 'chips',
            chips: [
              {
                id: 'headings',
                label: 'Headings',
                pressed: (v) => v.targets.headings,
                part: 'accentHeadings',
                testId: 'chip-headings',
                onToggle: () => {},
              },
            ],
          },
        ],
      },
    ];

    const visited: string[] = [];
    walkSectionFields(sections, ({ field }) => visited.push(field.id));
    expect(visited).toEqual(['font', 'enabled', 'sizePt', 'targets']);

    const owner = findFieldOwner(sections, ({ field }) => field.id === 'sizePt');
    expect(owner?.section.id).toBe('opener');
    expect(owner?.parent?.id).toBe('enabled');

    expect(extractTestIdFromSelector('[data-testid="input-size"]')).toBe('input-size');
    expect(extractTestIdFromSelector('plain')).toBeNull();
    expect(findSectionForSelector(sections, BASE_VALUES, '[data-testid="input-size"]')?.id).toBe(
      'opener',
    );
    expect(findSectionForSelector(sections, BASE_VALUES, '[data-testid="chip-headings"]')?.id).toBe(
      'pages',
    );

    const available: readonly DemoView[] = ['chapter', 'body', 'pages'];
    expect(
      resolveTargetView(BASE_VALUES, 'chapter', sections[0], sections[0].items[1] as never, available),
    ).toBe('body');
    expect(resolveTargetView(BASE_VALUES, 'chapter', sections[1], null, available)).toBe('pages');
    expect(
      resolveTargetView({ ...BASE_VALUES, enabled: false }, 'body', sections[1], null, available),
    ).toBe('chapter');
  });
});

describe('QOptionsSheet', () => {
  it('renders aligned property-sheet rows with bounds, case control, custom renderers, chips, and preview links', () => {
    const section: OptionsSectionDef<DemoValues, DemoPart, DemoView> = {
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
          notePlacement: 'below',
          note: (v) => [
            ...(!v.font
              ? [{ text: 'May misalign columns', tone: 'warn' as const, testId: 'note-warn' }]
              : []),
            { text: 'Not in preview', tip: 'No code sample in preview', testId: 'note-info' },
          ],
        },
        {
          id: 'textCase',
          label: 'Case',
          control: 'case',
          testId: 'case-demo-title',
          caseLabels: { asWritten: 'As written', uppercase: 'Uppercase', smallCaps: 'Small caps' },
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
          wide: true,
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
    expect(html).toContain('data-testid="case-demo-title"');
    expect(html).toContain('data-testid="case-demo-title-as_written"');
    expect(html).toContain('data-testid="case-demo-title-uppercase"');
    expect(html).toContain('data-testid="case-demo-title-small_caps"');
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

  it('disables all sub-settings when a parent is off, states the reason once, and allows silent dim', () => {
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

    // Off sub-group dims itself once, states the reason once, and suppresses child-level off notes.
    expect(offHtml).toContain('data-testid="group-demo-heads"');
    expect(offHtml).toContain('data-off=""');
    expect(offHtml.match(/Turn on Running heads to edit/g)).toHaveLength(1);
    expect(offHtml).not.toContain('Per-child reason must be suppressed');
    expect(offHtml).toContain('data-testid="input-demo-size"');
    expect(offHtml).toMatch(/data-testid="input-demo-size"[^>]*disabled=""/);
    expect(offHtml).toMatch(/data-testid="seg-demo-mode"[^>]*data-disabled=""/);

    // Silent boolean `subOff: () => true` dims the sub-group cleanly without emitting a reason note.
    const silentSection: OptionsSectionDef<DemoValues> = {
      id: 'silent-sub',
      label: 'Drop cap',
      items: [
        {
          id: 'mode',
          label: 'Drop cap',
          control: 'select',
          options: [{ value: 'a', label: 'None' }],
          subTestId: 'group-silent',
          subOff: () => true,
          sub: [
            {
              id: 'sizePt',
              label: 'Lines',
              control: 'number',
              testId: 'input-silent-lines',
            },
          ],
        },
      ],
    };
    const silentHtml = renderToStaticMarkup(
      <QOptionsSheet
        section={silentSection}
        values={BASE_VALUES}
        bounds={BOUNDS}
        onChange={() => {}}
      />,
    );
    expect(silentHtml).toContain('data-testid="group-silent"');
    expect(silentHtml).toContain('data-off=""');
    expect(silentHtml).not.toContain('role="note"');
    expect(silentHtml).toMatch(/data-testid="input-silent-lines"[^>]*disabled=""/);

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

  it('renders QOptionsDialog subjects rail with valid ARIA listbox groups, null-active tabbable fallback, and side tabs', () => {
    const sections: readonly OptionsSectionDef<DemoValues>[] = [
      {
        id: 'art',
        label: 'Artwork',
        items: [{ id: 'enabled', label: 'Show artwork', control: 'switch', testId: 'sw-art' }],
      },
      {
        id: 'text',
        label: 'Text',
        items: [{ id: 'extraText', label: 'Subtitle', control: 'text', testId: 'in-sub' }],
      },
    ];

    const html = renderToStaticMarkup(
      <QOptionsDialog
        open
        onOpenChange={() => {}}
        title="Book Pages"
        sections={sections}
        values={BASE_VALUES}
        onChange={() => {}}
        sideTop={<div data-testid="demo-side-top">Custom side banner</div>}
        subjects={{
          label: 'Book pages',
          tabsLabel: 'Page settings',
          activeId: null,
          onSelect: () => {},
          top: <button type="button" data-testid="demo-add-page">Add page</button>,
          items: () => [
            { id: 'title', label: 'Title page', group: 'Front', testId: 'subj-title' },
            { id: 'dedication', label: 'Dedication', group: 'Front', testId: 'subj-ded' },
            { id: 'end', label: 'End page', group: 'Back', off: true, testId: 'subj-end' },
            { customRow: <span data-testid="subj-custom">2 blank pages</span> },
          ],
        }}
      />,
    );

    // Valid listbox semantics: `subjects.top` and `customRow` stay outside `role="listbox"`,
    // groups use `role="group"`, and with `activeId: null` the first option receives `tabindex="0"`.
    expect(html).toContain('role="listbox"');
    expect(html).toContain('role="group"');
    expect(html).toContain('data-testid="demo-add-page"');
    expect(html).toContain('data-testid="demo-side-top"');
    expect(html).toContain('data-testid="subj-custom"');
    expect(html).toMatch(/tabindex="0"[^>]*data-subject-option="title"/);
    expect(html).toMatch(/tabindex="-1"[^>]*data-subject-option="dedication"/);
    expect(html).toMatch(/role="tablist"[^>]*aria-orientation="horizontal"/);
    expect(html).toContain('data-side-tab="art"');
    expect(html).toContain('data-side-tab="text"');
  });
});
