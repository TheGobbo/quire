import { describe, expect, it } from 'vitest';
import {
  extractCoreStructKeys,
  verifyOptionsBounds,
  verifyOptionsEnumSets,
  verifyOptionsHelp,
  verifyOptionsParts,
  verifyOptionsRevealSelectors,
  verifyOptionsStructure,
} from './definitionContract';
import type { OptionsBoundsMap, OptionsSectionDef } from './optionsTypes';

type DemoPart = 'margin' | 'header' | 'rule';
type DemoView = 'page' | 'spread';

interface DemoSpec {
  marginMm: number;
  mode: 'a' | 'b';
  showRule: boolean;
  targets: { header: boolean; rule: boolean };
}

const DEMO_BOUNDS: OptionsBoundsMap<DemoSpec> = {
  marginMm: { min: 5, max: 40, default: 15 },
};

const DEMO_VALUES: DemoSpec = {
  marginMm: 15,
  mode: 'a',
  showRule: true,
  targets: { header: true, rule: false },
};

const DEMO_SECTIONS: readonly OptionsSectionDef<DemoSpec, DemoPart, DemoView>[] = [
  {
    id: 'layout',
    label: 'Layout',
    view: 'page',
    items: [
      {
        id: 'marginMm',
        label: 'Margin',
        control: 'number',
        part: 'margin',
        testId: 'input-demo-margin',
      },
      {
        id: 'mode',
        label: 'Mode',
        control: 'select',
        options: [
          { value: 'a', label: 'Alpha' },
          { value: 'b', label: 'Beta' },
        ],
        view: 'spread',
        testId: 'select-demo-mode',
      },
    ],
  },
  {
    id: 'decor',
    label: 'Decor',
    view: 'spread',
    items: [
      {
        id: 'targets',
        label: 'Targets',
        control: 'chips',
        chips: [
          {
            id: 'h',
            label: 'Header',
            pressed: (v) => v.targets.header,
            part: 'header',
            testId: 'chip-demo-header',
            onToggle: () => {},
          },
          {
            id: 'r',
            label: 'Rule',
            pressed: (v) => v.targets.rule,
            part: 'rule',
            testId: 'chip-demo-rule',
            onToggle: () => {},
          },
        ],
      },
    ],
  },
];

describe('Options definition contract verifier (ui/options layer-pure)', () => {
  it('verifies valid bounds, parts, structure, enums, and reveal selectors cleanly', () => {
    const boundsRes = verifyOptionsBounds(DEMO_SECTIONS, DEMO_BOUNDS);
    expect(boundsRes.violations).toEqual([]);
    expect(boundsRes.boundKeys).toEqual(['marginMm']);

    const partsRes = verifyOptionsParts(DEMO_SECTIONS, DEMO_VALUES, ['margin', 'header', 'rule']);
    expect(partsRes.violations).toEqual([]);
    expect(partsRes.seenParts.size).toBe(3);

    expect(verifyOptionsStructure(DEMO_SECTIONS, DEMO_VALUES)).toEqual([]);
    expect(verifyOptionsEnumSets(DEMO_SECTIONS, DEMO_VALUES, { mode: ['a', 'b'] })).toEqual([]);
    expect(
      verifyOptionsRevealSelectors(DEMO_SECTIONS, DEMO_VALUES, ['page', 'spread'], 'page', [
        ['[data-testid="input-demo-margin"]', 'layout', 'page'],
        ['[data-testid="select-demo-mode"]', 'layout', 'spread'],
        ['[data-testid="chip-demo-header"]', 'decor', 'spread'],
      ]),
    ).toEqual([]);
  });

  it('catches missing bounds, orphan parts, duplicate ids, enum drift, and struct keys', () => {
    const broken: readonly OptionsSectionDef<DemoSpec, string, DemoView>[] = [
      {
        id: 's1',
        label: 'One',
        items: [
          { id: 'unbounded', label: 'No bound', control: 'number', part: 'ghost' },
          { id: 'unbounded', label: '', control: 'text' },
        ],
      },
    ];

    expect(verifyOptionsBounds(broken, DEMO_BOUNDS).violations).toHaveLength(1);
    expect(verifyOptionsParts(broken, DEMO_VALUES, ['margin']).violations).toHaveLength(1);
    expect(verifyOptionsStructure(broken, DEMO_VALUES).length).toBeGreaterThanOrEqual(2);
    expect(verifyOptionsEnumSets(DEMO_SECTIONS, DEMO_VALUES, { mode: ['a', 'c'] })).toHaveLength(1);

    const explained: readonly OptionsSectionDef<DemoSpec, string, DemoView>[] = [
      {
        id: 's1',
        label: 'One',
        items: [
          { id: 'tip', label: 'Tip', control: 'number', title: 'What it does' },
          {
            id: 'choices',
            label: 'Choices',
            control: 'select',
            options: [{ value: 'a', label: 'A', title: 'What A does' }],
            sub: [{ id: 'bare', label: 'Bare', control: 'switch' }],
          },
          { id: 'action', label: 'Action', control: 'button' },
        ],
      },
    ];
    expect(verifyOptionsHelp(explained, DEMO_VALUES)).toEqual(['field "bare" has no help tip']);
    expect(verifyOptionsHelp(explained, DEMO_VALUES, ['bare'])).toEqual([]);
    expect(verifyOptionsHelp(explained, DEMO_VALUES, ['bare', 'tip'])).toHaveLength(1);
    const naming = (title: string): readonly OptionsSectionDef<DemoSpec, string, DemoView>[] => [{
      id: 's1',
      label: 'One',
      items: [{
        id: 'pick',
        label: 'Pick',
        control: 'select',
        title,
        options: [{ value: 'off', label: 'Off' }, { value: 'top', label: 'Top outer' }],
      }],
    }];
    expect(verifyOptionsHelp(naming('Where it sits. With top outer, it moves.'), DEMO_VALUES))
      .toEqual(['field "pick" help names its option "Top outer"']);
    expect(verifyOptionsHelp(naming('Turn it off to hide it.'), DEMO_VALUES)).toHaveLength(1);
    expect(verifyOptionsHelp(naming('Where it sits, offset from the top.'), DEMO_VALUES)).toEqual([]);

    const sampleCore = `
      export type SampleStruct = {
        /* comment */
        alpha: number,
        beta?: string | null,
      };
    `;
    expect([...extractCoreStructKeys(sampleCore, 'SampleStruct')].sort()).toEqual(['alpha', 'beta']);
  });
});
