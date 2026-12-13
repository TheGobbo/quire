import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createElement, type ReactElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it, vi } from 'vitest';
import { LeftPane } from '@/components/LeftPane';
import { CanvasViewSwitch, TopBarEnd, TopBarStart } from '@/components/TopBar';
import { StatusBar } from '@/features/panels/StatusBar';
import { ImpositionTab } from '@/features/ribbon/ImpositionTab';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';

const SRC_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function readSource(relPath: string): string {
  return readFileSync(resolve(SRC_DIR, relPath), 'utf8');
}

function renderWithStore(
  store: ReturnType<typeof createStudioStore>['store'],
  node: ReactElement,
): string {
  // React renderToStaticMarkup reads Zustand's getInitialState() snapshot; point it at live state.
  const liveStore = { ...store, getInitialState: store.getState };
  return renderToStaticMarkup(
    createElement(I18nProvider, {
      initialLocale: 'en',
      children: createElement(ThemeProvider, {
        children: createElement(StudioStoreContext.Provider, { value: liveStore }, node),
      }),
    }),
  );
}

function extractElement(html: string, testId: string): string {
  const escaped = testId.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const openRe = new RegExp(`<([a-z0-9-]+)\\b[^>]*data-testid="${escaped}"[^>]*>`, 'i');
  const match = openRe.exec(html);
  if (!match) return '';
  const tag = match[1];
  const start = match.index;
  const tagRe = new RegExp(`<(/?)(${tag})\\b[^>]*>`, 'gi');
  tagRe.lastIndex = start;
  let depth = 0;
  for (let m = tagRe.exec(html); m; m = tagRe.exec(html)) {
    const closing = m[1] === '/';
    const selfClosing = m[0].endsWith('/>');
    if (closing) depth -= 1;
    else if (!selfClosing) depth += 1;
    if (depth === 0) return html.slice(start, m.index + m[0].length);
  }
  return match[0];
}

