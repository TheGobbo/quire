import type { ReactNode } from 'react';
import type { MemoryProfile } from '@/client/types';
import type { useI18n } from '@/i18n';
import type { ThemePreference } from '@/theme/ThemeProvider';
import type { SettingsFocus } from '@/state/store/types';
import type { OptionsSectionDef } from '@/ui';

type Translate = ReturnType<typeof useI18n>['t'];

export type SettingsMcpProvider = 'codex' | 'antigravity' | 'claude' | 'json';

/** Compile page limit choices; `default` defers to the memory profile's own limit. */
export type SettingsCompileLimit = 'default' | '3000' | '5000' | '0';

/** Studio Settings values shown in the property sheet. Every field maps to one setter. */
export interface SettingsDialogValues {
  theme: ThemePreference;
  locale: string;
  memoryProfile: MemoryProfile;
  compileLimit: SettingsCompileLimit;
  mcpProvider: SettingsMcpProvider;
}

export function settingsCompileLimitChoice(override: number | null): SettingsCompileLimit {
  if (override === null) return 'default';
  const choice = String(override);
  return choice === '3000' || choice === '5000' || choice === '0' ? choice : 'default';
}

export function settingsCompileLimitOverride(choice: SettingsCompileLimit): number | null {
  return choice === 'default' ? null : Number(choice);
}

/**
 * Inputs for the Studio Settings definitions. Controls that are not plain fields (accent swatches,
 * file and clipboard actions, code snippets, the problem log) come in as renderers.
 */
export interface SettingsDialogBuilderContext {
  t: Translate;
  locales: readonly { code: string; label: string }[];
  isNative: boolean;
  customThemeCssPresent: boolean;
  renderAccent: () => ReactNode;
  renderRuntime: () => ReactNode;
  renderCustomTheme: () => ReactNode;
  renderMcpActions: (values: SettingsDialogValues) => ReactNode;
  renderMcpSnippet: (values: SettingsDialogValues) => ReactNode;
  renderDiagnosticsActions: () => ReactNode;
  renderDiagnosticsLog: () => ReactNode;
  renderVersion: () => ReactNode;
  renderUpdateResult: () => ReactNode;
}

export type SettingsDialogSection = OptionsSectionDef<SettingsDialogValues>;

/** Opens the Diagnostics section when Settings is opened from an error toast's Details. */
export const SETTINGS_DIAGNOSTICS_SELECTOR = '[data-testid="settings-copy-report"]';

/** The control each `SettingsFocus` reveals when another surface opens Settings on it. */
export const SETTINGS_FOCUS_SELECTORS: Record<SettingsFocus, string> = {
  diagnostics: SETTINGS_DIAGNOSTICS_SELECTOR,
  memory: '[data-testid="settings-compile-limit"]',
};

/**
 * Studio Settings as an options dialog without a preview. A section whose one control is named
 * by its heading leaves the row label out. The Runtime badge is a row of Version, not a section.
 */
