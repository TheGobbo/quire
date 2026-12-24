// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { canReceiveBookFiles } from '@/features/BookFileInput';
import { ExportManuscriptDialog } from '@/features/exportManuscript';
import { ReplaceSourceDialog } from '@/features/replaceSource';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ThemeProvider } from '@/theme/ThemeProvider';
import { StudioFormatGuide } from './FormatGuideDialog';
import { SettingsDialog } from './SettingsDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function control(id: string) {
  const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  expect(el, id).not.toBeNull();
  return el!;
}

async function escape() {
  await act(async () => {
    document.activeElement!.dispatchEvent(new KeyboardEvent('keydown', {
      key: 'Escape', bubbles: true, cancelable: true,
    }));
  });
}

async function mount(owner: 'export-manuscript' | 'replace-source' | 'settings') {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  if (owner === 'settings') store.getState().setSettingsOpen(true);
  else {
    await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
    if (owner === 'export-manuscript') store.getState().setExportManuscriptOpen(true);
    else store.getState().setReplaceSourceOpen(true);
  }
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>
        <ThemeProvider>
          {owner === 'export-manuscript' && <ExportManuscriptDialog />}
          {owner === 'replace-source' && <ReplaceSourceDialog />}
          {owner === 'settings' && <SettingsDialog />}
          <StudioFormatGuide />
        </ThemeProvider>
      </StudioStoreContext.Provider>
    </I18nProvider>,
  ));

  const openAndDismissGuide = async () => {
    const { activeModal, settingsOpen } = store.getState();
    const opener = control(`${owner}-format-guide`);
    const parent = opener.closest('[role="dialog"]');
    await act(async () => {
      opener.focus();
      opener.click();
    });
    expect(document.querySelectorAll('[role="dialog"]')).toHaveLength(2);
    expect(canReceiveBookFiles(store.getState())).toBe(false);
    expect(store.getState().activeModal).toBe(activeModal);
    expect(store.getState().settingsOpen).toBe(settingsOpen);
    const guide = control('welcome-format-guide');
    expect(guide.textContent).toContain('Importing manuscripts');
    expect(guide.textContent).toContain('Exporting your book');
    expect(guide.textContent).toContain('Include book layout');
    expect(guide.textContent).toContain('On re-import');
    await escape();
    expect(store.getState().formatGuideOpen).toBe(false);
    expect(guide.isConnected).toBe(false);
    expect(document.querySelector('[role="dialog"]')).toBe(parent);
    expect(store.getState().activeModal).toBe(activeModal);
    expect(store.getState().settingsOpen).toBe(settingsOpen);
    expect(document.activeElement).toBe(opener);
  };
  return { client, openAndDismissGuide };
}

describe('Escape closes only the Format Guide', () => {
  it('preserves the export format, scope and book layout choice', async () => {
    const { openAndDismissGuide } = await mount('export-manuscript');
    act(() => control('export-format-docx').click());
    act(() => control('export-scope-volume').click());
    act(() => control('export-opt-book-layout').click());
    await openAndDismissGuide();
    for (const id of ['export-format-docx', 'export-scope-volume', 'export-opt-book-layout']) {
      expect(control(id).getAttribute('aria-checked')).toBe('true');
    }
  });

  it('leaves the replacement staged and dirty until a second Escape asks to discard it', async () => {
    const { client, openAndDismissGuide } = await mount('replace-source');
    const stage = vi.spyOn(client, 'stageReplaceManuscript');
    const discard = vi.spyOn(client, 'discardReplaceManuscript');
    const input = control('replace-source-input');
    Object.defineProperty(input, 'files', { value: [makeFile('revised.md', '# Revised')] });
    await act(async () => input.dispatchEvent(new Event('change', { bubbles: true })));
    const preview = control('replace-source-preview');
    await openAndDismissGuide();
    expect(control('replace-source-preview')).toBe(preview);
    expect(control('replace-source-dialog').textContent).toContain('revised.md');
    expect(control('replace-source-apply').matches(':disabled, [aria-disabled="true"]')).toBe(false);
    expect(document.querySelector('[data-q-confirm="true"]')).toBeNull();
    expect(stage).toHaveBeenCalledOnce();
    expect(discard).not.toHaveBeenCalled();
    await escape();
    act(() => control('dialog-dirty-discard').click());
    expect(discard).toHaveBeenCalledExactlyOnceWith('replace-1');
  });

  it('returns to the Help section in Settings without a book', async () => {
    const { openAndDismissGuide } = await mount('settings');
    act(() => control('options-section-help').click());
    await openAndDismissGuide();
    expect(control('options-section-help').getAttribute('aria-selected')).toBe('true');
  });
});
