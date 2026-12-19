// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { QOptionsDialog } from './QOptionsDialog';
import type { OptionsPreviewViewChangeReason, OptionsSectionDef } from './optionsTypes';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

interface Values {
  title: string;
}

describe('QOptionsDialog flush, subjects rail grouping, and controlled preview view follow', () => {
  afterEach(() => {
    document.body.innerHTML = '';
    vi.restoreAllMocks();
  });

  it('awaits async onFlushDrafts and keeps the dialog open when a flush fails', async () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    const onOpenChange = vi.fn();
    let allowFlush = false;
    const onFlushDrafts = vi.fn(async () => allowFlush);

    const sections: readonly OptionsSectionDef<Values>[] = [
      { id: 'main', label: 'Main', items: [{ id: 'title', label: 'Title', control: 'text' }] },
    ];

    act(() => {
      root.render(
        <QOptionsDialog<Values>
          open
          onOpenChange={onOpenChange}
          onFlushDrafts={onFlushDrafts}
          title="Options"
          sections={sections}
          values={{ title: 'Draft' }}
          onChange={() => {}}
          footer={{ closeLabel: 'Close', closeTestId: 'opt-close' }}
        />,
      );
    });

    const closeBtn = document.querySelector<HTMLButtonElement>('[data-testid="opt-close"]');
    expect(closeBtn).not.toBeNull();

    await act(async () => {
      closeBtn!.click();
      await Promise.resolve();
    });
    expect(onFlushDrafts).toHaveBeenCalledTimes(1);
    expect(onOpenChange).not.toHaveBeenCalled();

    allowFlush = true;
    await act(async () => {
      closeBtn!.click();
      await Promise.resolve();
    });
    expect(onFlushDrafts).toHaveBeenCalledTimes(2);
    expect(onOpenChange).toHaveBeenCalledWith(false);

    act(() => root.unmount());
  });

  it('keeps subjects-rail items with both group and afterRow inside their group', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    const sections: readonly OptionsSectionDef<Values>[] = [
      { id: 'text', label: 'Text', items: [{ id: 'title', label: 'Title', control: 'text' }] },
    ];

    act(() => {
      root.render(
        <QOptionsDialog<Values>
          open
          onOpenChange={() => {}}
          title="Book Pages"
          sections={sections}
          values={{ title: 'Book' }}
          onChange={() => {}}
          subjects={{
            label: 'Pages',
            activeId: 'title',
            onSelect: () => {},
            items: () => [
              {
                id: 'title',
                label: 'Title page',
                group: 'Front matter',
                testId: 'rail-title',
                afterRow: <div data-testid="rail-after-row">Insert here</div>,
              },
              {
                id: 'dedication',
                label: 'Dedication',
                group: 'Front matter',
                testId: 'rail-dedication',
              },
            ],
          }}
        />,
      );
    });

    const groups = document.querySelectorAll('[role="group"][aria-label="Front matter"]');
    expect(groups.length).toBe(1);
    expect(groups[0]!.querySelector('[data-testid="rail-title"]')).not.toBeNull();
    expect(groups[0]!.querySelector('[data-testid="rail-after-row"]')).not.toBeNull();
    expect(groups[0]!.querySelector('[data-testid="rail-dedication"]')).not.toBeNull();

    act(() => root.unmount());
  });

  it('routes controlled preview view follow with reason="follow" and manual tab switches with reason="manual"', () => {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);

    const viewChanges: Array<{ view: 'page' | 'spread'; reason: OptionsPreviewViewChangeReason }> =
      [];

    const sections: readonly OptionsSectionDef<Values, never, 'page' | 'spread'>[] = [
      {
        id: 'text',
        label: 'Text',
        railTestId: 'sec-text',
        view: 'page',
        items: [{ id: 'title', label: 'Title', control: 'text' }],
      },
      {
        id: 'placement',
        label: 'Placement',
        railTestId: 'sec-placement',
        view: 'spread',
        items: [{ id: 'title', label: 'Title', control: 'text' }],
      },
    ];

    act(() => {
      root.render(
        <QOptionsDialog<Values, never, 'page' | 'spread'>
          open
          onOpenChange={() => {}}
          title="Book Pages"
          sections={sections}
          values={{ title: 'Book' }}
          onChange={() => {}}
          preview={{
            ariaLabel: 'Preview',
            view: 'page',
            onViewChange: (view, reason) => viewChanges.push({ view, reason }),
            views: [
              { id: 'page', label: 'Page', testId: 'view-page' },
              { id: 'spread', label: 'Spread', testId: 'view-spread' },
            ],
            render: () => ({ figure: <div /> }),
          }}
        />,
      );
    });

    act(() => {
      document.querySelector<HTMLButtonElement>('[data-testid="sec-placement"]')?.click();
    });
    expect(viewChanges).toEqual([{ view: 'spread', reason: 'follow' }]);

    act(() => {
      document.querySelector<HTMLButtonElement>('[data-testid="view-spread"]')?.click();
    });
    expect(viewChanges).toEqual([
      { view: 'spread', reason: 'follow' },
      { view: 'spread', reason: 'manual' },
    ]);

    act(() => root.unmount());
  });
});

