import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import {
  verifyOptionsEnumSets,
  verifyOptionsFields,
  verifyOptionsRevealSelectors,
  verifyOptionsHelp,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import { findOwnerForSelector } from '@/ui/options/useOptionsState';
import {
  buildSettingsDialogSections,
  SETTINGS_DIAGNOSTICS_SELECTOR,
  SETTINGS_FOCUS_SELECTORS,
  settingsCompileLimitChoice,
  settingsCompileLimitOverride,
  type SettingsCompileLimit,
  type SettingsDialogValues,
} from './settingsDialog.options';

const values: SettingsDialogValues = {
  theme: 'system',
  locale: 'en',
  memoryProfile: 'balanced',
  compileLimit: 'default',
  autoCheckUpdates: true,
  mcpProvider: 'codex',
};

const VALUE_KEYS = new Set<string>(Object.keys(values));
const CUSTOM_FIELDS = new Set([
  'accent',
  'customThemeCss',
  'mcpActions',
  'mcpSnippet',
  'diagnostics',
  'runtime',
  'version',
]);

function makeSections(isNative: boolean) {
  const none = () => null;
  return buildSettingsDialogSections({
    t: createTranslator('en', null).t,
    locales: [
      { code: 'en', label: 'English' },
      { code: 'de', label: 'Deutsch' },
    ],
    isNative,
    customThemeCssPresent: false,
    renderAccent: none,
    openFormatGuide: none,
    renderRuntime: none,
    renderCustomTheme: none,
    renderMcpActions: none,
    renderMcpSnippet: none,
    renderDiagnostics: none,
    renderVersion: none,
  });
}

function visibleSectionIds(isNative: boolean) {
  return makeSections(isNative)
    .filter((s) => !s.show || s.show(values))
    .map((s) => s.id);
}

function coreUnion(typeName: string): string[] {
  const coreTs = readFileSync(resolve(process.cwd(), 'src/client/generated/core.ts'), 'utf8');
  const m = new RegExp(`export type ${typeName} = ([^;]+);`).exec(coreTs);
  if (!m) throw new Error(`generated core.ts missing ${typeName}`);
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]);
}

describe('Studio Settings definition contract', () => {
  it('has unique ids and an accessible name on every field in both runtimes', () => {
    for (const isNative of [true, false]) {
      expect(verifyOptionsStructure(makeSections(isNative), values)).toEqual([]);
      expect(verifyOptionsHelp(makeSections(isNative), values, ['theme', 'locale', 'mcpProvider'])).toEqual([]);
    }
  });

  it('binds every built-in setting to a SettingsDialogValues key and every button to an action', () => {
    const violations = verifyOptionsFields(makeSections(true), (field) => {
      if (field.control === 'button') return field.onAction ? null : `missing action for ${field.id}`;
      if (field.control === 'custom') {
        return CUSTOM_FIELDS.has(field.id) ? null : `unexpected custom field ${field.id}`;
      }
      return VALUE_KEYS.has(field.id) ? null : `unknown settings value ${field.id}`;
    });
    expect(violations).toEqual([]);
  });

  it('offers the generated MemoryProfile union and the fixed choice sets', () => {
    expect(
      verifyOptionsEnumSets(makeSections(true), values, {
        theme: ['light', 'dark', 'system'],
        locale: ['en', 'de'],
        memoryProfile: coreUnion('MemoryProfile'),
        compileLimit: ['default', '3000', '5000', '0'],
        mcpProvider: ['codex', 'antigravity', 'claude', 'json'],
      }),
    ).toEqual([]);
  });

  it('labels every row apart from its section heading', () => {
    for (const section of makeSections(true)) {
      for (const item of section.items) {
        if ('kind' in item) {
          expect(item.label).not.toBe(section.label);
          continue;
        }
        if (item.wide) continue;
        expect(item.label, `${section.id}.${item.id}`).toBeTruthy();
        expect(item.label).not.toBe(section.label);
      }
    }
  });

  it('shows the Advanced section (custom theme, Local MCP) only in the Local Native runtime', () => {
    expect(visibleSectionIds(true)).toEqual(['appearance', 'performance', 'help', 'advanced']);
    expect(visibleSectionIds(false)).toEqual(['appearance', 'performance', 'help']);
  });

  it('routes the Diagnostics reveal and the e2e control selectors to their sections', () => {
    const cases = [
      [SETTINGS_DIAGNOSTICS_SELECTOR, 'help', ''],
      ['[data-testid="settings-theme-control"]', 'appearance', ''],
      ['[data-testid="settings-accent-group"]', 'appearance', ''],
      ['[data-testid="settings-locale-select"]', 'appearance', ''],
      ['[data-testid="memory-profile-low"]', 'performance', ''],
      ['[data-testid="settings-compile-limit"]', 'performance', ''],
      ['[data-testid="settings-upload-theme-css"]', 'advanced', ''],
      ['[data-testid="mcp-provider-claude"]', 'advanced', ''],
      ['[data-testid="settings-mcp-url-block"]', 'advanced', ''],
      ['[data-testid="settings-format-guide"]', 'help', ''],
      ['[data-testid="settings-check-updates"]', 'help', ''],
      ['[data-testid="settings-auto-check-updates"]', 'help', ''],
    ] as const;
    expect(verifyOptionsRevealSelectors(makeSections(true), values, [], '', cases)).toEqual([]);
    // Each surface that opens Settings on a control lands on the section that holds it.
    const focusSection = { diagnostics: 'help', memory: 'performance' } as const;
    const focusCases = Object.entries(SETTINGS_FOCUS_SELECTORS).map(
      ([focus, selector]) => [selector, focusSection[focus as keyof typeof focusSection], ''] as const,
    );
    expect(verifyOptionsRevealSelectors(makeSections(true), values, [], '', focusCases)).toEqual([]);
    // In the browser the native-only sections and switches are hidden, so their controls cannot be revealed.
    expect(
      findOwnerForSelector(makeSections(false), values, '[data-testid="settings-mcp-url-block"]'),
    ).toBeNull();
    expect(
      findOwnerForSelector(makeSections(false), values, '[data-testid="settings-auto-check-updates"]'),
    ).toBeNull();
  });

  it('warns under the compile limit only while it overrides the profile default', () => {
    const sections = makeSections(false);
    const limit = sections
      .flatMap((s) => s.items)
      .find((item) => !('kind' in item) && item.id === 'compileLimit');
    if (!limit || 'kind' in limit) throw new Error('compileLimit field missing');
    expect(limit.note?.(values)).toBeNull();
    expect(limit.note?.({ ...values, compileLimit: '5000' })).toMatchObject({
      tone: 'warn',
      testId: 'settings-compile-limit-warning',
    });
  });

  it('round-trips every compile limit choice through the stored override', () => {
    for (const choice of ['default', '3000', '5000', '0'] as SettingsCompileLimit[]) {
      expect(settingsCompileLimitChoice(settingsCompileLimitOverride(choice))).toBe(choice);
    }
  });
});
