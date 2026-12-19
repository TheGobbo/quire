import type { CanvasViewMode, RibbonTabId, StudioState } from './types';

/** Each working tab owns one canvas view, and each view one tab. File leaves the view alone. */
export const TAB_VIEW = {
  manuscript: 'edit',
  design: 'spread',
  print: 'imposed',
} as const satisfies Record<Exclude<RibbonTabId, 'file'>, CanvasViewMode>;

export const VIEW_TAB = {
  edit: 'manuscript',
  spread: 'design',
  imposed: 'print',
} as const satisfies Record<CanvasViewMode, Exclude<RibbonTabId, 'file'>>;

/**
 * Whether `tab` can be selected. File always can, so the asset library and the bookshelf stay
 * reachable with no book open. An imported PDF cannot edit or typeset, so it keeps only Print.
 */
export function ribbonTabEnabled(
  tab: RibbonTabId,
  s: Pick<StudioState, 'structure' | 'capabilities'>,
): boolean {
  if (tab === 'file') return true;
  if (!s.structure) return false;
  switch (tab) {
    case 'manuscript':
      return s.capabilities.can_edit_structure && s.capabilities.can_edit_text;
    case 'design':
      return s.capabilities.can_typeset;
    case 'print':
      return s.capabilities.can_impose;
  }
}
