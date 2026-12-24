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
  autoCheckUpdates: boolean;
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
  openFormatGuide: () => void;
  renderRuntime: () => ReactNode;
  renderCustomTheme: () => ReactNode;
  renderMcpActions: (values: SettingsDialogValues) => ReactNode;
  renderMcpSnippet: (values: SettingsDialogValues) => ReactNode;
  renderDiagnostics: () => ReactNode;
  /** The installed version, Check for Updates, and the result of the last check. */
  renderVersion: () => ReactNode;
}

export type SettingsDialogSection = OptionsSectionDef<SettingsDialogValues>;

/** Opens Help on the diagnostics report when Settings is opened from an error toast's Details. */
export const SETTINGS_DIAGNOSTICS_SELECTOR = '[data-testid="settings-copy-report"]';

/** The control each `SettingsFocus` reveals when another surface opens Settings on it. */
export const SETTINGS_FOCUS_SELECTORS: Record<SettingsFocus, string> = {
  diagnostics: SETTINGS_DIAGNOSTICS_SELECTOR,
  memory: '[data-testid="settings-compile-limit"]',
};

/**
 * Studio Settings as an options dialog without a preview, in a few large sections: how the
 * Studio looks, how hard the engine works, help (runtime, version, diagnostics), and the
 * Local Native tools for tinkerers. Every row carries its own label, distinct from its section.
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
          label: t('settings.theme'),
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
        {
          id: 'locale',
          label: t('settings.language'),
          control: 'select',
          testId: 'settings-locale-select',
          options: ctx.locales.map((l) => ({ value: l.code, label: l.label })),
        },
      ],
    },
    {
      id: 'performance',
      label: t('settings.performance'),
      items: [
        {
          id: 'memoryProfile',
          label: t('settings.memory'),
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
          title: t('settings.compileLimitTip'),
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
      id: 'help',
      label: t('settings.help'),
      testId: 'settings-diagnostics',
      items: [
        {
          id: 'formatGuide',
          label: t('canvas.formatGuideTitle'),
          control: 'button',
          buttonLabel: t('canvas.formatGuideToggle'),
          testId: 'settings-format-guide',
          onAction: ctx.openFormatGuide,
        },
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
          label: t('settings.versionTitle'),
          control: 'custom',
          testId: 'settings-check-updates',
          render: ctx.renderVersion,
        },
        ...(isNative
          ? [
              {
                id: 'autoCheckUpdates' as const,
                label: t('settings.autoCheckUpdates'),
                title: t('settings.autoCheckUpdatesTip'),
                control: 'switch' as const,
                testId: 'settings-auto-check-updates',
              },
            ]
          : []),
        {
          id: 'diagnostics',
          label: t('settings.diagnostics'),
          control: 'custom',
          testId: 'settings-copy-report',
          render: ctx.renderDiagnostics,
        },
      ],
    },
    {
      id: 'advanced',
      label: t('settings.advanced'),
      show: () => isNative,
      items: [
        {
          id: 'customThemeCss',
          label: t('settings.customTheme'),
          control: 'custom',
          testId: 'settings-upload-theme-css',
          render: ctx.renderCustomTheme,
        },
        {
          kind: 'group',
          id: 'mcp',
          label: t('settings.mcpTitle'),
          testId: 'settings-mcp-section',
          fields: [
            {
              id: 'mcpProvider',
              label: t('settings.mcpClient'),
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
            {
              id: 'mcpActions',
              control: 'custom',
              wide: true,
              testId: 'settings-copy-mcp-url',
              render: ({ values }) => ctx.renderMcpActions(values),
            },
          ],
        },
      ],
    },
  ];
}
