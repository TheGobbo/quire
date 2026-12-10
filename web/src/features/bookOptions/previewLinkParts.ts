import type { AccentTargets } from '@/client/types';
import { ACCENT_TARGET_LINKS, type BookPreviewLink } from './bookOptionsModel';
import type { TypeStyle } from './previewType';

export type AccentTarget = keyof AccentTargets;

/** A rectangle in page millimetres; the spread starts at the left trim edge. */
export interface MmBox {
  x: number;
  y: number;
  w: number;
  h: number;
}

/**
 * Paint of a printed mark. `ink` and `muted` are the paper inks; an accent target prints in the
 * accent ink while that target is on.
 */
export type MarkInk = 'ink' | 'muted' | { accent: AccentTarget };

export type Mark =
  | {
      k: 'text';
      x: number;
      y: number;
      text: string;
      sizeMm: number;
      type?: TypeStyle;
      ink: MarkInk;
      anchor?: 'start' | 'middle' | 'end';
    }
  | {
      /** A justified line of words; lead-in words take `leadType`. */
      k: 'line';
      x: number;
      y: number;
      width: number;
      sizeMm: number;
      words: ReadonlyArray<{ text: string; lead: boolean }>;
      leadType: TypeStyle;
      /** The paragraph's last line, set ragged instead of justified. */
      last: boolean;
    }
  | { k: 'bar'; box: MmBox }
  | { k: 'rule'; x1: number; x2: number; y: number; widthMm: number; ink: MarkInk; testId?: string }
  | { k: 'dotted'; box: MmBox }
  | { k: 'uiLabel'; x: number; y: number; text: string }
  | {
      k: 'art';
      role: 'heading' | 'scene';
      box: MmBox;
      opacity: number;
      align: 'start' | 'center' | 'end';
    }
  | {
      k: 'woodcut';
      box: MmBox;
      letter: string;
    }
  | {
      k: 'group';
      testId?: string;
      data?: Record<string, string | number>;
      /** Vertical glide in mm, animated when it changes. */
      glideY?: number;
      /** Clip children to this box. */
      clip?: MmBox;
      children: Mark[];
    };

export type PartKind =
  /** A printed part: dashed ring while linked. */
  | 'ring'
  /** Where a part would print while its setting is off: dotted ring while linked. */
  | 'ghost'
  /** A space: tinted band with a caliper while linked. */
  | 'band'
  /** A whole page or the paper: solid outline while linked. */
  | 'page';

export interface PreviewPart {
  link: BookPreviewLink;
  kind: PartKind;
  box: MmBox;
  /** Accent target this part prints in, so ink and `Apply to` links light it. */
  accent?: AccentTarget;
  /** Glide offset in mm shared with the marks the part belongs to. */
  glideY?: number;
  /** Highlight only; the part takes no clicks (it sits over another part's hit area). */
  noHit?: boolean;
}

/** Drop-cap alignment guides: the cap line of line 1, the baseline of line N, and the gap. */
export interface CapGuides {
  capTop: number;
  baseline: number;
  x: number;
  w: number;
  gapX: number;
  gapW: number;
  glideY: number;
}

/** A truthful note under the figure when a setting pushes the page past what fits. */
export type PreviewNoteKey = 'openerFull' | 'titleWide' | 'headWide';

export interface PreviewViewModel {
  marks: Mark[];
  parts: PreviewPart[];
  capGuides: CapGuides | null;
  notes: PreviewNoteKey[];
}

/**
 * Whether `part` lights for the linked control. Hovering the ink lights every part the ink
 * prints on; an `Apply to` chip lights its target's parts whether or not the target is on, so a
 * chip shows what it would change before it is pressed.
 */
export function isPartLinked(
  part: PreviewPart,
  linked: BookPreviewLink | null,
  inkTargets: AccentTargets | null,
): boolean {
  if (!linked) return false;
  if (part.link === linked) return true;
  if (!part.accent) return false;
  if (linked === 'accentInk') return Boolean(inkTargets?.[part.accent]);
  return linked in ACCENT_TARGET_LINKS
    ? ACCENT_TARGET_LINKS[linked as keyof typeof ACCENT_TARGET_LINKS] === part.accent
    : false;
}

/** Whether a view model draws any part the linked control would light. */
export function viewShowsLink(
  model: PreviewViewModel,
  link: BookPreviewLink,
  inkTargets: AccentTargets | null,
): boolean {
  return (
    model.parts.some((p) => isPartLinked(p, link, inkTargets)) ||
    (link === 'dropCap' && model.capGuides !== null)
  );
}

/**
 * The other spread view to outline while a hovered control changes only parts that view draws,
 * or `null` when the current view shows them (or neither does).
 */
export function offViewForLink<V extends string>(
  link: BookPreviewLink | null,
  current: { view: V; model: PreviewViewModel | null },
  other: { view: V; model: PreviewViewModel | null },
  inkTargets: AccentTargets | null,
): V | null {
  if (!link || !current.model || !other.model) return null;
  if (viewShowsLink(current.model, link, inkTargets)) return null;
  return viewShowsLink(other.model, link, inkTargets) ? other.view : null;
}

/** Resolves a mark's paint against the accent ink and its targets. */
export function inkFill(
  ink: MarkInk,
  accent: string | null,
  targets: AccentTargets,
  paper: { ink: string; muted: string },
): string {
  if (ink === 'ink') return paper.ink;
  if (ink === 'muted') return paper.muted;
  return accent && targets[ink.accent] ? accent : paper.ink;
}
