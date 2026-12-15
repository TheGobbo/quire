type Box = Pick<DOMRectReadOnly, 'left' | 'top' | 'right' | 'bottom'>;

export interface TipAnchor {
  rect: Box;
  text: string;
  preferAbove: boolean;
  fromTouch: boolean;
  bottomBar?: boolean;
  actions: Box[];
  previews: Box[];
}

const EDGE_PAD = 8;
const GAP = 7;
const TOUCH_GAP = 16;

/** Prefer an adjacent vertical slot and keep the entire measured tip in view. */
export function placeTip(
  { rect, preferAbove, fromTouch, bottomBar, actions, previews }: TipAnchor,
  width: number,
  height: number,
  viewportWidth: number,
  viewportHeight: number,
) {
  const gap = fromTouch ? TOUCH_GAP : GAP;
  const padX = Math.min(EDGE_PAD, Math.max(0, Math.floor((viewportWidth - width) / 2)));
  const padY = Math.min(EDGE_PAD, Math.max(0, Math.floor((viewportHeight - height) / 2)));
  const maxLeft = viewportWidth - width - padX;
  const maxTop = viewportHeight - height - padY;
  const center = (rect.left + rect.right - width) / 2;
  // A hint beside a wrapped group can obscure its next row. Use a nearby group edge
  // only if the hint would straddle it. A tall side rail cannot pull a tip to its ends.
  let above = rect.top - gap - height;
  let below = rect.bottom + gap;
  let { left, right } = rect;
  for (const box of previews) {
    if (box.bottom <= rect.top || box.top >= rect.bottom) continue;
    if (rect.right > rect.left && box.left <= rect.left && box.right >= rect.right) {
      if (box.top < rect.top - gap && box.top >= rect.top - gap - height) {
        above = Math.min(above, box.top - gap - height);
      }
      if (box.bottom > rect.bottom + gap && box.bottom <= rect.bottom + gap + height) {
        below = Math.max(below, box.bottom + gap);
      }
    }
    if (box.left < rect.left && box.left >= rect.left - width) left = Math.min(left, box.left);
    if (box.right > rect.right && box.right <= rect.right + width) right = Math.max(right, box.right);
  }
  const clampLeft = (x: number) => Math.round(Math.max(padX, Math.min(maxLeft, x)));
  if (bottomBar) {
    // A pager can sit just above the status bar, with one or more notices above it.
    // Lift only as far as needed in the hint's actual column.
    const x = clampLeft(center);
    for (const box of [...actions].sort((a, b) => b.top - a.top)) {
      if (box.left >= x + width || box.right <= x || box.top >= above + height || box.bottom <= above) continue;
      above = box.top - gap - height;
    }
  }
  const candidate = (x: number, y: number) => {
    const left = clampLeft(x);
    const top = Math.round(Math.max(padY, Math.min(maxTop, y)));
    const overlap = (box: Box) =>
      Math.max(0, Math.min(left + width, box.right) - Math.max(left, box.left)) *
      Math.max(0, Math.min(top + height, box.bottom) - Math.max(top, box.top));
    return {
      left,
      top,
      covered: actions.reduce((area, box) => area + overlap(box), 0),
      trigger: overlap(rect),
      watched: previews.reduce((area, box) => area + overlap(box), 0),
      fits: y >= padY && y <= maxTop,
    };
  };

  // A clear natural position wins. Only consider a side when neither vertical slot is clear.
  const first = candidate(center, preferAbove ? above : below);
  if (first.fits && !first.covered && !first.watched) return first;
  const second = candidate(center, preferAbove ? below : above);
  if (second.fits && !second.covered && !second.watched) return second;
  const choices = [first, second];
  if (rect.right > rect.left) {
    const middle = (rect.top + rect.bottom - height) / 2;
    choices.push(candidate(right + gap, middle), candidate(left - gap - width, middle));
  }

  // On a short screen both sides may be obstructed. Keep the tip readable, then minimize
  // coverage of the trigger and actions before the preview. Stable ties keep the requested side.
  return choices.sort((a, b) =>
    a.covered - b.covered ||
    a.trigger - b.trigger ||
    a.watched - b.watched ||
    Number(b.fits) - Number(a.fits),
  )[0];
}
