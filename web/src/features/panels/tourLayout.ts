export interface RectLike {
  top: number;
  left: number;
  right: number;
  bottom: number;
  width: number;
  height: number;
}

export interface ViewportSize {
  width: number;
  height: number;
}

export interface Box {
  top: number;
  left: number;
  width: number;
  height: number;
}

export type Placement = 'below' | 'above' | 'right' | 'left' | 'corner' | 'banner';

export interface TourLayout {
  ring: Box | null;
  card: { top: number; left: number };
  placement: Placement;
  arrow: number;
  /** Docked beside, below, or (as a banner) above an open dialog, never over its content. */
  docked: boolean;
}

export interface DialogBounds {
  rect: RectLike;
  /** The control to ring: the step's target inside the dialog, else its exit (Save, Close...). */
  anchor: RectLike | null;
}

export const TOUR_GAP = 14;
export const TOUR_MARGIN = 14;
export const TOUR_RING_PAD = 4;
/** Card width while docked to a dialog; matches `.tourCard[data-docked='true']`. */
export const TOUR_DOCKED_WIDTH = 312;
/** Viewport limits at or below which large dialogs become full-screen sheets (`ui.module.css`). */
export const TOUR_SHEET_MAX_WIDTH = 1120;
export const TOUR_SHEET_MAX_HEIGHT = 700;
/** Width dialogs give up on their right (`--q-tour-dock-right`) so the docked card fits beside. */
export const TOUR_RIGHT_LANE = TOUR_DOCKED_WIDTH + TOUR_GAP;

/**
 * Whether a centered dialog on a desktop viewport is too wide for the docked card beside it, so
 * it should shift left and narrow by `TOUR_RIGHT_LANE`. Full-screen sheets keep the banner.
 * Stable once on: the lane caps a dialog at `vw - 32 - TOUR_RIGHT_LANE`, still above the limit.
 */
export function needsDialogRightLane(dialog: DialogBounds, viewport: ViewportSize): boolean {
  return (
    viewport.width > TOUR_SHEET_MAX_WIDTH &&
    viewport.height > TOUR_SHEET_MAX_HEIGHT &&
    dialog.rect.width > viewport.width - 2 * (TOUR_DOCKED_WIDTH + TOUR_GAP + TOUR_MARGIN)
  );
}

export function sameLayout(a: TourLayout | null, b: TourLayout): boolean {
  return (
    a !== null &&
    a.placement === b.placement &&
    a.arrow === b.arrow &&
    a.docked === b.docked &&
    a.card.top === b.card.top &&
    a.card.left === b.card.left &&
    (a.ring === null
      ? b.ring === null
      : b.ring !== null &&
        a.ring.top === b.ring.top &&
        a.ring.left === b.ring.left &&
        a.ring.width === b.ring.width &&
        a.ring.height === b.ring.height)
  );
}

export function ringAround(target: RectLike, viewport: ViewportSize): Box {
  const left = Math.max(2, target.left - TOUR_RING_PAD);
  const top = Math.max(2, target.top - TOUR_RING_PAD);
  return {
    top: Math.round(top),
    left: Math.round(left),
    width: Math.round(Math.min(viewport.width - 2, target.right + TOUR_RING_PAD) - left),
    height: Math.round(Math.min(viewport.height - 2, target.bottom + TOUR_RING_PAD) - top),
  };
}

/**
 * With a dialog open the card rings that dialog's anchor control and points at it: beside the
 * dialog when there is side room, else below it. When neither fits, the card becomes a banner
 * across the top of the viewport and the dialog moves down under it (`--q-tour-dock-top`), so
 * the card never covers dialog content such as live previews.
 */
export function dockToDialog(
  dialog: DialogBounds,
  cardW: number,
  cardH: number,
  viewport: ViewportSize,
): TourLayout {
  const { width: vw, height: vh } = viewport;
  const { rect, anchor } = dialog;
  const ring = anchor ? ringAround(anchor, viewport) : null;
  // Without an anchor to point at, aim at the dialog's bottom-right corner.
  const cx = anchor ? anchor.left + anchor.width / 2 : rect.right - 16 - cardW / 2;
  const cy = anchor ? anchor.top + anchor.height / 2 : rect.bottom - cardH / 2;
  const clampX = (x: number) =>
    Math.round(Math.min(Math.max(TOUR_MARGIN, x), vw - cardW - TOUR_MARGIN));
  const clampY = (y: number) =>
    Math.round(Math.min(Math.max(TOUR_MARGIN, y), vh - cardH - TOUR_MARGIN));
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), cardW - 20));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), cardH - 20));
  const docked = (top: number, left: number, placement: Placement, arrow: number): TourLayout => ({
    ring,
    card: { top: Math.round(top), left: Math.round(left) },
    placement: ring || placement === 'banner' ? placement : 'corner',
    arrow: ring ? arrow : 0,
    docked: true,
  });

  const sideTop = clampY(cy - cardH / 2);
  if (vw - rect.right >= cardW + TOUR_GAP + TOUR_MARGIN) {
    return docked(sideTop, rect.right + TOUR_GAP, 'right', arrowY(sideTop));
  }
  if (rect.left >= cardW + TOUR_GAP + TOUR_MARGIN) {
    return docked(sideTop, rect.left - TOUR_GAP - cardW, 'left', arrowY(sideTop));
  }
  // Room below a centered dialog, measured from its height alone: the banner shifts the dialog
  // down, and judging by its current bottom edge would flip between banner and below.
  if (Math.floor((vh - rect.height) / 2) >= cardH + TOUR_GAP + TOUR_MARGIN) {
    const left = clampX(cx - cardW / 2);
    return docked(rect.bottom + TOUR_GAP, left, 'below', arrowX(left));
  }
  return docked(0, 0, 'banner', 0);
}

