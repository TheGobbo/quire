// @vitest-environment happy-dom
import { act } from 'react';
import { createRoot } from 'react-dom/client';
import { expect, it, onTestFinished, vi } from 'vitest';
import { QSelect, type QSelectOption } from './QSelect';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const OPTIONS: readonly QSelectOption<'a' | 'b'>[] = [
  { value: 'a', label: 'Alpha' },
  { value: 'b', label: 'Beta' },
];

async function mount(disabled: boolean) {
  const onChange = vi.fn();
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  onTestFinished(() => {
    act(() => root.unmount());
    host.remove();
  });
  await act(async () => root.render(
    <QSelect value="a" onChange={onChange} options={OPTIONS} disabled={disabled} testId="select-demo" />,
  ));
  const trigger = host.querySelector<HTMLElement>('[data-testid="select-demo"]')!;
  const wheel = () => {
    const event = new WheelEvent('wheel', { deltaY: 120, bubbles: true, cancelable: true });
    // happy-dom drops the modifier keys of a WheelEvent init.
    Object.defineProperty(event, 'ctrlKey', { value: true });
    act(() => void trigger.dispatchEvent(event));
    return event.defaultPrevented;
  };
  return { onChange, wheel };
}

it('steps with Ctrl+wheel while enabled, and leaves the wheel to the page while disabled', async () => {
  const enabled = await mount(false);
  expect(enabled.wheel()).toBe(true);
  expect(enabled.onChange).toHaveBeenCalledWith('b');

  const disabled = await mount(true);
  expect(disabled.wheel()).toBe(false);
  expect(disabled.onChange).not.toHaveBeenCalled();
});
