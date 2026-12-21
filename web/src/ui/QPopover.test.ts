// @vitest-environment happy-dom
import { expect, it, onTestFinished } from 'vitest';
import { measureLayout } from './layoutAudit';
import { isFloatingMenuNode } from './topLayer';

function openPopover() {
  const portal = document.body.appendChild(document.createElement('div'));
  onTestFinished(() => portal.remove());
  const popover = portal.appendChild(document.createElement('div'));
  popover.setAttribute('role', 'dialog');
  popover.dataset.qSlot = 'popover';
  return popover;
}

it('keeps a floating popover above persistent layers when its portal or content changes', () => {
  const popover = openPopover();
  const content = popover.appendChild(document.createElement('span'));
  for (const node of [popover.parentElement, popover, content]) expect(isFloatingMenuNode(node)).toBe(true);
  popover.dataset.qSlot = 'dialog';
  expect(isFloatingMenuNode(popover)).toBe(false);
  expect(isFloatingMenuNode(popover.parentElement)).toBe(false);
});

it('audits the contrast of text in a portaled popover', () => {
  const popover = openPopover();
  popover.style.cssText = 'background: rgb(255, 255, 255); background-image: none; color: rgb(230, 230, 230)';
  popover.textContent = 'Whole word';
  popover.getBoundingClientRect = () => new DOMRect(10, 10, 120, 40);
  expect(measureLayout().contrastIssues).toMatchObject([{ text: 'Whole word', required: 4.5 }]);
});
