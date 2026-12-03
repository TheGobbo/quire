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
const TOUR_RING_PAD = 4;
/** Floating card width; matches `.tourCard` in `GuidedTour.module.css`. */
export const TOUR_CARD_WIDTH = 344;
/** Card width while docked to a dialog; matches `.tourCard[data-docked='true']`. */
export const TOUR_DOCKED_WIDTH = 312;
/** Viewport limits at or below which large dialogs become full-screen sheets (`ui.module.css`). */
export const TOUR_SHEET_MAX_WIDTH = 1120;
export const TOUR_SHEET_MAX_HEIGHT = 700;
/** Viewport limits at or below which every tour step renders as a top banner pushing the shell down. */
export const TOUR_MOBILE_BANNER_MAX_WIDTH = 720;
export const TOUR_MOBILE_BANNER_MAX_HEIGHT = 500;
/** Width dialogs give up on their right (`--q-tour-dock-right`) so the docked card fits beside. */
export const TOUR_RIGHT_LANE = TOUR_DOCKED_WIDTH + TOUR_GAP;

/** True on phones and short landscape viewports where floating cards risk covering controls. */
export function prefersBannerTour(viewport: ViewportSize): boolean {
  return (
    viewport.width <= TOUR_MOBILE_BANNER_MAX_WIDTH ||
    viewport.height <= TOUR_MOBILE_BANNER_MAX_HEIGHT
  );
}

/** Target pixel width of the tour card for floating or docked mode, matching CSS rules. */
export function tourCardWidth(docked: boolean, viewport: ViewportSize): number {
  return Math.min(docked ? TOUR_DOCKED_WIDTH : TOUR_CARD_WIDTH, Math.max(1, viewport.width - 24));
}

/** Clamps a card's top-left corner so its full box stays inside the viewport with margin. */
function clampCardBox(
  card: { top: number; left: number },
  cardW: number,
  cardH: number,
  viewport: ViewportSize,
): { top: number; left: number } {
  const marginX = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((viewport.width - cardW) / 2)));
  const marginY = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((viewport.height - cardH) / 2)));
  const maxLeft = Math.max(marginX, viewport.width - cardW - marginX);
  const maxTop = Math.max(marginY, viewport.height - cardH - marginY);
  return {
    top: Math.round(Math.min(Math.max(marginY, card.top), maxTop)),
    left: Math.round(Math.min(Math.max(marginX, card.left), maxLeft)),
  };
}

/**
 * Re-clamps an existing non-banner layout inside `viewport` (for example, when card content grows
 * during a celebration pause or the viewport shrinks), adjusting the pointer arrow to follow.
 */
export function clampLayout(
  layout: TourLayout,
  cardW: number,
  cardH: number,
  viewport: ViewportSize,
): TourLayout {
  if (layout.placement === 'banner') return layout;
  const clamped = clampCardBox(layout.card, cardW, cardH, viewport);
  if (clamped.top === layout.card.top && clamped.left === layout.card.left) return layout;
  let arrow = layout.arrow;
  if (layout.placement === 'below' || layout.placement === 'above') {
    arrow = Math.round(
      Math.min(Math.max(20, layout.arrow - (clamped.left - layout.card.left)), Math.max(20, cardW - 20)),
    );
  } else if (layout.placement === 'left' || layout.placement === 'right') {
    arrow = Math.round(
      Math.min(Math.max(20, layout.arrow - (clamped.top - layout.card.top)), Math.max(20, cardH - 20)),
    );
  }
  return { ...layout, card: clamped, arrow };
}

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
  const clampX = (x: number) => clampCardBox({ top: 0, left: x }, cardW, cardH, viewport).left;
  const clampY = (y: number) => clampCardBox({ top: y, left: 0 }, cardW, cardH, viewport).top;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), Math.max(20, cardW - 20)));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), Math.max(20, cardH - 20)));
  const docked = (top: number, left: number, placement: Placement, arrow: number): TourLayout => {
    const card =
      placement === 'banner'
        ? { top: 0, left: 0 }
        : clampCardBox({ top, left }, cardW, cardH, viewport);
    return {
      ring,
      card,
      placement: ring || placement === 'banner' ? placement : 'corner',
      arrow: ring ? arrow : 0,
      docked: true,
    };
  };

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
    return docked(clampY(rect.bottom + TOUR_GAP), left, 'below', arrowX(left));
  }
  return docked(0, 0, 'banner', 0);
}

