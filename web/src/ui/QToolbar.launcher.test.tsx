// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { QToolbar, QToolbarGroup, QToolbarVariantProvider, type QToolbarVariant } from './QToolbar';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

async function mount(variant: QToolbarVariant, disabled = false) {
  const onClick = vi.fn();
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
        <QToolbar ariaLabel="Impose">
          <QToolbarGroup
            label="Sheet"
            disabled={disabled}
            launcher={{ label: 'Page & Paper', title: 'Paper and fit', icon: <svg />, testId: 'launch', onClick }}
          >
            <input data-testid="field" />
          </QToolbarGroup>
        </QToolbar>
      </QToolbarVariantProvider>,
    ),
  );
  const launcher = host.querySelector<HTMLButtonElement>('[data-testid="launch"]')!;
  return { host, launcher, onClick, onSheetAction };
}

it('puts the launcher in the ribbon group label row, named for its dialog', async () => {
  const { launcher, onClick, onSheetAction } = await mount('ribbon');
  const label = launcher.closest('[data-q-slot="ribbon-group-label"]');
  expect(label?.textContent).toBe('Sheet');
  expect(label?.hasAttribute('data-launcher')).toBe(true);
  expect(launcher.closest('[data-q-slot="ribbon-group-body"]')).toBeNull();
  expect(launcher.getAttribute('aria-label')).toBe('Page & Paper');
  expect(launcher.getAttribute('data-q-tip')).toBe('Paper and fit');
  act(() => launcher.click());
  expect(onClick).toHaveBeenCalledTimes(1);
  expect(onSheetAction).not.toHaveBeenCalled();
});

it('ends the phone sheet heading and closes the sheet before opening the dialog', async () => {
  const { launcher, onClick, onSheetAction } = await mount('sheet');
  const head = launcher.parentElement!;
  expect(head.querySelector('[data-q-slot="section-heading"]')?.textContent).toBe('Sheet');
  expect(launcher.closest('[data-q-slot="sheet-group-body"]')).toBeNull();
  act(() => launcher.click());
  expect(onSheetAction).toHaveBeenCalledTimes(1);
  expect(onClick).toHaveBeenCalledTimes(1);
});

it('is disabled with its group', async () => {
  const { launcher, onClick } = await mount('ribbon', true);
  expect(launcher.disabled || launcher.getAttribute('aria-disabled') === 'true').toBe(true);
  act(() => launcher.click());
  expect(onClick).not.toHaveBeenCalled();
});
