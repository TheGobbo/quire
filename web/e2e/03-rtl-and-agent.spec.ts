import { expect, test } from '@playwright/test';
import { buildSampleEpub } from './fixtures';

const SAMPLE_EPUB = buildSampleEpub({ chapters: 2, paragraphsPerChapter: 10 });
const RTL_EPUB = buildSampleEpub({
  title: 'The Right-Bound Codex',
  rtl: true,
  chapters: 2,
  paragraphsPerChapter: 8,
});

interface AgentBridge {
  snapshot: () => Array<{
    ref: string;
    component: string;
    label?: string;
    value?: unknown;
    actions?: string[];
    offPage?: boolean;
    confirm?: string;
  }>;
  visibleSnapshot: () => Array<{
    ref: string;
    component: string;
    label?: string;
    offPage?: boolean;
  }>;
  query: (q: { within?: string; text?: string }) => Promise<unknown>;
  act: (input: {
    steps: Array<{ ref: string; action: string; args?: unknown[] }>;
  }) => Promise<{ ok: boolean; error?: string | { message: string; step?: number } }>;
  getCraftTelemetry: () => {
    runtime: string | null;
    compileState: string | null;
    pages: number | null;
    sheets: number | null;
    signatures: number | null;
    lastToast: string | null;
  };
  waitForCompile: (timeoutMs?: number) => Promise<{
    compileState: string | null;
    pages: number | null;
    sheets: number | null;
  }>;
}

test.describe('RTL Isolation & @ui-sdk/react/agent Bridge', () => {
  test('RTL book keeps LTR UI chrome isolated while laying out right-bound spreads', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-epub').setInputFiles({
      name: 'rtl-codex.epub',
      mimeType: 'application/epub+zip',
      buffer: RTL_EPUB,
    });
    await expect(page.getByTestId('project-title')).toHaveText('The Right-Bound Codex');

    const studio = page.locator('[data-quire-studio]');
    await expect(studio).toHaveAttribute('data-quire-page-direction', 'rtl');

    const docAttrs = await page.evaluate(() => ({
      lang: document.documentElement.lang,
      dir: document.documentElement.dir,
    }));
    expect(docAttrs).toEqual({ lang: 'en', dir: 'ltr' });

    await page.getByTestId('ribbon-compile-book').click();
    await expect(studio).toHaveAttribute('data-quire-compile-state', 'ready', { timeout: 40_000 });
    await expect(page.getByTestId('spread-toolbar')).toHaveAttribute(
      'data-quire-spread-left-page',
      '1',
    );
    await expect(page.getByTestId('spread-toolbar')).toHaveAttribute(
      'data-quire-spread-right-page',
      '',
    );
  });

  test('@ui-sdk/react/agent drives closed selects, batched Typeset act, Compile Book, unique dialog Close, and confirm gate', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-epub').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // 1. visibleSnapshot filters out offPage noise, and closed Select query returns all Trim presets.
    const check = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const full = api.snapshot();
      const visible = api.visibleSnapshot();
      const presets = (await api.query({ within: 'Trim preset' })) as Array<{
        items?: Array<{ value: string; label: string }>;
      }>;
      return {
        fullCount: full.length,
        visibleCount: visible.length,
        hasOffPageInVisible: visible.some((c) => c.offPage),
        presetValues: presets?.[0]?.items?.map((i) => i.value) ?? [],
      };
    });
    expect(check.visibleCount).toBeGreaterThan(10);
    expect(check.visibleCount).toBeLessThanOrEqual(check.fullCount);
    expect(check.hasOffPageInVisible).toBe(false);
    expect(check.presetValues).toContain('trade');

    // 2. Single batched act(): switch Trim preset, set Font size = 11, disable Hyphenate, press unique "Compile Book".
    const batched = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const actRes = await api.act({
        steps: [
          { ref: 'Trim preset', action: 'setValue', args: ['trade'] },
          { ref: 'Size (pt)', action: 'setValue', args: [11] },
          { ref: 'Hyphenate', action: 'setChecked', args: [false] },
          { ref: 'Compile Book', action: 'press' },
        ],
      });
      const telemetry = await api.waitForCompile(35_000);
      return { actRes, telemetry };
    });
    expect(batched.actRes.error).toBeUndefined();
    expect(batched.actRes.ok).toBe(true);
    expect(batched.telemetry.compileState).toBe('ready');
    expect(typeof batched.telemetry.pages).toBe('number');
    expect(batched.telemetry.pages!).toBeGreaterThanOrEqual(4);

    // 3. Unique dialog "Close" button works directly by plain label (no duplicate collision with Dismiss X).
    const dialogClose = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const opened = await api.act({ steps: [{ ref: 'Settings', action: 'press' }] });
      const closed = await api.act({ steps: [{ ref: 'Close', action: 'press' }] });
      return { opened, closed };
    });
    expect(dialogClose.opened.ok).toBe(true);
    expect(dialogClose.closed.error).toBeUndefined();
    expect(dialogClose.closed.ok).toBe(true);
    await expect(page.getByTestId('settings-dialog')).toBeHidden();

    // 4. Destructive Quit Local Quire button is blocked by data-agent-confirm in Native Mode.
    if (testInfo.project.name === 'local-native') {
      const quitAttempt = await page.evaluate(async () => {
        const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
        return api.act({ steps: [{ ref: 'Quit Local Quire', action: 'press' }] });
      });
      expect(quitAttempt.ok).toBe(false);
      const errMsg =
        typeof quitAttempt.error === 'string'
          ? quitAttempt.error
          : (quitAttempt.error?.message ?? '');
      expect(errMsg).toMatch(/person|confirm/i);
    }
  });
});
