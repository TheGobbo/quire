import { describe, expect, it } from 'vitest';
import type { ImpositionSpec } from '@/client/types';
import { makeTestVolumeSettings, TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { getOptionsBound, isOptionsGroup, resolveOffState, walkSectionFields } from '@/ui';
import { buildSignaturesMapSettingsSections, signatureOfSheet } from './SignaturesMapDialog';

const bounds = TEST_CONTRACT_BOUNDS.imposition;
const t = (key: string) => key;

function baseImp(overrides: Partial<ImpositionSpec> = {}): ImpositionSpec {
  return {
    ...makeTestVolumeSettings().imposition,
    ...overrides,
  };
}

describe('Signatures Map QOptionsSheet settings contract', () => {
  it('exposes labelled flyleaf number rows without name-as-unit strings and bound to ContractBounds', () => {
    const sections = buildSignaturesMapSettingsSections(t);
    expect(sections.map((s) => s.id)).toEqual(['gatherings', 'blanks']);

    const byId = new Map<string, { unit?: string; boundKey?: string; testId?: string; label?: unknown }>();
    walkSectionFields(sections, ({ field }) => {
      byId.set(field.id, field);
      if (field.control === 'number' || field.boundKey) {
        const key = field.boundKey ?? field.id;
        expect(getOptionsBound(bounds, key), `missing bound for ${key}`).toBeDefined();
      }
    });

    for (const id of ['front_flyleaves', 'back_flyleaves'] as const) {
      const f = byId.get(id);
      expect(f, id).toBeDefined();
      expect(f!.unit, `${id} should not carry its name as a unit`).toBeUndefined();
      expect(f!.boundKey).toBe(id);
      expect(f!.label).toBeTruthy();
    }
    expect(byId.get('uniform_signatures')?.testId).toBe('sig-dialog-uniform-sigs');
    expect(byId.get('balance_signatures')?.testId).toBe('sig-dialog-balance-sigs');
    expect(byId.get('blank_placement')?.testId).toBe('sig-map-blank-placement');
    expect(byId.get('front_flyleaves')?.testId).toBe('sig-dialog-front-flyleaves');
    expect(byId.get('back_flyleaves')?.testId).toBe('sig-dialog-back-flyleaves');
  });

  it('single-dims the gatherings group when custom signatures are active and disables balance when uniform is on', () => {
    const [gatheringsSection] = buildSignaturesMapSettingsSections(t);
    const group = gatheringsSection.items[0];
    expect(isOptionsGroup(group)).toBe(true);
    if (!isOptionsGroup(group)) return;

    const customImp = baseImp({ custom_signatures: [4, 4] });
    const groupOffCustom = resolveOffState(group.off?.(customImp));
    expect(groupOffCustom.disabled).toBe(true);
    expect(groupOffCustom.note?.text).toBe('sig.customSizesActive');

    const uniform = group.fields.find((f) => f.id === 'uniform_signatures')!;
    const balance = group.fields.find((f) => f.id === 'balance_signatures')!;
    for (const uniform_signatures of [false, true]) {
      for (const balance_signatures of [false, true]) {
        const saved = { ...customImp, uniform_signatures, balance_signatures };
        expect([uniform.get?.(saved), balance.get?.(saved)]).toEqual([false, false]);
        const restored = { ...saved, custom_signatures: null };
        expect([uniform.get?.(restored), balance.get?.(restored)]).toEqual([
          uniform_signatures, !uniform_signatures && balance_signatures,
        ]);
      }
    }

    const uniformImp = baseImp({ uniform_signatures: true, custom_signatures: null });
    expect(resolveOffState(group.off?.(uniformImp)).disabled).toBe(false);
    const balanceOffUniform = resolveOffState(balance.off?.(uniformImp));
    expect(balanceOffUniform.disabled).toBe(true);
    expect(balanceOffUniform.note?.text).toBe('sig.balanceOffUniform');
  });

  it('maps 1-based sheet numbers to their owning 1-based signature', () => {
    const plan = {
      sheets_per_sig: [4, 3, 2],
      minimum_sheets: 8,
      total_sheets: 9,
      logical_pages: 32,
      padded_pages: 36,
      pages_per_sheet: 4,
      blank_pages: 4,
      leading_blank_pages: 0,
      trailing_blank_pages: 4,
      front_flyleaf_pages: 0,
      back_flyleaf_pages: 0,
    };
    expect(signatureOfSheet(plan, 0)).toBe(0);
    expect(signatureOfSheet(plan, 1)).toBe(1);
    expect(signatureOfSheet(plan, 4)).toBe(1);
    expect(signatureOfSheet(plan, 5)).toBe(2);
    expect(signatureOfSheet(plan, 7)).toBe(2);
    expect(signatureOfSheet(plan, 8)).toBe(3);
    expect(signatureOfSheet(plan, 10)).toBe(0);
  });
});
