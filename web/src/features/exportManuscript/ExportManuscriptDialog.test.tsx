// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { ExportManuscriptDialog } from './ExportManuscriptDialog';
import { EXPORT_CHOICES, type ExportChoice } from './exportManuscriptModel';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** The Export dialog, opened over a typeset manuscript or an imported PDF. */
async function openExport(source: 'manuscript' | 'pdf') {
  const triggerDownload = vi.fn();
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload,
  });
  await store.getState().connectClient();
  if (source === 'pdf') await store.getState().importPdf(makeFile('scan.pdf', [0x25, 0x50]));
  else await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  act(() => store.getState().setExportManuscriptOpen(true));
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    document.body.innerHTML = '';
  });
  await act(async () =>
    root.render(
      <I18nProvider initialLocale="en">
        <StudioStoreContext.Provider value={store}>
          <ExportManuscriptDialog />
        </StudioStoreContext.Provider>
      </I18nProvider>,
    ),
  );
  const byTestId = (id: string) => document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  const card = (choice: ExportChoice) => byTestId(`export-format-${choice}`)!;
  const choose = (choice: ExportChoice) => act(() => card(choice).click());
  const radios = () => {
    const group = card('quire').closest('[role="radiogroup"]')!;
    return [...group.querySelectorAll<HTMLElement>('[role="radio"]')];
  };
  const optionRows = () =>
    document.querySelectorAll('[data-testid^="export-opt-"], [data-testid^="export-scope-"], [data-testid="export-volume-select"]');
  return { store, client, triggerDownload, byTestId, card, choose, radios, optionRows };
}

describe('Export dialog', () => {
  it('offers the six choices in one radiogroup to a manuscript, the .quire file first', async () => {
    const { radios } = await openExport('manuscript');
    expect(radios().map((r) => r.dataset.testid)).toEqual(EXPORT_CHOICES.map((c) => `export-format-${c}`));
    expect(radios().filter((r) => r.getAttribute('aria-disabled') === 'true')).toEqual([]);
  });

  it.each([false, true])('exports DOCX with the selected book layout setting (%s)', async (layout) => {
    const { client, byTestId, choose } = await openExport('manuscript');
    choose('docx');
    const toggle = byTestId('export-opt-book-layout')!;
    const note = () => byTestId('export-manuscript-note')!.textContent;
    expect(toggle.getAttribute('aria-checked')).toBe('false');
    const clean = note();
    expect(clean).toContain('trim size');
    expect(clean).not.toContain('Update > Indexes');
    act(() => toggle.click());
    expect(note()).toContain('chapter breaks');
    expect(note()).toContain('Reading PDF');
    expect(note()).toContain('Tools > Update > Indexes');
    if (!layout) {
      act(() => toggle.click());
      expect(note()).toBe(clean);
    }
    await act(async () => byTestId('export-manuscript-submit')!.click());
    expect(client.exportManuscript).toHaveBeenCalledExactlyOnceWith(
      expect.objectContaining({ format: 'docx', include_book_layout: layout }),
    );
  });

  it('keeps the book layout switch and its value exclusive to DOCX', async () => {
    const { client, byTestId, choose } = await openExport('manuscript');
    choose('docx');
    act(() => byTestId('export-opt-book-layout')!.click());
    for (const choice of EXPORT_CHOICES) {
      if (choice === 'docx') continue;
      choose(choice);
      expect(byTestId('export-opt-book-layout'), choice).toBeNull();
    }
    choose('markdown');
    await act(async () => byTestId('export-manuscript-submit')!.click());
    const [[payload]] = vi.mocked(client.exportManuscript).mock.calls;
    expect(payload.format).toBe('markdown');
    expect(payload).not.toHaveProperty('include_book_layout');
  });

  it('opens over an imported PDF with only the .quire file to choose', async () => {
    const { store, card, radios, choose } = await openExport('pdf');
    expect(store.getState().capabilities.can_typeset).toBe(false);
    expect(radios()).toHaveLength(EXPORT_CHOICES.length);
    for (const choice of EXPORT_CHOICES) {
      const off = choice !== 'quire';
      expect(card(choice).getAttribute('aria-disabled') === 'true', choice).toBe(off);
      expect(card(choice).getAttribute('aria-checked'), choice).toBe(String(!off));
      expect(Boolean(card(choice).dataset.qTip), `${choice} names its reason`).toBe(off);
    }
    expect(card('reading_pdf').dataset.qTip).toContain('already a reading PDF');
    expect(card('epub').dataset.qTip).toContain('no editable literary source');

    choose('epub');
    act(() => card('quire').dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })));
    expect(card('quire').getAttribute('aria-checked')).toBe('true');
  });

  it('gives each unavailable choice its reason as its description, out of its name', async () => {
    const { card } = await openExport('pdf');
    const description = (el: HTMLElement) =>
      (el.getAttribute('aria-describedby') ?? '')
        .split(/\s+/)
        .filter(Boolean)
        .map((id) => document.getElementById(id)?.textContent ?? '')
        .join(' ');
    for (const choice of EXPORT_CHOICES) {
      const el = card(choice);
      if (choice === 'quire') {
        expect(el.hasAttribute('aria-describedby')).toBe(false);
        continue;
      }
      expect(description(el), choice).toBe(el.dataset.qTip);
      // Hidden, so it adds nothing to the card's name or to what is drawn.
      const reason = document.getElementById(el.getAttribute('aria-describedby')!)!;
      expect(reason.hidden, choice).toBe(true);
      expect(el.contains(reason), choice).toBe(true);
    }
  });

  it('moves the choice with the arrow keys through every choice of a manuscript', async () => {
    const { card } = await openExport('manuscript');
    const seen: string[] = [];
    let at: ExportChoice = 'quire';
    act(() => card(at).click());
    for (let i = 0; i < EXPORT_CHOICES.length; i += 1) {
      seen.push(at);
      act(() => card(at).dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true })));
      at = EXPORT_CHOICES.find((c) => card(c).getAttribute('aria-checked') === 'true')!;
    }
    expect(seen).toEqual([...EXPORT_CHOICES]);
    expect(at).toBe('quire');
  });

  it.each([
    ['quire', /\.quire$/, 'application/octet-stream'],
    ['reading_pdf', /\.pdf$/, 'application/pdf'],
  ] as const)('downloads the %s choice with no options and closes as it starts', async (choice, name, mime) => {
    const { store, triggerDownload, choose, byTestId, optionRows } = await openExport('manuscript');
    choose(choice);
    expect(optionRows()).toHaveLength(0);
    expect(byTestId('export-manuscript-note')).toBeNull();
    await act(async () => byTestId('export-manuscript-submit')!.click());
    expect(store.getState().activeModal).toBeNull();
    await vi.waitFor(() => expect(triggerDownload).toHaveBeenCalledTimes(1));
    expect(triggerDownload).toHaveBeenCalledWith(expect.anything(), expect.stringMatching(name), mime);
  });

  it('keeps the scope and option rows for a manuscript format', async () => {
    const { choose, optionRows } = await openExport('manuscript');
    choose('epub');
    expect(optionRows().length).toBeGreaterThan(0);
  });
});