/** True when a card box at `card` shares area with any of the `keepClear` regions. */
function coversAny(
  card: { top: number; left: number },
  cardW: number,
  cardH: number,
  keepClear: readonly RectLike[],
): boolean {
  return keepClear.some(
    (r) =>
      card.left < r.right &&
      card.left + cardW > r.left &&
      card.top < r.bottom &&
      card.top + cardH > r.top,
  );
}

/**
 * Places the callout beside the highlighted control while staying off dialogs, side rails,
 * open ribbon panels, and the central canvas.
 *
 * `keepClear` lists the regions that stay off limits (see `TOUR_KEEP_CLEAR`). When the floating
 * position would cover one, the card first moves clear of it (see `shiftFloatingClear`) and
 * otherwise becomes the top banner, which pushes the shell down and covers nothing. The banner's
 * own push cannot flip the decision back: the pane and the manuscript span the shell's full
 * height, and the push only lowers the ribbon, which leaves less room to move the card up.
 */
export function computeLayout(
  target: RectLike | null,
  cardW: number,
  cardH: number,
  dialog: DialogBounds | null,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number | null = null,
  keepClear: readonly RectLike[] = [],
): TourLayout {
  if (prefersBannerTour(viewport)) {
    const ringTarget = dialog ? dialog.anchor : target;
    return {
      ring: ringTarget ? ringAround(ringTarget, viewport) : null,
      card: { top: 0, left: 0 },
      placement: 'banner',
      arrow: 0,
      docked: Boolean(dialog),
    };
  }

  if (dialog) return dockToDialog(dialog, cardW, cardH, viewport);

  const floating = floatingLayout(target, cardW, cardH, rightPanelRect, viewport, ribbonPanelBottom);
  if (coversAny(floating.card, cardW, cardH, keepClear)) {
    const shifted = shiftFloatingClear(
      floating,
      target,
      cardW,
      cardH,
      rightPanelRect,
      viewport,
      ribbonPanelBottom,
      keepClear,
    );
    if (shifted) return shifted;
    return { ring: floating.ring, card: { top: 0, left: 0 }, placement: 'banner', arrow: 0, docked: false };
  }
  return floating;
}

/**
 * Moves a floating card off the keep-clear regions it overlaps, or returns null when no clear
 * position exists and the caller falls back to the top banner.
 *
 * A card anchored at the bottom (above a status bar control, or in the corner) that overlaps a
 * control in the canvas, such as the canvas pill or the Impose button of an un-imposed Sheets
 * view, moves up to sit above that control while it stays below the ribbon. Otherwise a card that
 * overlaps a left-edge region (the navigation pane while ringing a left-side ribbon button in
 * Spread or Sheets view) slides right past it.
 */
function shiftFloatingClear(
  floating: TourLayout,
  target: RectLike | null,
  cardW: number,
  cardH: number,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number | null,
  keepClear: readonly RectLike[],
): TourLayout | null {
  if (
    floating.placement !== 'below' &&
    floating.placement !== 'above' &&
    floating.placement !== 'corner'
  ) {
    return null;
  }

  if (floating.placement === 'above' || floating.placement === 'corner') {
    const { left } = floating.card;
    let nextTop = floating.card.top;
    for (const r of keepClear) {
      const overlapsHorizontally = left < r.right && left + cardW > r.left;
      const overlapsVertically = nextTop < r.bottom && nextTop + cardH > r.top;
      if (overlapsHorizontally && overlapsVertically) {
        nextTop = Math.min(nextTop, Math.round(r.top - TOUR_GAP - cardH));
      }
    }
    const minTop = Math.max(TOUR_MARGIN, (ribbonPanelBottom ?? 0) + TOUR_GAP);
    const lifted = { top: nextTop, left };
    if (
      nextTop !== floating.card.top &&
      nextTop >= minTop &&
      !coversAny(lifted, cardW, cardH, keepClear)
    ) {
      return { ...floating, card: lifted };
    }
  }

  const { width: vw } = viewport;
  const marginX = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((vw - cardW) / 2)));
  const sidePanelRect =
    rightPanelRect && rightPanelRect.left >= cardW + TOUR_GAP + TOUR_MARGIN ? rightPanelRect : null;
  const maxRight = sidePanelRect
    ? Math.min(vw - marginX, Math.max(cardW + marginX * 2, sidePanelRect.left - TOUR_GAP))
    : vw - marginX;

  let nextLeft = floating.card.left;
  for (const r of keepClear) {
    const overlapsVertically = floating.card.top < r.bottom && floating.card.top + cardH > r.top;
    const overlapsHorizontally = nextLeft < r.right && nextLeft + cardW > r.left;
    if (overlapsVertically && overlapsHorizontally) {
      nextLeft = Math.max(nextLeft, Math.round(r.right + TOUR_GAP));
    }
  }
  if (nextLeft === floating.card.left || nextLeft + cardW > maxRight) return null;
  const nextCard = { top: floating.card.top, left: nextLeft };
  if (coversAny(nextCard, cardW, cardH, keepClear)) return null;
  const arrow =
    target && (floating.placement === 'below' || floating.placement === 'above')
      ? Math.round(
          Math.min(
            Math.max(20, target.left + target.width / 2 - nextLeft),
            Math.max(20, cardW - 20),
          ),
        )
      : floating.arrow;
  return { ...floating, card: nextCard, arrow };
}