export function buildSettingsDialogSections(ctx: SettingsDialogBuilderContext): SettingsDialogSection[] {
  const { t, isNative } = ctx;
  return [
    {
      id: 'appearance',
      label: t('settings.appearance'),
      items: [
        {
          id: 'theme',
          ariaLabel: t('settings.appearance'),
          control: 'segment',
          testId: 'settings-theme-control',
          options: [
            { value: 'light', label: t('settings.themeLight') },
            { value: 'dark', label: t('settings.themeDark') },
            { value: 'system', label: t('settings.themeSystem') },
          ],
        },
        {
          id: 'accent',
          label: t('settings.accent'),
          control: 'custom',
          testId: 'settings-accent-group',
          render: ctx.renderAccent,
          note: () =>
            ctx.customThemeCssPresent
              ? {
                  text: t('settings.accentThemeOverrideHint'),
                  testId: 'settings-accent-theme-override-hint',
                }
              : null,
        },
      ],
    },
    {
      id: 'language',
      label: t('settings.language'),
      items: [
        {
          id: 'locale',
          ariaLabel: t('settings.language'),
          control: 'select',
          testId: 'settings-locale-select',
          options: ctx.locales.map((l) => ({ value: l.code, label: l.label })),
        },
      ],
    },
    {
      id: 'memory',
      label: t('settings.memoryTitle'),
      items: [
        {
          id: 'memoryProfile',
          ariaLabel: t('settings.memoryTitle'),
          control: 'segment',
          testId: 'settings-memory-profile',
          options: [
            {
              value: 'low_memory',
              label: t('settings.memoryLow'),
              title: t('settings.memoryLowHint'),
              testId: 'memory-profile-low',
            },
            {
              value: 'balanced',
              label: t('settings.memoryBalanced'),
              title: t('settings.memoryBalancedHint'),
              testId: 'memory-profile-balanced',
            },
            {
              value: 'fast',
              label: t('settings.memoryFast'),
              title: t('settings.memoryFastHint'),
              testId: 'memory-profile-fast',
            },
          ],
        },
        {
          id: 'compileLimit',
          label: t('settings.compileLimitTitle'),
          control: 'select',
          testId: 'settings-compile-limit',
          options: (v) => [
            {
              value: 'default',
              label:
                v.memoryProfile === 'low_memory'
                  ? t('settings.compileLimitDefaultLow')
                  : t('settings.compileLimitDefault'),
            },
            { value: '3000', label: t('settings.compileLimit3000') },
            { value: '5000', label: t('settings.compileLimit5000') },
            { value: '0', label: t('settings.compileLimitUnlimited') },
          ],
          note: (v) =>
            v.compileLimit === 'default'
              ? null
              : {
                  text: isNative
                    ? t('settings.compileLimitWarnNative')
                    : t('settings.compileLimitWarnWasm'),
                  tone: 'warn',
                  testId: 'settings-compile-limit-warning',
                },
        },
      ],
    },
    {
      id: 'customTheme',
      label: t('settings.customTheme'),
      testId: 'settings-custom-theme',
      show: () => isNative,
      items: [
        {
          id: 'customThemeCss',
          control: 'custom',
          wide: true,
          testId: 'settings-upload-theme-css',
          render: ctx.renderCustomTheme,
        },
      ],
    },
    {
      id: 'mcp',
      label: t('settings.mcpTitle'),
      testId: 'settings-mcp-section',
      show: () => isNative,
      items: [
        {
          id: 'mcpActions',
          control: 'custom',
          wide: true,
          testId: 'settings-copy-mcp-url',
          render: ({ values }) => ctx.renderMcpActions(values),
        },
        {
          id: 'mcpProvider',
          ariaLabel: t('settings.mcpProviderAria'),
          control: 'segment',
          testId: 'settings-mcp-provider',
          options: [
            { value: 'codex', label: t('settings.mcpProviderCodex'), testId: 'mcp-provider-codex' },
            {
              value: 'antigravity',
              label: t('settings.mcpProviderAntigravity'),
              testId: 'mcp-provider-antigravity',
            },
            { value: 'claude', label: t('settings.mcpProviderClaude'), testId: 'mcp-provider-claude' },
            { value: 'json', label: t('settings.mcpProviderJson'), testId: 'mcp-provider-json' },
          ],
        },
        {
          id: 'mcpSnippet',
          control: 'custom',
          wide: true,
          testId: 'settings-mcp-url-block',
          render: ({ values }) => ctx.renderMcpSnippet(values),
        },
      ],
    },
    {
      id: 'diagnostics',
      label: t('settings.diagnostics'),
      testId: 'settings-diagnostics',
      items: [
        {
          id: 'diagnosticsActions',
          control: 'custom',
          wide: true,
          testId: 'settings-copy-report',
          render: ctx.renderDiagnosticsActions,
        },
      ],
      after: ctx.renderDiagnosticsLog,
    },
    {
      id: 'version',
      label: t('settings.versionTitle'),
      items: [
        {
          id: 'runtime',
          label: t('settings.runtime'),
          control: 'custom',
          render: ctx.renderRuntime,
          note: () =>
            isNative
              ? null
              : { text: t('settings.browserDisclaimer'), tone: 'warn', testId: 'settings-browser-disclaimer' },
        },
        {
          id: 'version',
          control: 'custom',
          wide: true,
          testId: 'settings-check-updates',
          render: ctx.renderVersion,
        },
      ],
      after: ctx.renderUpdateResult,
    },
  ];
}