describe('workspace shell visual refresh invariants', () => {
  it('syncs left-pane toggle aria-pressed with actual visibility, drops Ctrl+K keycap, and renders StatusBar plain state word', async () => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();

    const shellNode = () =>
      createElement(
        'div',
        null,
        createElement(
          'header',
          { 'data-testid': 'top-bar' },
          createElement(TopBarStart),
          createElement(CanvasViewSwitch),
          createElement(TopBarEnd),
        ),
        createElement(StatusBar),
      );

    // Without a book, the pane is hidden and the toggle is disabled + not pressed.
    const emptyHtml = renderWithStore(store, shellNode());
    const emptyToggle = extractElement(emptyHtml, 'toggle-left-pane');
    expect(emptyToggle).toContain('aria-pressed="false"');
    expect(emptyToggle).toContain('aria-disabled="true"');

    // Command palette button is icon-only; shortcut lives in its hover tip.
    const searchBtn = extractElement(emptyHtml, 'btn-command-palette');
    expect(searchBtn.replace(/<[^>]*>/g, '').trim()).toBe('');
    expect(searchBtn).toContain('data-q-tip="Find any setting or tool (Ctrl+K)"');

    // Import a book so pane, view switch, and status readouts become active.
    await store.getState().importManuscript(makeFile('shell.epub', [0x50, 0x4b, 0x03, 0x04]));

    const openHtml = renderWithStore(store, shellNode());
    expect(extractElement(openHtml, 'toggle-left-pane')).toContain('aria-pressed="true"');

    store.getState().setLeftPaneOpen(false);
    const closedHtml = renderWithStore(store, shellNode());
    expect(extractElement(closedHtml, 'toggle-left-pane')).toContain('aria-pressed="false"');

    store.getState().setLeftPaneOpen(true);
    const reopenedHtml = renderWithStore(store, shellNode());
    expect(extractElement(reopenedHtml, 'toggle-left-pane')).toContain('aria-pressed="true"');

    // View switch keeps Sheets label and Layers SVG icon.
    const sheetsSeg = extractElement(reopenedHtml, 'view-mode-imposed');
    expect(sheetsSeg).toContain('Sheets');
    expect(sheetsSeg).toContain('<svg');

    // StatusBar compile state renders as a plain strong <span>, not a QBadge pill.
    const stateWord = extractElement(reopenedHtml, 'status-compile-badge');
    expect(stateWord).toMatch(/^<span\b/);
    expect(stateWord).toContain('data-tone=');
    expect(stateWord).not.toContain('data-q-slot=');

    // Craft Inspector button carries an SVG glyph and accessible name.
    const inspectorBtn = extractElement(reopenedHtml, 'status-inspector-toggle');
    expect(inspectorBtn).toContain('<svg');
    expect(inspectorBtn).toContain('aria-label="Craft Inspector"');

    // Signatures Map on the Impose ribbon wears the Sheets view's glyph: both show the same pages.
    const imposeHtml = renderWithStore(store, createElement(ImpositionTab));
    const sigMapBtn = extractElement(imposeHtml, 'ribbon-signatures-map');
    expect(sigMapBtn).toContain('Signatures Map');
    expect(sigMapBtn).toContain('<svg');
    expect(sigMapBtn).toContain('aria-hidden="true"');

    handle.dispose();
  });

  it('keeps LeftPane print-inclusion checkbox name fixed across checked and unchecked states', async () => {
    const client = createMockClient();
    const handle = createStudioStore({
      createClient: async () => client,
      localStorage: null,
      sessionStorage: null,
      triggerDownload: vi.fn(),
    });
    const { store } = handle;
    await store.getState().connectClient();
    await store.getState().importManuscript(makeFile('pane.epub', [0x50, 0x4b, 0x03, 0x04]));

    const firstLeafId = store.getState().structure!.volumes[0].node_ids![0];
    const testId = `toggle-exclude-${firstLeafId}`;

    const includedHtml = renderWithStore(store, createElement(LeftPane));
    const includedBox = extractElement(includedHtml, testId);
    expect(includedBox).toContain('role="checkbox"');
    expect(includedBox).toContain('aria-checked="true"');
    const ariaLabelMatch = /aria-label="([^"]+)"/.exec(includedBox);
    expect(ariaLabelMatch?.[1]).toMatch(/^Include .+ in print$/);
    expect(includedBox).toContain('data-q-tip="Leave out of the printed books"');

    // Exclude the chapter and verify aria-label stays fixed while aria-checked and tip flip.
    const currentStructure = store.getState().structure!;
    store.setState({
      structure: {
        ...currentStructure,
        volumes: currentStructure.volumes.map((v) => ({
          ...v,
          node_ids: (v.node_ids ?? []).filter((id) => id !== firstLeafId),
        })),
      },
    });
    const excludedHtml = renderWithStore(store, createElement(LeftPane));
    const excludedBox = extractElement(excludedHtml, testId);
    expect(excludedBox).toContain('role="checkbox"');
    expect(excludedBox).toContain('aria-checked="false"');
    expect(excludedBox).toContain(`aria-label="${ariaLabelMatch![1]}"`);
    expect(excludedBox).toContain('data-q-tip="Put back into the printed books"');

    handle.dispose();
  });

  it('enforces flat paper pool, opaque canvas bar, flat Text bench, and two-line ribbon CSS tokens', () => {
    const spreadCss = readSource('features/canvas/SpreadView.module.css');
    expect(spreadCss).toContain('box-shadow: var(--q-shadow-paper-bench)');
    expect(spreadCss).not.toContain('--q-paper-filter');
    expect(spreadCss).not.toContain('paperSlotLeft');
    expect(spreadCss).not.toContain('paperSlotRight');

    const textCss = readSource('features/canvas/TextEditView.module.css');
    const stageBlock = textCss.match(/\.manuscriptStage\s*\{[^}]*\}/)?.[0] ?? '';
    expect(stageBlock).toContain('background-image: none');
    const sheetBlock = textCss.match(/\.manuscriptSheet\s*\{[^}]*\}/)?.[0] ?? '';
    expect(sheetBlock).toContain('background: var(--q-bg-card)');
    expect(sheetBlock).toContain('box-shadow: none');

    const studioCss = readSource('components/studio.module.css');
    expect(studioCss).not.toContain('--q-stage-glow');
    expect(studioCss).not.toContain('--q-paper-filter');
    expect(studioCss).not.toContain('emptyCardIcon');
    const pillBlock = studioCss.match(/\.canvasPill\s*\{[^}]*\}/)?.[0] ?? '';
    expect(pillBlock).toContain('background-color: var(--q-bg-chrome)');
    expect(pillBlock).toContain('background-image: var(--q-grad-bar)');
    expect(pillBlock).toContain('box-shadow: none');

    const emptyCardBlock = studioCss.match(/\.emptyCard\s*\{[^}]*\}/)?.[0] ?? '';
    expect(emptyCardBlock).toContain('background: var(--q-bg-card)');
    expect(emptyCardBlock).toContain('var(--q-border-card-pool)');
    expect(emptyCardBlock).toContain('box-shadow: none');

    const buttonsCss = readSource('ui/buttons.module.css');
    expect(buttonsCss).toContain('var(--q-ribbon-btn-w)');
    expect(buttonsCss).toContain('var(--q-ribbon-btn-w-wide)');
    expect(buttonsCss).toContain('var(--q-ribbon-label-leading)');
    expect(buttonsCss).toContain('hyphens: manual');
    expect(buttonsCss).toContain('text-wrap: balance');
    expect(buttonsCss).not.toContain('.toolbar .btn-ribbon');
  });
});
