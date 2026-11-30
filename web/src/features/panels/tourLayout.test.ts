import { describe, expect, it } from 'vitest';
import { computeLayout, dockToDialog, TOUR_GAP, type RectLike } from './tourLayout';

function rect(left: number, top: number, width: number, height: number): RectLike {
  return { left, top, width, height, right: left + width, bottom: top + height };
}

const VIEWPORT = { width: 1366, height: 860 };

describe('tourLayout', () => {
  it('clears the open ribbon panel vertically when highlighting a ribbon tab', () => {
    // Top bar tab sits at y = 6..36; open ribbon panel extends down to y = 128.
    const fileTab = rect(340, 6, 56, 30);
    const openRibbonBottom = 128;

    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, openRibbonBottom);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBeGreaterThanOrEqual(openRibbonBottom + TOUR_GAP);
    // Ring still tightly wraps the tab itself.
    expect(layout.ring?.top).toBe(2);
    expect(layout.ring?.left).toBe(336);
  });

  it('anchors directly under the tab when the ribbon is collapsed', () => {
    const fileTab = rect(340, 6, 56, 30);
    const layout = computeLayout(fileTab, 344, 160, null, null, VIEWPORT, null);
    expect(layout.placement).toBe('below');
    expect(layout.card.top).toBe(fileTab.bottom + TOUR_GAP);
  });

  it('places the card to the left of an open right tool panel when targeting controls inside it', () => {
    const rightPanel = rect(960, 128, 406, 700);
    const applyBtn = rect(1200, 200, 120, 32);
    const layout = computeLayout(applyBtn, 344, 160, null, rightPanel, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(rightPanel.left - TOUR_GAP);
  });

  it('docks beside an open dialog and rings its exit button without overlapping the dialog', () => {
    const dialogRect = rect(383, 180, 600, 480);
    const saveBtn = rect(880, 610, 80, 32);
    const layout = dockToDialog(
      { rect: dialogRect, headerBottom: 230, footerTop: 600, anchor: saveBtn },
      312,
      160,
      VIEWPORT,
    );
    expect(layout.docked).toBe(true);
    expect(layout.placement).toBe('right');
    expect(layout.card.left).toBeGreaterThanOrEqual(dialogRect.right + TOUR_GAP);
    expect(layout.ring).not.toBeNull();
  });

  it('places wide manuscript blocks in the left margin clear of the editor', () => {
    const blockCard = rect(420, 180, 680, 220);
    const layout = computeLayout(blockCard, 344, 160, null, null, VIEWPORT, 128);
    expect(layout.placement).toBe('left');
    expect(layout.card.left + 344).toBeLessThanOrEqual(blockCard.left - TOUR_GAP);
  });
});
