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

export type Placement = 'below' | 'above' | 'right' | 'left' | 'corner' | 'center' | 'banner';

/** Placements that face their target and carry the pointer arrow on the facing edge. */
type Side = 'below' | 'above' | 'right' | 'left';

/** The card edge that holds the arrow for each facing placement; other placements have none. */
export function arrowEdge(placement: Placement): 'top' | 'bottom' | 'left' | 'right' | null {
  switch (placement) {
    case 'below':
      return 'top';
    case 'above':
      return 'bottom';
    case 'right':
      return 'left';
    case 'left':
      return 'right';
    default:
      return null;
  }
}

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
/** Room a bottom-anchored card leaves below it for the status bar. */
const TOUR_STATUS_ROOM = 38;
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
 * A card with nothing to point at, centred in the viewport with no arrow. When the centred card
 * would cover one of `keepClear` (such as the navigation pane), it slides sideways just clear of
 * it, if the viewport leaves room.
 */
export function centerLayout(
  cardW: number,
  cardH: number,
  viewport: ViewportSize,
  keepClear: readonly RectLike[] = [],
): TourLayout {
  const centred = clampCardBox(
    { top: (viewport.height - cardH) / 2, left: (viewport.width - cardW) / 2 },
    cardW,
    cardH,
    viewport,
  );
  let card = centred;
  if (coversAny(centred, cardW, cardH, keepClear)) {
    const clear = keepClear
      .flatMap((r) => [Math.ceil(r.right + TOUR_GAP), Math.floor(r.left - TOUR_GAP - cardW)])
      .map((left) => clampCardBox({ top: centred.top, left }, cardW, cardH, viewport))
      .filter((box) => !coversAny(box, cardW, cardH, keepClear))
      .sort((a, b) => Math.abs(a.left - centred.left) - Math.abs(b.left - centred.left));
    card = clear[0] ?? centred;
  }
  return { ring: null, card, placement: 'center', arrow: 0, docked: false };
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

/** True when a card box at `card`, grown by `gap` on every side, shares area with any region. */
function coversAny(
  card: { top: number; left: number },
  cardW: number,
  cardH: number,
  keepClear: readonly RectLike[],
  gap = 0,
): boolean {
  return keepClear.some(
    (r) =>
      card.left < r.right + gap &&
      card.left + cardW > r.left - gap &&
      card.top < r.bottom + gap &&
      card.top + cardH > r.top - gap,
  );
}

function boxRect(box: Box): RectLike {
  return { ...box, right: box.left + box.width, bottom: box.top + box.height };
}

/**
 * Places the callout beside the highlighted control while staying off dialogs, side rails,
 * open ribbon panels, and the central canvas.
 *
 * `keepClear` lists the regions that stay off limits (see `TOUR_KEEP_CLEAR`); the ring around the
 * target is always off limits too. When the floating position would cover one, the card moves to
 * the nearest clear spot that still faces the target (see `shiftFloatingClear`) and only when none
 * exists becomes the top banner, which pushes the shell down and covers nothing. The banner's own
 * push cannot flip the decision back: it lowers the ribbon and the regions under it by at most its
 * height, so the room between them only shrinks.
 *
 * A target in the ribbon or the header above it keeps the card right under the ribbon, at the
 * normal gap: the card slides sideways only as far as the regions require, and its arrow stays on
 * its top edge, as close to the target as that edge allows (see `underRibbon`).
 *
 * `yieldClear` lists regions the card leaves free only while it can do so at the normal gap from
 * its target (see `keepClearForStep`): a card beside its target reads better than one pushed far
 * off it.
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
  yieldClear: readonly RectLike[] = [],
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
  const strict = floating.ring ? [...keepClear, boxRect(floating.ring)] : keepClear;
  const blocked = [...strict, ...yieldClear];
  const covers = coversAny(floating.card, cardW, cardH, blocked);
  // A corner card with a target is the fallback when no side fits as computed; a clear spot
  // beside the target, pointing at it, reads better.
  if (!covers && (!target || floating.placement !== 'corner')) return floating;
  if (target && ribbonPanelBottom !== null && target.bottom <= ribbonPanelBottom) {
    const under =
      underRibbon(target, cardW, cardH, rightPanelRect, viewport, ribbonPanelBottom, [...keepClear, ...yieldClear]) ??
      underRibbon(target, cardW, cardH, rightPanelRect, viewport, ribbonPanelBottom, keepClear);
    if (under) return under;
  }
  const shift = (regions: readonly RectLike[], reach: number) =>
    shiftFloatingClear(
      floating,
      target,
      cardW,
      cardH,
      rightPanelRect,
      viewport,
      ribbonPanelBottom,
      regions,
      reach,
    );
  const shifted =
    target && yieldClear.length > 0
      ? (shift(blocked, TOUR_GAP) ?? shift(strict, Infinity))
      : shift(blocked, Infinity);
  if (shifted) return shifted;
  if (!covers) return floating;
  return { ring: floating.ring, card: { top: 0, left: 0 }, placement: 'banner', arrow: 0, docked: false };
}

/**
 * The card for a ribbon or header target, `TOUR_GAP` under the ribbon and level with it whatever
 * the regions below: the horizontal spot nearest to centred under the target that keeps `TOUR_GAP`
 * clear of every `blocked` region, with the arrow on the top edge clamped toward the target's
 * centre. Null when no such spot exists or the card does not fit above the status bar.
 */
function underRibbon(
  target: RectLike,
  cardW: number,
  cardH: number,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number,
  blocked: readonly RectLike[],
): TourLayout | null {
  const { width: vw, height: vh } = viewport;
  const marginX = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((vw - cardW) / 2)));
  const sidePanelRect =
    rightPanelRect && rightPanelRect.left >= cardW + TOUR_GAP + TOUR_MARGIN ? rightPanelRect : null;
  const maxRight = sidePanelRect
    ? Math.min(vw - marginX, Math.max(cardW + marginX * 2, sidePanelRect.left - TOUR_GAP))
    : vw - marginX;
  const maxLeft = maxRight - cardW;
  const top = Math.ceil(ribbonPanelBottom + TOUR_GAP);
  if (maxLeft < marginX || top + cardH > vh - TOUR_STATUS_ROOM) return null;
  const clampX = (x: number) => Math.round(Math.min(Math.max(marginX, x), maxLeft));
  const cx = target.left + target.width / 2;
  const x0 = clampX(cx - cardW / 2);
  let left: number | null = null;
  // Edges are fractional in the browser; rounding away from them keeps the full gap.
  for (const x of [
    x0,
    ...blocked.flatMap((r) => [Math.ceil(r.right + TOUR_GAP), Math.floor(r.left - TOUR_GAP - cardW)]),
  ]) {
    const card = { top, left: clampX(x) };
    if (coversAny(card, cardW, cardH, blocked, TOUR_GAP)) continue;
    if (left === null || Math.abs(card.left - x0) < Math.abs(left - x0)) left = card.left;
  }
  if (left === null) return null;
  return {
    ring: ringAround(target, viewport),
    card: { top, left },
    placement: 'below',
    arrow: Math.round(Math.min(Math.max(20, cx - left), Math.max(20, cardW - 20))),
    docked: false,
  };
}

