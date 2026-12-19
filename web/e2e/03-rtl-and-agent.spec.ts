import { expect, test } from './test';
import { buildSampleEpub, buildSamplePng } from './fixtures';
import { openOptionsSection } from './helpers';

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
  query: (q: { within?: string; text?: string; closed?: boolean }) => Promise<unknown>;
  act: (input: {
    steps: Array<{ ref: string; action: string; args?: unknown[] }>;
  }) => Promise<{ ok: boolean; error?: string | { message: string; step?: number } }>;
  getCraftTelemetry: () => {
    runtime: string | null;
    compileState: string | null;
    volumeId: number | null;
    pages: number | null;
    sheets: number | null;
    signatures: number | null;
    lastToast: string | null;
    hasUnsavedChanges: boolean;
    textDraftCount: number;
    activeSpreadPage: number | null;
    textScrollTop: number | null;
  };
  waitForCompile: (timeoutMs?: number) => Promise<{
    compileState: string | null;
    pages: number | null;
    sheets: number | null;
  }>;
  subscribe: (
    listener: (change: { label?: string; key: string; value: unknown; source: string }) => void,
  ) => () => void;
  auditLayout: () => {
    viewport: { width: number; height: number };
    theme: string | null;
    locale: string | null;
    runtime: string | null;
    agentControls: { total: number; visible: number; unlabelledInteractive: number };
    clippedControls: Array<{ testId: string | null; reason: string }>;
    horizontalOverflows: Array<{ testId: string | null }>;
    openDialogs: Array<{
      testId: string | null;
      kind: string;
      scrollable: boolean;
      footerVisible: boolean | null;
    }>;
    belowFoldControls: Array<{
      testId: string | null;
      container: string | null;
      hiddenPx: number;
      containerScrollable: boolean;
    }>;
    contrastIssues: Array<{ testId: string | null; count: number }>;
    disabledParityIssues: Array<{ testId: string | null }>;
    overlayOverlaps: Array<{ overlay: string | null; dialog: string | null; target: string }>;
    overlappingControls: Array<{
      a: { testId: string | null };
      b: { testId: string | null };
      area: string;
    }>;
    occludedControls: Array<{ testId: string | null; coveredBy: { testId: string | null } }>;
    runtimeErrors: string[];
  };
  clearRuntimeErrors: () => void;
}