function floatingLayout(
  target: RectLike | null,
  cardW: number,
  cardH: number,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number | null,
): TourLayout {
  const { width: vw, height: vh } = viewport;
  const marginX = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((vw - cardW) / 2)));
  // Only treat rightPanelRect as a side column when a floating card actually fits to its left;
  // below 640px canvas width the panel stacks at the bottom and spans the full width.
  const sidePanelRect =
    rightPanelRect && rightPanelRect.left >= cardW + TOUR_GAP + TOUR_MARGIN ? rightPanelRect : null;
  const maxRight = sidePanelRect
    ? Math.min(vw - marginX, Math.max(cardW + marginX * 2, sidePanelRect.left - TOUR_GAP))
    : vw - marginX;
  const clampX = (x: number) =>
    Math.round(Math.min(Math.max(marginX, x), Math.max(marginX, maxRight - cardW)));
  const clampY = (y: number) => clampCardBox({ top: y, left: 0 }, cardW, cardH, viewport).top;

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
        card: { top, left: clampX(target.left - TOUR_GAP - cardW) },
        placement: 'left',
        arrow: Math.round(Math.min(Math.max(20, target.top + 28 - top), Math.max(20, cardH - 20))),
        docked: false,
      };
    }
    return {
      ring,
      card: { top: clampY(vh - cardH - 42), left: clampX(TOUR_MARGIN) },
      placement: 'corner',
      arrow: 0,
      docked: false,
    };
  }

  // Target inside a right-side tool panel: sit to its left so the diff cards stay clickable.
  if (sidePanelRect && target.left >= sidePanelRect.left - 12) {
    const left = clampX(sidePanelRect.left - TOUR_GAP - cardW);
    const top = clampY(target.top + target.height / 2 - cardH / 2);
    return {
      ring,
      card: { top, left },
      placement: 'left',
      arrow: Math.round(
        Math.min(Math.max(20, target.top + target.height / 2 - top), Math.max(20, cardH - 20)),
      ),
      docked: false,
    };
  }

  const cx = target.left + target.width / 2;
  const cy = target.top + target.height / 2;
  const arrowX = (left: number) => Math.round(Math.min(Math.max(20, cx - left), Math.max(20, cardW - 20)));
  const arrowY = (top: number) => Math.round(Math.min(Math.max(20, cy - top), Math.max(20, cardH - 20)));
  const above = (): TourLayout => {
    const left = clampX(cx - cardW / 2);
    return {
      ring,
      card: { top: clampY(target.top - TOUR_GAP - cardH), left },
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
      card: { top: clampY(belowAnchor + TOUR_GAP), left },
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
      card: { top, left: clampX(target.right + TOUR_GAP) },
      placement: 'right',
      arrow: arrowY(top),
      docked: false,
    };
  }
  if (target.left - TOUR_GAP - cardW - TOUR_MARGIN >= 0) {
    const top = clampY(cy - cardH / 2);
    return {
      ring,
      card: { top, left: clampX(target.left - TOUR_GAP - cardW) },
      placement: 'left',
      arrow: arrowY(top),
      docked: false,
    };
  }
  return {
    ring,
    card: { top: clampY(vh - cardH - 38), left: clampX(TOUR_MARGIN) },
    placement: 'corner',
    arrow: 0,
    docked: false,
  };
}