/**
 * Moves a floating card to a spot `TOUR_GAP` clear of every `blocked` region, below the open
 * ribbon panel and above the status bar, or returns null when none exists and the caller falls
 * back to the top banner.
 *
 * The search starts from the computed placement, then from below, above, right of, and left of
 * the target. From each start the card first slides along one axis, either way, to just past a
 * blocking edge, such as above the canvas pill; the first start with a clear slide wins, and the
 * shortest slide within it. Only when no single slide clears does the search combine a horizontal
 * and a vertical one.
 *
 * With a target, a spot counts only while the card still faces it from its start's side: the
 * arrow, held 20px inside the facing edge, lands on the ring, and the card moved at most `reach`
 * away from the target. A slide that leaves the card diagonal to the target, or level with it but
 * past its end, would point the arrow at nothing.
 */
function shiftFloatingClear(
  floating: TourLayout,
  target: RectLike | null,
  cardW: number,
  cardH: number,
  rightPanelRect: RectLike | null,
  viewport: ViewportSize,
  ribbonPanelBottom: number | null,
  blocked: readonly RectLike[],
  reach: number,
): TourLayout | null {
  const { width: vw, height: vh } = viewport;
  const marginX = Math.min(TOUR_MARGIN, Math.max(0, Math.floor((vw - cardW) / 2)));
  const sidePanelRect =
    rightPanelRect && rightPanelRect.left >= cardW + TOUR_GAP + TOUR_MARGIN ? rightPanelRect : null;
  const maxRight = sidePanelRect
    ? Math.min(vw - marginX, Math.max(cardW + marginX * 2, sidePanelRect.left - TOUR_GAP))
    : vw - marginX;
  const minLeft = marginX;
  const maxLeft = maxRight - cardW;
  const minTop = Math.max(TOUR_MARGIN, (ribbonPanelBottom ?? 0) + TOUR_GAP);
  const maxTop = vh - TOUR_STATUS_ROOM - cardH;
  if (maxLeft < minLeft || maxTop < minTop) return null;
  const clampX = (x: number) => Math.round(Math.min(Math.max(minLeft, x), maxLeft));
  const clampY = (y: number) => Math.round(Math.min(Math.max(minTop, y), maxTop));

  type Start = { card: { top: number; left: number }; side: Side | null };
  const starts: Start[] = target
    ? [
        { side: 'below', card: { top: target.bottom + TOUR_GAP, left: target.left + target.width / 2 - cardW / 2 } },
        { side: 'above', card: { top: target.top - TOUR_GAP - cardH, left: target.left + target.width / 2 - cardW / 2 } },
        { side: 'right', card: { top: target.top + target.height / 2 - cardH / 2, left: target.right + TOUR_GAP } },
        { side: 'left', card: { top: target.top + target.height / 2 - cardH / 2, left: target.left - TOUR_GAP - cardW } },
      ]
    : [];
  if (!target) starts.push({ card: floating.card, side: null });
  else if (arrowEdge(floating.placement)) starts.unshift({ card: floating.card, side: floating.placement as Side });
  // Edges are fractional in the browser; rounding away from them keeps the full gap.
  const xs = blocked
    .flatMap((r) => [Math.ceil(r.right + TOUR_GAP), Math.floor(r.left - TOUR_GAP - cardW)])
    .map(clampX);
  const ys = blocked
    .flatMap((r) => [Math.ceil(r.bottom + TOUR_GAP), Math.floor(r.top - TOUR_GAP - cardH)])
    .map(clampY);

  const ring = floating.ring ? boxRect(floating.ring) : null;
  const cx = target ? target.left + target.width / 2 : 0;
  const cy = target ? target.top + target.height / 2 : 0;
  const arrowFor = (side: Side, card: { top: number; left: number }) =>
    side === 'below' || side === 'above'
      ? Math.round(Math.min(Math.max(20, cx - card.left), Math.max(20, cardW - 20)))
      : Math.round(Math.min(Math.max(20, cy - card.top), Math.max(20, cardH - 20)));
  /** The card sits on `side` of the target, no more than `reach` past its start, arrow on the ring. */
  const faces = (side: Side, card: { top: number; left: number }, x0: number, y0: number) => {
    if (!target || !ring) return false;
    const arrow = arrowFor(side, card);
    switch (side) {
      case 'below':
        return card.top >= ring.bottom && card.top - y0 <= reach && inside(card.left + arrow, ring.left, ring.right);
      case 'above':
        return card.top + cardH <= ring.top && y0 - card.top <= reach && inside(card.left + arrow, ring.left, ring.right);
      case 'right':
        return card.left >= ring.right && card.left - x0 <= reach && inside(card.top + arrow, ring.top, ring.bottom);
      case 'left':
        return card.left + cardW <= ring.left && x0 - card.left <= reach && inside(card.top + arrow, ring.top, ring.bottom);
    }
  };

  const nearestClear = (
    moves: (x0: number, y0: number) => Array<{ top: number; left: number }>,
  ): { card: { top: number; left: number }; side: Side | null } | null => {
    for (const start of starts) {
      const x0 = clampX(start.card.left);
      const y0 = clampY(start.card.top);
      let best: { top: number; left: number } | null = null;
      let bestDistance = Infinity;
      for (const card of moves(x0, y0)) {
        const distance = Math.abs(card.left - x0) + Math.abs(card.top - y0);
        if (
          distance < bestDistance &&
          (start.side === null || faces(start.side, card, x0, y0)) &&
          !coversAny(card, cardW, cardH, blocked, TOUR_GAP)
        ) {
          best = card;
          bestDistance = distance;
        }
      }
      if (best) return { card: best, side: start.side };
    }
    return null;
  };
  const found =
    nearestClear((x0, y0) => [
      { top: y0, left: x0 },
      ...xs.map((left) => ({ top: y0, left })),
      ...ys.map((top) => ({ top, left: x0 })),
    ]) ?? nearestClear(() => xs.flatMap((left) => ys.map((top) => ({ top, left }))));
  if (!found) return null;
  if (!found.side) return { ...floating, card: found.card };
  return { ...floating, card: found.card, placement: found.side, arrow: arrowFor(found.side, found.card) };
}

function inside(x: number, from: number, to: number): boolean {
  return x >= from && x <= to;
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
      card: { top: clampY(vh - cardH - TOUR_STATUS_ROOM), left: clampX(maxRight - cardW) },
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

  // Target inside a side/center tool panel: sit to its left when room fits there, otherwise to its
  // right so the diff cards stay clear and clickable.
  if (
    rightPanelRect &&
    target.left >= rightPanelRect.left - 12 &&
    target.right <= rightPanelRect.right + 12
  ) {
    if (sidePanelRect) {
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
    if (rightPanelRect.right + TOUR_GAP + cardW + TOUR_MARGIN <= vw) {
      const left = clampX(rightPanelRect.right + TOUR_GAP);
      const top = clampY(target.top + target.height / 2 - cardH / 2);
      return {
        ring,
        card: { top, left },
        placement: 'right',
        arrow: Math.round(
          Math.min(Math.max(20, target.top + target.height / 2 - top), Math.max(20, cardH - 20)),
        ),
        docked: false,
      };
    }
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
    card: { top: clampY(vh - cardH - TOUR_STATUS_ROOM), left: clampX(TOUR_MARGIN) },
    placement: 'corner',
    arrow: 0,
    docked: false,
  };
}
