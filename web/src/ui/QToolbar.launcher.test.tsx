// @vitest-environment happy-dom
import { act, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { QButton } from './QButton';
import { QToolbar, QToolbarGroup, QToolbarVariantProvider, type QToolbarVariant } from './QToolbar';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function render(variant: QToolbarVariant, groups: ReactNode) {
  const onSheetAction = vi.fn();
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  await act(async () =>
    root.render(
      <QToolbarVariantProvider variant={variant} onSheetAction={onSheetAction}>
        <QToolbar ariaLabel="Impose">{groups}</QToolbar>
      </QToolbarVariantProvider>,
    ),
  );
  return { find: (id: string) => host.querySelector<HTMLButtonElement>(`[data-testid="${id}"]`)!, onSheetAction };
}

async function mount(variant: QToolbarVariant, disabled = false) {
  const onClick = vi.fn();
  const { find, onSheetAction } = await render(
    variant,
    <QToolbarGroup
      label="Printer"
      disabled={disabled}
      launcher={{ label: 'Printer & duplex', title: 'Passes and flip edge', icon: <svg />, testId: 'launch', onClick }}
    >
      <input data-testid="field" />
    </QToolbarGroup>,
  );
  return { launcher: find('launch'), onClick, onSheetAction };
}

it('puts the launcher in the ribbon group label row, named for its dialog', async () => {
  const { launcher, onClick, onSheetAction } = await mount('ribbon');
  const label = launcher.closest('[data-q-slot="ribbon-group-label"]');
  expect(label?.textContent).toBe('Printer');
  expect(label?.hasAttribute('data-launcher')).toBe(true);
  expect(launcher.closest('[data-q-slot="ribbon-group-body"]')).toBeNull();
  expect(launcher.getAttribute('aria-label')).toBe('Printer & duplex');
  expect(launcher.getAttribute('data-q-tip')).toBe('Passes and flip edge');
  act(() => launcher.click());
  expect(onClick).toHaveBeenCalledTimes(1);
  expect(onSheetAction).not.toHaveBeenCalled();
});

it('ends the phone sheet heading and closes the sheet before opening the dialog', async () => {
  const { launcher, onClick, onSheetAction } = await mount('sheet');
  const head = launcher.parentElement!;
  expect(head.querySelector('[data-q-slot="section-heading"]')?.textContent).toBe('Printer');
  expect(launcher.closest('[data-q-slot="sheet-group-body"]')).toBeNull();
  act(() => launcher.click());
  expect(onSheetAction).toHaveBeenCalledTimes(1);
  expect(onClick).toHaveBeenCalledTimes(1);
});

it('ends the phone sheet heading with a command that stands among fields, and keeps a group of commands together', async () => {
  const onClick = vi.fn();
  const { find, onSheetAction } = await render('sheet', [
    <QToolbarGroup key="sheet" label="Sheet">
      <QButton variant="ribbon" testId="page-paper" onClick={onClick}>Page &amp; Paper</QButton>
      <input data-testid="size" />
      <input data-testid="fold" />
    </QToolbarGroup>,
    <QToolbarGroup key="binding" label="Binding">
      <QButton variant="ribbon" testId="signatures">Signatures</QButton>
      <QButton variant="ribbon" testId="options">Impose Options</QButton>
    </QToolbarGroup>,
  ]);
  const body = (id: string) => find(id).closest('[data-q-slot="sheet-group-body"]');
  const command = find('page-paper');
  expect(command.parentElement!.firstElementChild!.textContent).toBe('Sheet');
  expect(command.parentElement!.lastElementChild).toBe(command);
  expect(body('page-paper')).toBeNull();
  // The heading comes first in the page too, so Tab reaches the command before the fields.
  expect(command.compareDocumentPosition(find('size')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect([...body('size')!.children]).toEqual([find('size'), find('fold')]);
  expect([...body('signatures')!.children]).toEqual([find('signatures'), find('options')]);
  act(() => command.click());
  expect(onSheetAction).toHaveBeenCalledTimes(1);
  expect(onClick).toHaveBeenCalledTimes(1);
});

it('is disabled with its group', async () => {
  const { launcher, onClick } = await mount('ribbon', true);
  expect(launcher.disabled || launcher.getAttribute('aria-disabled') === 'true').toBe(true);
  act(() => launcher.click());
  expect(onClick).not.toHaveBeenCalled();
});
