// @vitest-environment happy-dom
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { CanvasViewSwitch, TopBarEnd, TopBarStart } from '@/components/TopBar';
import { StatusBar } from '@/features/panels/StatusBar';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';

const SRC_DIR = resolve(dirname(fileURLToPath(import.meta.url)), '..');

function readSource(relPath: string): string {
  return readFileSync(resolve(SRC_DIR, relPath), 'utf8');
}

describe('workspace shell visual refresh invariants', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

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

    const container = document.createElement('div');
    document.body.appendChild(container);
    const root = createRoot(container);

    const mount = () => {
      act(() => {
        root.render(
          <I18nProvider initialLocale="en">
            <ThemeProvider>
              <StudioStoreContext.Provider value={store}>
                <header data-testid="top-bar">
                  <TopBarStart />
                  <CanvasViewSwitch />
                  <TopBarEnd />
                </header>
                <StatusBar />
              </StudioStoreContext.Provider>
            </ThemeProvider>
          </I18nProvider>,
        );
      });
    };

    mount();

    // Without a book, the pane is hidden and the toggle is disabled + not pressed.
    const paneToggle = container.querySelector<HTMLButtonElement>('[data-testid="toggle-left-pane"]');
    expect(paneToggle).not.toBeNull();
    expect(paneToggle!.getAttribute('aria-pressed')).toBe('false');
    expect(paneToggle!.getAttribute('aria-disabled')).toBe('true');

    // Command palette button is icon-only; shortcut lives in its hover tip.
    const searchBtn = container.querySelector<HTMLButtonElement>('[data-testid="btn-command-palette"]');
    expect(searchBtn).not.toBeNull();
    expect(searchBtn!.textContent?.trim()).toBe('');
    expect(searchBtn!.getAttribute('data-q-tip')).toContain('Ctrl+K');

    // Import a book so pane, view switch, and status readouts become active.
    await act(async () => {
      await store.getState().importManuscript(makeFile('shell.epub', [0x50, 0x4b, 0x03, 0x04]));
    });

    expect(paneToggle!.getAttribute('aria-pressed')).toBe('true');
    act(() => {
      store.getState().setLeftPaneOpen(false);
    });
    expect(paneToggle!.getAttribute('aria-pressed')).toBe('false');
    act(() => {
      store.getState().setLeftPaneOpen(true);
    });
    expect(paneToggle!.getAttribute('aria-pressed')).toBe('true');

    // View switch keeps Sheets label and Layers icon.
    const sheetsSeg = container.querySelector<HTMLElement>('[data-testid="view-mode-imposed"]');
    expect(sheetsSeg).not.toBeNull();
    expect(sheetsSeg!.textContent).toContain('Sheets');
    expect(sheetsSeg!.querySelector('svg')).not.toBeNull();

    // StatusBar compile state renders as a plain strong word, not a QBadge pill.
    const stateWord = container.querySelector<HTMLElement>('[data-testid="status-compile-badge"]');
    expect(stateWord).not.toBeNull();
    expect(stateWord!.tagName).toBe('SPAN');
    expect(stateWord!.getAttribute('data-q-slot')).toBeNull();
    expect(stateWord!.getAttribute('data-tone')).toBeTruthy();

    // Craft Inspector button carries an SVG glyph and accessible name.
    const inspectorBtn = container.querySelector<HTMLElement>(
      '[data-testid="status-inspector-toggle"]',
    );
    expect(inspectorBtn).not.toBeNull();
    expect(inspectorBtn!.querySelector('svg')).not.toBeNull();
    expect(inspectorBtn!.getAttribute('aria-label')).toBeTruthy();

    act(() => {
      root.unmount();
    });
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
    expect(emptyCardBlock).toContain('background-color: var(--q-bg-card)');
    expect(emptyCardBlock).toContain('var(--q-border-card-pool)');
    expect(emptyCardBlock).toContain('box-shadow: none');

    const buttonsCss = readSource('ui/buttons.module.css');
    expect(buttonsCss).toContain('var(--q-ribbon-btn-w)');
    expect(buttonsCss).toContain('var(--q-ribbon-btn-w-wide)');
    expect(buttonsCss).toContain('var(--q-ribbon-label-leading)');
    expect(buttonsCss).toContain('hyphens: manual');
    expect(buttonsCss).toContain('text-wrap: balance');
    expect(buttonsCss).not.toContain('min-width: 44px');
  });

  it('uses a single Back toggle instead of Front/Back segments on ImposedSheetView', () => {
    const src = readSource('features/canvas/ImposedSheetView.tsx');
    expect(src).toContain('testId="sheet-side-switch"');
    expect(src).toContain("pressed={side === 'back'}");
    expect(src).not.toContain('QSegmentedControl');
    expect(src).not.toContain('emptyCardIcon');
  });
});