describe('QOptionsDialog section reset', () => {
  afterEach(() => {
    document.body.innerHTML = '';
  });

  function renderResetDialog(onReset: (id: string) => void) {
    const host = document.createElement('div');
    document.body.appendChild(host);
    const root = createRoot(host);
    let atDefaults: Record<string, boolean> = { fonts: false, notes: true };
    const sectionsFor = (): readonly OptionsSectionDef<Values>[] => [
      {
        id: 'fonts',
        label: 'Fonts',
        items: [{ id: 'title', label: 'Title', control: 'text' }],
        reset: { atDefaults: atDefaults.fonts, onReset: () => onReset('fonts') },
      },
      { id: 'cover', label: 'Cover', items: [{ id: 'title', label: 'Title', control: 'text' }] },
      {
        id: 'notes',
        label: 'Notes',
        items: [{ id: 'title', label: 'Title', control: 'text' }],
        reset: { atDefaults: atDefaults.notes, onReset: () => onReset('notes') },
      },
    ];
    const render = () =>
      act(() => {
        root.render(
          <QOptionsDialog<Values>
            open
            onOpenChange={() => {}}
            title="Options"
            sections={sectionsFor()}
            values={{ title: 'Draft' }}
            onChange={() => {}}
            footer={{
              reset: { label: (section) => `Reset ${section}`, testId: 'opt-reset' },
              closeLabel: 'Close',
              closeTestId: 'opt-close',
            }}
          />,
        );
      });
    render();
    const reset = () => document.querySelector<HTMLButtonElement>('[data-testid="opt-reset"]');
    const close = () => document.querySelector<HTMLButtonElement>('[data-testid="opt-close"]')!;
    const openSection = (id: string) =>
      act(() => document.querySelector<HTMLElement>(`[data-testid="options-section-${id}"]`)!.click());
    const setAtDefaults = (next: Record<string, boolean>) => {
      atDefaults = next;
      render();
    };
    return { root, reset, close, openSection, setAtDefaults };
  }

  it('names the active section, resets only it, and keeps Close in place where a section has no reset', () => {
    const onReset = vi.fn();
    const { root, reset, close, openSection } = renderResetDialog(onReset);

    expect(reset()?.textContent).toBe('Reset Fonts');
    expect(reset()?.getAttribute('aria-disabled')).not.toBe('true');
    act(() => reset()!.click());
    expect(onReset.mock.calls).toEqual([['fonts']]);

    openSection('cover');
    expect(reset()).toBeNull();
    expect(close()).not.toBeNull();

    openSection('notes');
    expect(reset()?.textContent).toBe('Reset Notes');
    expect(reset()?.getAttribute('aria-disabled')).toBe('true');

    act(() => root.unmount());
  });

  it('hands focus to Close once the section is at its defaults, and drops the hand-off on a section switch', () => {
    const { root, reset, close, openSection, setAtDefaults } = renderResetDialog(() => {});

    act(() => {
      reset()!.focus();
      reset()!.click();
    });
    setAtDefaults({ fonts: true, notes: true });
    expect(document.activeElement).toBe(close());

    // A reset still waiting when the user moves on never pulls focus out of another section.
    setAtDefaults({ fonts: false, notes: false });
    act(() => {
      reset()!.focus();
      reset()!.click();
    });
    openSection('notes');
    const notesReset = reset()!;
    notesReset.focus();
    setAtDefaults({ fonts: true, notes: true });
    expect(document.activeElement).not.toBe(close());

    act(() => root.unmount());
  });
});