test.describe('RTL Isolation & @ui-sdk/react/agent Bridge', () => {
  test('RTL book keeps LTR UI chrome isolated while laying out right-bound spreads', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-file').setInputFiles({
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

    // The book's own direction is its default: a reset of Paper & Fit binds it right again.
    await page.getByTestId('ribbon-tab-typeset').click();
    await page.getByTestId('ribbon-page-paper').click();
    await openOptionsSection(page, 'paper', 'page-paper-dialog');
    const reset = page.getByTestId('page-paper-reset');
    const mismatch = page.getByTestId('direction-mismatch-note');
    await expect(reset).toBeDisabled();
    await expect(mismatch).toHaveCount(0);
    await page.getByTestId('select-page-direction').click();
    await page.getByRole('option', { name: /Left-bound/ }).click();
    await expect(studio).toHaveAttribute('data-quire-page-direction', 'ltr');
    // The core reports right-to-left text on left-bound pages from the settings, before any compile.
    await expect(studio).not.toHaveAttribute('data-quire-compile-state', 'ready');
    await expect(mismatch).toBeVisible();
    await reset.click();
    await expect(studio).toHaveAttribute('data-quire-page-direction', 'rtl');
    await expect(reset).toBeDisabled();
    await expect(mismatch).toHaveCount(0);
    await page.getByTestId('page-paper-close').click();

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

  test('@ui-sdk/react/agent drives a closed select in a dialog, batched Typeset act, Typeset Full Book, unique dialog Close, and confirm gate', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();

    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    // 1. visibleSnapshot filters out offPage noise.
    const check = await page.evaluate(() => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const full = api.snapshot();
      const visible = api.visibleSnapshot();
      return {
        fullCount: full.length,
        visibleCount: visible.length,
        hasOffPageInVisible: visible.some((c) => c.offPage),
      };
    });
    expect(check.visibleCount).toBeGreaterThan(10);
    expect(check.visibleCount).toBeLessThanOrEqual(check.fullCount);
    expect(check.hasOffPageInVisible).toBe(false);

    // 2. A closed select in a dialog lists all its items to a query, and act() picks one: the page
    // size in Page & Paper.
    await page.getByTestId('ribbon-page-paper').click();
    await expect(page.getByTestId('page-paper-dialog')).toBeVisible();
    const pageSize = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const presets = (await api.query({ within: 'Page size' })) as Array<{
        items?: Array<{ value: string; label: string }>;
      }>;
      const picked = await api.act({
        steps: [
          { ref: 'Page size', action: 'setValue', args: ['trade'] },
          { ref: 'Close', action: 'press' },
        ],
      });
      return { presetValues: presets?.[0]?.items?.map((i) => i.value) ?? [], picked };
    });
    expect(pageSize.presetValues).toContain('trade');
    expect(pageSize.picked.error).toBeUndefined();
    expect(pageSize.picked.ok).toBe(true);
    await expect(page.getByTestId('page-paper-dialog')).toBeHidden();
    await page.getByTestId('ribbon-page-paper').click();
    await expect(page.getByTestId('select-trim-preset-dialog')).toContainText('Trade');
    await page.keyboard.press('Escape');
    await expect(page.getByTestId('page-paper-dialog')).toBeHidden();

    // 3. Single batched act() on the ribbon: set Font size = 11, disable Hyphenate, press unique
    // "Typeset Full Book".
    const batched = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const actRes = await api.act({
        steps: [
          { ref: 'Size (pt)', action: 'setValue', args: [11] },
          { ref: 'Hyphenate', action: 'setChecked', args: [false] },
          { ref: 'Typeset Full Book', action: 'press' },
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

    // 4. Unique dialog "Close" button works directly by plain label (no duplicate collision with Dismiss X).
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

    // 5. Destructive Quit Local Quire button is blocked by data-agent-confirm in Native Mode.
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

  test('subscribe reports agent changes until it is released', async ({ page }) => {
    await page.goto('/studio');
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();

    const changes = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const seen: Array<{ label?: string; key: string; value: unknown; source: string }> = [];
      const release = api.subscribe((change) => seen.push(change));
      await api.act({ steps: [{ ref: 'Size (pt)', action: 'setValue', args: [12] }] });
      release();
      await api.act({ steps: [{ ref: 'Size (pt)', action: 'setValue', args: [13] }] });
      return seen.filter((c) => c.label === 'Size (pt)');
    });
    expect(changes).toEqual([expect.objectContaining({ key: 'value', value: 12, source: 'agent' })]);
  });

  test('auditLayout reports the runtime, the open dialog, and no page overflow at 1366', async ({
    page,
  }, testInfo) => {
    await page.goto('/studio');
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await page.setViewportSize({ width: 1366, height: 768 });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();

    const audit = await page.evaluate(() =>
      (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.auditLayout(),
    );
    await testInfo.attach('audit-layout.json', {
      body: JSON.stringify(audit, null, 2),
      contentType: 'application/json',
    });

    expect(audit.viewport.width).toBe(1366);
    expect(audit.locale).toBe('en');
    expect(['light', 'dark']).toContain(audit.theme);
    expect(audit.runtime).toBe(
      testInfo.project.name === 'local-native' ? 'local_native' : 'browser_wasm',
    );
    expect(audit.agentControls.visible).toBeGreaterThan(10);
    expect(audit.agentControls.total).toBeGreaterThanOrEqual(audit.agentControls.visible);
    expect(audit.openDialogs).toEqual([
      expect.objectContaining({ testId: 'settings-dialog', kind: 'modal', footerVisible: true }),
    ]);
    expect(audit.horizontalOverflows.map((o) => o.testId)).not.toContain('document');
    expect(audit.occludedControls).toEqual([]);
    expect(audit.runtimeErrors).toEqual([]);

    // Faint text in the dialog, a disabled button styled as enabled, a button cut by the window
    // edge, and a dialog button under another layer must all be reported. Faint text behind the
    // modal must not be.
    const planted = await page.evaluate(() => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const bar = document.querySelector<HTMLElement>('[data-testid="status-bar"]')!;
      const dialogBody = document.querySelector<HTMLElement>(
        '[data-testid="settings-dialog"] [data-q-dialog-body]',
      )!;
      const faintText = (testId: string) => {
        const span = document.createElement('span');
        span.dataset.testid = testId;
        span.textContent = 'faint';
        span.style.cssText = 'color: rgb(250, 250, 250); background: rgb(255, 255, 255);';
        return span;
      };
      const behind = faintText('qa-faint-behind');
      bar.append(behind);
      dialogBody.append(faintText('qa-faint-text'), faintText('qa-faint-text'));
      const ghost = document.createElement('button');
      ghost.dataset.testid = 'qa-ghost-button';
      ghost.textContent = 'ghost';
      ghost.disabled = true;
      ghost.style.cursor = 'pointer';
      const edge = document.createElement('button');
      edge.dataset.testid = 'qa-edge-button';
      edge.textContent = 'edge';
      edge.style.cssText = 'position: fixed; top: 0; right: -20px; width: 80px;';
      bar.append(ghost, edge);
      const buried = document.createElement('button');
      buried.dataset.testid = 'qa-buried-button';
      buried.textContent = 'buried';
      dialogBody.prepend(buried);
      const box = buried.getBoundingClientRect();
      const lid = document.createElement('div');
      lid.dataset.testid = 'qa-lid';
      // The dialog is in the top layer, so the lid joins it as a later popover to sit above.
      lid.popover = 'manual';
      lid.style.cssText = `inset: auto; margin: 0; padding: 0; border: 0; top: ${box.top}px; left: ${box.left}px; width: ${box.width}px; height: ${box.height}px;`;
      document.body.append(lid);
      lid.showPopover();
      const report = api.auditLayout();
      behind.remove();
      dialogBody.querySelectorAll('[data-testid="qa-faint-text"]').forEach((el) => el.remove());
      ghost.remove();
      edge.remove();
      buried.remove();
      lid.remove();
      return {
        clipped: report.clippedControls.map((i) => `${i.testId}:${i.reason}`),
        contrast: report.contrastIssues.map((i) => `${i.testId}:${i.count}`),
        disabled: report.disabledParityIssues.map((i) => i.testId),
        occluded: report.occludedControls.map((i) => `${i.testId}:${i.coveredBy.testId}`),
      };
    });
    expect(planted.contrast).toContain('qa-faint-text:2');
    expect(planted.contrast.filter((c) => c.startsWith('qa-faint-behind'))).toEqual([]);
    expect(planted.disabled).toContain('qa-ghost-button');
    expect(planted.clipped).toContain('qa-edge-button:viewport');
    expect(planted.occluded).toContain('qa-buried-button:qa-lid');
  });

  test('auditLayout respects a top-layer popover boundary and still detects clipped or covered contents', async ({
    page,
  }) => {
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const result = await page.evaluate(() => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const outer = document.createElement('div');
      outer.dataset.testid = 'qa-outer';
      outer.dataset.qSlot = 'dialog';
      outer.style.cssText = 'position: fixed; inset: 0 auto auto 0; width: 40px; height: 40px; transform: translateZ(0); overflow: clip;';
      const panel = document.createElement('div');
      panel.dataset.testid = 'qa-panel';
      panel.style.cssText = 'position: fixed; inset: 80px auto auto 80px; margin: 0; overflow: clip;';
      const button = document.createElement('button');
      button.dataset.testid = 'qa-action';
      button.textContent = 'Action';
      panel.append(button);
      outer.append(panel);
      document.body.append(outer);
      const measure = () => {
        const rect = button.getBoundingClientRect();
        const x = rect.left + rect.width / 2;
        const y = rect.top + rect.height / 2;
        const inView = x >= 0 && x < innerWidth && y >= 0 && y < innerHeight;
        const report = api.auditLayout();
        const issue = report.occludedControls.find((c) => c.testId === 'qa-action');
        const fold = report.belowFoldControls.find((c) => c.testId === 'qa-action');
        return {
          reachable: inView && button.contains(document.elementFromPoint(x, y)),
          coveredBy: issue?.coveredBy.testId ?? null,
          below: fold ? fold.container ?? 'viewport' : null,
        };
      };
      const ordinary = measure();
      panel.popover = 'manual';
      panel.showPopover();
      const elevated = measure();
      button.style.cssText = 'position: relative; left: 100%; top: 100px;';
      const clipped = measure();
      const scrolling = ['clip', 'hidden', 'auto', 'scroll'].map((overflow) => {
        panel.style.overflowY = overflow;
        const fold = api.auditLayout().belowFoldControls.find((c) => c.testId === 'qa-action');
        panel.scrollTop = panel.scrollHeight;
        const byScript = panel.scrollTop > 0;
        panel.scrollTop = 0;
        return [overflow, fold?.containerScrollable, byScript];
      });
      panel.style.overflowY = 'clip';
      button.removeAttribute('style');
      panel.style.top = '100vh';
      const offscreen = measure();
      panel.style.top = '80px';
      const lid = document.createElement('div');
      lid.dataset.testid = 'qa-cover';
      lid.popover = 'manual';
      lid.style.cssText = 'inset: 0; width: 100%; height: 100%;';
      document.body.append(lid);
      lid.showPopover();
      const covered = measure();
      lid.remove();
      outer.remove();
      return { ordinary, elevated, clipped, scrolling, offscreen, covered };
    });
    expect(result).toEqual({
      ordinary: { reachable: false, coveredBy: 'qa-outer', below: 'qa-outer' },
      elevated: { reachable: true, coveredBy: null, below: null },
      clipped: { reachable: false, coveredBy: 'qa-panel', below: 'qa-panel' },
      scrolling: [
        ['clip', false, false],
        ['hidden', false, true],
        ['auto', true, true],
        ['scroll', true, true],
      ],
      offscreen: { reachable: false, coveredBy: null, below: 'viewport' },
      covered: { reachable: false, coveredBy: 'qa-cover', below: null },
    });
  });

  test('auditLayout reports overlapping bar controls, controls below a dialog fold, and overlays over watched previews', async ({
    page,
  }) => {
    await page.goto('/studio');
    await page.setViewportSize({ width: 1366, height: 768 });
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();

    const planted = await page.evaluate(() => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const settings = document.querySelector<HTMLElement>('[data-testid="btn-settings"]')!.getBoundingClientRect();
      const overlap = document.createElement('button');
      overlap.dataset.testid = 'qa-overlap-button';
      overlap.textContent = 'overlap';
      overlap.disabled = true;
      overlap.style.cssText = `position: fixed; top: ${settings.top}px; left: ${settings.left}px; width: ${settings.width}px; height: ${settings.height}px;`;
      document.querySelector('[data-testid="top-bar"]')!.append(overlap);

      const dialogBody = document.querySelector<HTMLElement>(
        '[data-testid="settings-dialog"] [data-q-slot="options-scroll"]',
      )!;
      const watch = document.createElement('div');
      watch.dataset.testid = 'qa-watch';
      watch.dataset.agentWatch = '';
      watch.style.cssText = 'flex: none; height: 40px;';
      const spacer = document.createElement('div');
      spacer.style.cssText = 'flex: none; height: 2000px;';
      const deep = document.createElement('button');
      deep.dataset.testid = 'qa-deep-button';
      deep.textContent = 'deep';
      dialogBody.prepend(watch);
      dialogBody.append(spacer, deep);

      // An overlay with no test id of its own reports its nearest marked ancestor.
      const box = watch.getBoundingClientRect();
      const host = document.createElement('div');
      host.dataset.testid = 'qa-overlay-host';
      const overlay = document.createElement('div');
      overlay.dataset.qPersistentOverlay = '';
      overlay.style.cssText = `position: fixed; top: ${box.top}px; left: ${box.left}px; width: ${box.width}px; height: ${box.height}px;`;
      host.append(overlay);
      document.body.append(host);

      // A sheet can come after the active dialog in the DOM and retain its preview while inert.
      const sheet = document.createElement('div');
      sheet.dataset.qSlot = 'dialog';
      sheet.dataset.testid = 'qa-background';
      sheet.inert = true;
      sheet.style.cssText = overlay.style.cssText;
      sheet.style.overflow = 'clip';
      const preview = document.createElement('div');
      preview.dataset.agentWatch = '';
      preview.style.height = '100%';
      const behind = document.createElement('button');
      behind.dataset.testid = 'qa-behind';
      behind.textContent = 'behind';
      sheet.append(preview, behind);
      document.body.append(sheet);

      const report = api.auditLayout();
      for (const el of [overlap, watch, spacer, deep, host, sheet]) el.remove();
      return {
        overlapping: report.overlappingControls
          .filter((o) => [o.a.testId, o.b.testId].includes('qa-overlap-button'))
          .map((o) => `${o.area}:${o.a.testId}:${o.b.testId}`),
        belowFold: report.belowFoldControls.find((c) => c.testId === 'qa-deep-button'),
        behind: report.belowFoldControls.some((c) => c.testId === 'qa-behind'),
        overlays: report.overlayOverlaps,
      };
    });
    expect(planted.overlapping).toEqual([
      expect.stringMatching(/^top-bar:(btn-settings:qa-overlap-button|qa-overlap-button:btn-settings)$/),
    ]);
    expect(planted.belowFold).toEqual(
      expect.objectContaining({ containerScrollable: true, hiddenPx: expect.any(Number) }),
    );
    expect(planted.belowFold!.hiddenPx).toBeGreaterThan(1000);
    expect(planted.behind).toBe(false);
    expect(planted.overlays).toContainEqual({
      overlay: 'qa-overlay-host',
      dialog: 'settings-dialog',
      target: 'watch',
    });
    expect(planted.overlays.some((o) => o.dialog === 'qa-background')).toBe(false);
  });

  test('auditLayout separates resting numeric values and wrapping prose from scrollable text', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.goto('/studio');
    await id('input-import-file').setInputFiles({
      name: 'layout.epub', mimeType: 'application/epub+zip', buffer: SAMPLE_EPUB,
    });
    await id('ribbon-tab-typeset').click();
    const field = id('input-font-size');
    await expect(field).toBeEnabled();
    await page.evaluate(() => document.fonts.ready);
    const clipped = () => field.evaluate(el =>
      (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.auditLayout().clippedControls
        .some(item => item.testId === el.dataset.testid && item.reason === 'content'),
    );
    expect(await clipped()).toBe(false);
    await field.focus();
    await field.evaluate(el => { el.style.cssText += ';min-width:0;max-width:1ch'; });
    expect(await field.evaluate(el => el.scrollWidth > el.clientWidth)).toBe(true);
    expect(await clipped()).toBe(false);
    await field.press('Tab');
    expect(await clipped()).toBe(true);

    await id('btn-settings').click();
    const dialog = id('settings-dialog');
    await expect(dialog).toBeVisible();
    await expect.poll(clipped).toBe(false);
    const cases = await dialog.locator('[data-q-dialog-body]').evaluate(body => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const copy = document.createElement('p');
      copy.dataset.testid = 'qa-prose';
      copy.textContent = 'W'.repeat(30);
      body.prepend(copy);
      const reported = (style: string) => {
        copy.style.cssText = 'width:12ch;overflow-wrap:normal;word-break:normal;' + style;
        return api.auditLayout().horizontalOverflows.some(item => item.testId === copy.dataset.testid);
      };
      const result = {
        spills: reported(''),
        wraps: reported('overflow-wrap:anywhere'),
        scrolls: reported('overflow:auto'),
        ellipsis: reported('overflow:hidden;white-space:nowrap;text-overflow:ellipsis'),
        offscreen: reported('transform:translateY(200vh)'),
      };
      copy.remove();
      return result;
    });
    expect(cases).toEqual({ spills: true, wraps: false, scrolls: false, ellipsis: false, offscreen: false });
  });

  test('auditLayout distinguishes framed artwork from lost control content', async ({ page }) => {
    const id = (name: string) => page.getByTestId(name);
    await page.goto('/studio');
    await id('input-import-file').setInputFiles({
      name: 'landscape.epub',
      mimeType: 'application/epub+zip',
      buffer: buildSampleEpub({ illustration: buildSamplePng(480, 120) }),
    });
    await id('ribbon-tab-edit').click();
    await id('ribbon-open-images').click();
    await id('image-placement-control').getByRole('radio', { name: 'Plate' }).click();
    await id('image-plate-fit-control').getByRole('radio', { name: 'Fill page' }).click();
    await id('image-tab-image').click();
    const button = id('image-page-inset');
    await expect(button.locator('img')).toBeVisible();
    const result = await button.evaluate((el) => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      const img = el.querySelector('img')!;
      const frame = img.parentElement!;
      const cut = () => api.auditLayout().clippedControls.some((c) => c.testId === el.dataset.testid);
      const overflows = frame.scrollWidth > frame.clientWidth;
      const crop = cut();
      frame.removeAttribute('data-q-image-crop');
      const unmarked = cut();
      frame.dataset.qImageCrop = '';
      img.alt = 'Cover title';
      const meaningful = cut();
      img.alt = '';
      img.tabIndex = 0;
      const focusable = cut();
      img.removeAttribute('tabindex');
      const label = document.createTextNode('Page');
      frame.append(label);
      const text = cut();
      label.remove();
      const left = img.style.left;
      img.style.left = '400%';
      const displaced = cut();
      img.style.left = left;
      el.style.width = '10px';
      const parent = cut();
      return { overflows, crop, unmarked, meaningful, focusable, text, displaced, parent };
    });
    expect(result).toEqual({
      overflows: true, crop: false, unmarked: true, meaningful: true, focusable: true,
      text: true, displaced: true, parent: true,
    });
  });

  test('query({ closed: true }) refuses while a modal is open and leaves it open', async ({ page }) => {
    await page.goto('/studio');
    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    await page.getByTestId('btn-settings').click();
    await expect(page.getByTestId('settings-dialog')).toBeVisible();

    const message = await page.evaluate(async () => {
      const api = (window as unknown as { __quireAgent: AgentBridge }).__quireAgent;
      try {
        await api.query({ closed: true });
        return null;
      } catch (error) {
        return (error as Error).message;
      }
    });
    expect(message).toMatch(/modal dialog is open/);
    await expect(page.getByTestId('settings-dialog')).toBeVisible();
  });

  test('getCraftTelemetry reports volume, drafts, spread page, and Text view scroll', async ({ page }) => {
    const telemetry = () =>
      page.evaluate(() =>
        (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.getCraftTelemetry(),
      );
    await page.goto('/studio');
    await page.setViewportSize({ width: 1024, height: 700 });
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    expect(await telemetry()).toEqual(
      expect.objectContaining({
        volumeId: null,
        hasUnsavedChanges: false,
        textDraftCount: 0,
        activeSpreadPage: null,
        textScrollTop: null,
      }),
    );

    await page.getByTestId('input-import-file').setInputFiles({
      name: 'agent-book.epub',
      mimeType: 'application/epub+zip',
      buffer: SAMPLE_EPUB,
    });
    await expect(page.getByTestId('preview-svg-page-1')).toBeVisible();
    expect((await telemetry()).volumeId).toEqual(expect.any(Number));

    await page.getByTestId('ribbon-compile-book').click();
    await expect(page.getByTestId('spread-toolbar')).toBeVisible({ timeout: 40_000 });
    await expect.poll(async () => (await telemetry()).activeSpreadPage).toBe(1);

    await page.getByTestId('view-mode-edit').click();
    await expect(page.getByTestId('text-edit-view')).toBeVisible();
    // The shell keeps its header fixed; the manuscript stage inside it is the scroller.
    const scrolled = await page.getByTestId('text-edit-scroll').evaluate((el) => {
      el.scrollTop = 150;
      return Math.round(el.scrollTop);
    });
    expect(scrolled).toBeGreaterThan(0);
    expect((await telemetry()).textScrollTop).toBe(scrolled);

    await page.locator('[data-testid^="block-prose-"]').first().click();
    await page.locator('[data-testid^="block-editor-"]').first().fill('A drafted paragraph.');
    await expect.poll(async () => (await telemetry()).textDraftCount).toBe(1);
    expect((await telemetry()).hasUnsavedChanges).toBe(true);
  });

  test('auditLayout records uncaught errors and rejections until cleared', async ({
    page,
    runtimeErrors,
  }) => {
    runtimeErrors.allow(/qa-probe/);
    await page.goto('/studio');
    await expect(page.getByTestId('welcome-dropzone')).toBeVisible();
    const readErrors = () =>
      page.evaluate(
        () => (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.auditLayout().runtimeErrors,
      );

    await page.evaluate(() => {
      window.setTimeout(() => {
        throw new Error('qa-probe error');
      });
      void Promise.reject(new Error('qa-probe rejection'));
    });
    await expect
      .poll(readErrors)
      .toEqual(
        expect.arrayContaining([
          expect.stringContaining('qa-probe error'),
          expect.stringContaining('qa-probe rejection'),
        ]),
      );

    await page.evaluate(() =>
      (window as unknown as { __quireAgent: AgentBridge }).__quireAgent.clearRuntimeErrors(),
    );
    expect(await readErrors()).toEqual([]);
  });
});