/**
 * Places the callout beside the highlighted control while staying off dialogs, side rails,
 * open ribbon panels, and the central canvas.
 */
export function computeLayout(
  target: RectLike | null,
  cardW: number,
  cardH: number,
  dialog: DialogBounds | null,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number | null = null,
): TourLayout {
  if (dialog) return dockToDialog(dialog, cardW, cardH, viewport);

  const { width: vw, height: vh } = viewport;
  const maxRight = rightPanelRect
    ? Math.max(cardW + TOUR_MARGIN * 2, rightPanelRect.left - TOUR_GAP)
    : vw - TOUR_MARGIN;
  const clampX = (x: number) =>
    Math.round(Math.min(Math.max(TOUR_MARGIN, x), Math.max(TOUR_MARGIN, maxRight - cardW)));
  const clampY = (y: number) =>
    Math.round(Math.min(Math.max(TOUR_MARGIN, y), vh - cardH - TOUR_MARGIN));

  if (!target) {
    return {
      ring: null,
      card: { top: clampY(vh - cardH - 38), left: clampX(maxRight - cardW) },
      placement: 'corner',
      arrow: 0,
      docked: false,
    };
  }

  const ring = ringAround(target, viewport);

  // Wide manuscript blocks: sit in the margin to their left (over the sidebar), level with the
  // block's top, so the text stays clear and the toast corner stays free.
  if (target.width > 420 && target.height > 120) {
    if (target.left - TOUR_GAP - cardW - TOUR_MARGIN >= 0) {
      const top = clampY(target.top);
      return {
        ring,
        card: { top, left: Math.round(target.left - TOUR_GAP - cardW) },
        placement: 'left',
        arrow: Math.round(Math.min(Math.max(20, target.top + 28 - top), cardH - 20)),
        docked: false,
      };
    }
    return {
      ring,
      card: { top: clampY(vh - cardH - 42), left: TOUR_MARGIN },
      placement: 'corner',
      arrow: 0,
      docked: false,
    };
  }

  // Target inside a right-side tool panel: sit to its left so the diff cards stay clickable.
  if (rightPanelRect && target.left >= rightPanelRect.left - 12) {
    const left = Math.round(Math.max(TOUR_MARGIN, rightPanelRect.left - TOUR_GAP - cardW));
    const top = clampY(target.top + target.height / 2 - cardH / 2);
    return {
      ring,
      card: { top, left },
      placement: 'left',
      arrow: Math.round(Math.min(Math.max(20, target.top + target.height / 2 - top), cardH - 20)),
      docked: false,
    };
  }

  const cx = target.left + target.width / 2;
  const cy = target.top + target.height / 2;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), cardW - 20));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), cardH - 20));
  const above = (): TourLayout => {
    const left = clampX(cx - cardW / 2);
    return {
      ring,
      card: { top: Math.round(target.top - TOUR_GAP - cardH), left },
      placement: 'above',
      arrow: arrowX(left),
      docked: false,
    };
  };

  // When a target sits in the header or inside an open ribbon panel, clear the entire ribbon panel
  // vertically so the card never sits on top of open ribbon controls below the tab strip.
  const belowAnchor =
    ribbonPanelBottom !== null && target.bottom <= ribbonPanelBottom
      ? ribbonPanelBottom
      : target.bottom;

  const fitsAbove = target.top - TOUR_GAP - cardH - TOUR_MARGIN >= 0;
  if (cy > vh * 0.55 && fitsAbove) return above();
  if (belowAnchor + TOUR_GAP + cardH + TOUR_MARGIN <= vh) {
    const left = clampX(cx - cardW / 2);
    return {
      ring,
      card: { top: Math.round(belowAnchor + TOUR_GAP), left },
      placement: 'below',
      arrow: arrowX(left),
      docked: false,
    };
  }
  if (fitsAbove) return above();
  if (target.right + TOUR_GAP + cardW <= maxRight) {
    const top = clampY(cy - cardH / 2);
    return {
      ring,
      card: { top, left: Math.round(target.right + TOUR_GAP) },
      placement: 'right',
      arrow: arrowY(top),
      docked: false,
    };
  }
  if (target.left - TOUR_GAP - cardW - TOUR_MARGIN >= 0) {
    const top = clampY(cy - cardH / 2);
    return {
      ring,
      card: { top, left: Math.round(target.left - TOUR_GAP - cardW) },
      placement: 'left',
      arrow: arrowY(top),
      docked: false,
    };
  }
  return {
    ring,
    card: { top: clampY(vh - cardH - 38), left: TOUR_MARGIN },
    placement: 'corner',
    arrow: 0,
    docked: false,
  };
}
