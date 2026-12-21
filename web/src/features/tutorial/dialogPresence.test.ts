// @vitest-environment happy-dom
import { expect, it, onTestFinished } from 'vitest';
import { canvasCoveredByOverlay, topModalDialog } from './dialogPresence';

it('keeps the guide open for a ribbon popover and yields to a full dialog', () => {
  const panel = document.body.appendChild(document.createElement('div'));
  onTestFinished(() => panel.remove());
  panel.getBoundingClientRect = () => new DOMRect(10, 10, 200, 120);
  panel.setAttribute('role', 'dialog');
  panel.dataset.qSlot = 'popover';
  expect(topModalDialog()).toBeNull();
  expect(canvasCoveredByOverlay()).toBe(false);
  panel.dataset.qSlot = 'dialog';
  expect(topModalDialog()).toBe(panel);
  expect(canvasCoveredByOverlay()).toBe(true);
});
