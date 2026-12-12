import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { createTranslator } from '@/i18n';
import {
  verifyOptionsEnumSets,
  verifyOptionsFields,
  verifyOptionsRevealSelectors,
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
  mcpProvider: 'codex',
};

const VALUE_KEYS = new Set<string>(Object.keys(values));
const CUSTOM_FIELDS = new Set([
  'accent',
  'customThemeCss',
  'mcpActions',
  'mcpSnippet',
  'diagnosticsActions',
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
    renderRuntime: none,
    renderCustomTheme: none,
    renderMcpActions: none,
    renderMcpSnippet: none,
    renderDiagnosticsActions: none,
    renderDiagnosticsLog: none,
    renderVersion: none,
    renderUpdateResult: none,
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
    }
  });

  it('binds every non-custom field to a SettingsDialogValues key', () => {
    const violations = verifyOptionsFields(makeSections(true), (field) => {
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

  it('keeps Runtime as a row of Version and never as a section of its own', () => {
    const sections = makeSections(true);
    expect(sections.some((s) => s.id === 'runtime')).toBe(false);
    const owner = sections.find((s) =>
      s.items.some((item) => !('kind' in item) && item.id === 'runtime'),
    );
    expect(owner?.id).toBe('version');
  });

  it('shows the Custom theme and Local MCP sections only in the Local Native runtime', () => {
    expect(visibleSectionIds(true)).toEqual([
      'appearance',
      'language',
      'memory',
      'customTheme',
      'mcp',
      'diagnostics',
      'version',
    ]);
    expect(visibleSectionIds(false)).toEqual([
      'appearance',
      'language',
      'memory',
      'diagnostics',
      'version',
    ]);
  });

  it('routes the Diagnostics reveal and the e2e control selectors to their sections', () => {
    const cases = [
      [SETTINGS_DIAGNOSTICS_SELECTOR, 'diagnostics', ''],
      ['[data-testid="settings-theme-control"]', 'appearance', ''],
      ['[data-testid="settings-accent-group"]', 'appearance', ''],
      ['[data-testid="settings-locale-select"]', 'language', ''],
      ['[data-testid="memory-profile-low"]', 'memory', ''],
      ['[data-testid="settings-compile-limit"]', 'memory', ''],
      ['[data-testid="settings-upload-theme-css"]', 'customTheme', ''],
      ['[data-testid="mcp-provider-claude"]', 'mcp', ''],
      ['[data-testid="settings-mcp-url-block"]', 'mcp', ''],
      ['[data-testid="settings-check-updates"]', 'version', ''],
    ] as const;
    expect(verifyOptionsRevealSelectors(makeSections(true), values, [], '', cases)).toEqual([]);
    // Each surface that opens Settings on a section lands on the section of the same name.
    const focusCases = Object.entries(SETTINGS_FOCUS_SELECTORS).map(
      ([focus, selector]) => [selector, focus, ''] as const,
    );
    expect(verifyOptionsRevealSelectors(makeSections(true), values, [], '', focusCases)).toEqual([]);
    // In the browser the native-only sections are hidden, so their controls cannot be revealed.
    expect(
      findOwnerForSelector(makeSections(false), values, '[data-testid="settings-mcp-url-block"]'),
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
