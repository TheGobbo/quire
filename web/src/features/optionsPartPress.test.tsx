// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, onTestFinished, vi } from 'vitest';
import { I18nProvider } from '@/i18n';
import { createStudioStore } from '@/state/store/createStudioStore';
import { createMockClient, makeFile } from '@/state/store/testHarness';
import { StudioStoreContext } from '@/state/studioStore';
import { BookOptionsDialog } from './bookOptions/BookOptionsDialog';
import { ImposeOptionsDialog } from './imposeOptions/ImposeOptionsDialog';
import { PagePaperDialog } from './pagePaper/PagePaperDialog';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const dialogs: readonly {
  name: string;
  stage: string;
  /** A drawn part and the view that shows it. */
  part: string;
  view?: string;
  /** The part's field opens a list on a press. */
  list?: boolean;
  show: (store: ReturnType<typeof createStudioStore>['store']) => void;
  body: ReactNode;
}[] = [
  {
    name: 'Page & Paper',
    stage: 'page-paper-preview-stage',
    part: 'cells',
    view: 'page-paper-preview-sheet',
    list: true,
    show: (store) => store.getState().setPagePaperOpen(true),
    body: <PagePaperDialog />,
  },
  {
    name: 'Page & Paper margins',
    stage: 'page-paper-preview-stage',
    part: 'marginOuter',
    view: 'page-paper-preview-pages',
    show: (store) => store.getState().setPagePaperOpen(true),
    body: <PagePaperDialog />,
  },
  {
    name: 'Impose Options',
    stage: 'impose-preview-stage',
    part: 'cells',
    view: 'impose-preview-sheet',
    list: true,
    show: (store) => store.getState().setImposeOptionsOpen(true),
    body: <ImposeOptionsDialog />,
  },
  {
    name: 'Book Options',
    stage: 'book-options-preview-stage',
    part: 'chapterSink',
    show: (store) => store.getState().setBookOptionsOpen(true),
    body: <BookOptionsDialog fontFamilies={[]} />,
  },
];

const byId = (id: string) => {
  const el = document.querySelector<HTMLElement>(`[data-testid="${id}"]`);
  if (!el) throw new Error(`Missing ${id}`);
  return el;
};

/**
 * A pointer press as a browser makes it: the press moves focus to the nearest focusable element
 * around the target (or drops it) unless the page prevents the mouse down, then the click.
 */
async function press(target: Element, pointerType: 'mouse' | 'touch' = 'mouse', held?: () => void) {
  await act(async () => {
    target.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true, cancelable: true, pointerType }));
    const down = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
    target.dispatchEvent(down);
    if (!down.defaultPrevented) {
      const focusable = target.closest<HTMLElement>('a[href], button, input, select, textarea, [tabindex]');
      if (focusable) focusable.focus();
      else (document.activeElement as HTMLElement | null)?.blur();
    }
  });
  held?.();
  await act(async () => {
    target.dispatchEvent(new PointerEvent('pointerup', { bubbles: true, cancelable: true, pointerType }));
    target.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, cancelable: true }));
    target.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  });
}

async function mount(dialog: (typeof dialogs)[number]) {
  const client = createMockClient();
  const { store, dispose } = createStudioStore({
    createClient: async () => client,
    localStorage: null,
    sessionStorage: null,
    triggerDownload: vi.fn(),
  });
  await store.getState().connectClient();
  await store.getState().importManuscript(makeFile('book.md', '# Chapter\n\nText'));
  dialog.show(store);
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    dispose();
    host.remove();
  });
  await act(async () => root.render(
    <I18nProvider initialLocale="en">
      <StudioStoreContext.Provider value={store}>{dialog.body}</StudioStoreContext.Provider>
    </I18nProvider>,
  ));
  if (dialog.view) await press(byId(dialog.view));
  const part = () => {
    const el = byId(dialog.stage).querySelector(`[data-link="${dialog.part}"]`);
    if (!el) throw new Error(`Missing part ${dialog.part}`);
    return el;
  };
  /** What the user sees of the link between the drawing and the fields. */
  const seen = () => {
    const active = document.activeElement;
    return {
      focusedField: active?.closest('[data-field]')?.getAttribute('data-field') ?? null,
      focused: active,
      activePart: byId(dialog.stage).getAttribute('data-active-link'),
      markedRows: Array.from(document.querySelectorAll('[data-field][data-linked]'), (row) =>
        row.getAttribute('data-field'),
      ),
      linkedParts: Array.from(byId(dialog.stage).querySelectorAll('[data-link][data-linked]'), (el) =>
        el.getAttribute('data-link'),
      ),
    };
  };
  return { part, seen, store };
}

describe.each(dialogs)('a press on a drawn part of $name', (dialog) => {
  it('focuses its field and links the part, and pressing it again changes nothing', async () => {
    const { part, seen } = await mount(dialog);
    for (const pointer of ['mouse', 'touch'] as const) {
      await press(part(), pointer);
      const first = seen();
      expect(first.activePart, pointer).toBe(dialog.part);
      expect(first.linkedParts, pointer).toContain(dialog.part);
      expect(first.focusedField, pointer).not.toBeNull();
      expect(first.markedRows, pointer).toEqual([first.focusedField]);
      for (const again of [1, 2]) {
        // Nothing blinks while the press is held either.
        await press(part(), pointer, () => expect(seen(), `${pointer} holding press ${again + 1}`).toEqual(first));
        expect(seen(), `${pointer} press ${again + 1}`).toEqual(first);
      }
    }
  });

  it.each(['mouse', 'touch'] as const)(
    'ends the jump mark once the user takes up the field, and keeps the part linked while it has focus (%s)',
    async (pointer) => {
      const { part, seen } = await mount(dialog);
      await press(part(), pointer);
      const jumped = seen();
      expect(jumped.markedRows).toHaveLength(1);
      await press(jumped.focused!, pointer);
      if (dialog.list) {
        // The list takes focus; this DOM opens it outside the row, where a browser keeps it inside.
        expect(document.activeElement?.closest('[role="listbox"]')).not.toBeNull();
        expect(seen().markedRows).toEqual([]);
      } else {
        expect(seen()).toEqual({ ...jumped, markedRows: [] });
      }
    },
  );
});

describe('a press on a drawn part that leads to another section', () => {
  it('keeps the number typed in the field it leaves', async () => {
    const dialog = dialogs.find((d) => d.name === 'Book Options')!;
    await mount(dialog);
    const input = () => byId('input-chapter-top-space') as HTMLInputElement;
    const typed = input().value === '5' ? '6' : '5';
    await act(async () => {
      input().focus();
      input().value = typed;
      input().dispatchEvent(new Event('input', { bubbles: true }));
    });
    // The page number leads to the running heads section, which unmounts the field.
    await press(byId(dialog.stage).querySelector('[data-link="pageNumbers"]')!);
    expect(byId('options-section-heads').getAttribute('aria-selected')).toBe('true');
    expect(document.querySelector('[data-testid="input-chapter-top-space"]')).toBeNull();
    await press(byId('options-section-opener'));
    expect(input().value).toBe(typed);
  });
});
