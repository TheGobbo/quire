import { type ComponentType, lazy, type LazyExoticComponent } from 'react';
import type { MessageKey } from '@/i18n';
import type { RightToolPanel } from '@/state/studioStore';

/** A proofing tool that opens the Review panel beside the Text view. */
export type ProofingTool = NonNullable<RightToolPanel>;

/** What `EditReviewPanel` hands every tool body, in the desktop column or the phone sheet. */
export interface ProofingReviewBodyProps<T extends ProofingTool = ProofingTool> {
  tool: T;
  onClose: () => void;
  /** Phone full-sheet layout: header is owned by `QSheet`, Rule Line drills into Rules view, row taps peek. */
  phoneMode?: boolean;
  /** When `phoneMode` is true, renders the Rules sub-view inside the sheet body while keeping the same pinned footer. */
  rulesView?: boolean;
  /** Opens the Rules sub-view from the 44px Rule Line button in `phoneMode`. */
  onOpenRules?: () => void;
  /** External rescan counter bumped by the phone `QSheet` header Rescan button. */
  rescanRequest?: number;
  /** Reports a rescan of existing results so the phone `QSheet` header Rescan button shows a spinner. */
  onScanPendingChange?: (pending: boolean) => void;
  /** Initial expanded group node IDs restored across phone peek/return. */
  initialOpenNodes?: ReadonlySet<number> | null;
  /** Notifies parent when expanded group node IDs change (preserved across phone peek/return). */
  onOpenNodesChange?: (nodes: ReadonlySet<number>) => void;
  /** Called in `phoneMode` after jumping to a match/draft so the sheet steps aside into the Return bar. */
  onJumpPeek?: () => void;
}

interface ProofingToolEntry<T extends ProofingTool> {
  /** Panel title and phone Return bar label. */
  titleKey: MessageKey;
  /** Rules and query controls at the top of `LeftPane`. */
  RulesPane: LazyExoticComponent<ComponentType<{ tool: T }>>;
  /** Review list mounted inside `EditReviewPanel`. */
  ReviewBody: LazyExoticComponent<ComponentType<ProofingReviewBodyProps<T>>>;
}

const TextDiffRulesPane = lazy(() =>
  import('./EditRulesPane').then((m) => ({ default: m.EditRulesPane })),
);
const TextDiffReviewBody = lazy(() =>
  import('./TextDiffReviewBody').then((m) => ({ default: m.TextDiffReviewBody })),
);
const SplitRulesPane = lazy(() =>
  import('@/features/splitChapters/SplitRulesPane').then((m) => ({ default: m.SplitRulesPane })),
);
const SplitChaptersReviewBody = lazy(() =>
  import('@/features/splitChapters/SplitChaptersReviewBody').then((m) => ({
    default: m.SplitChaptersReviewBody,
  })),
);

/**
 * One entry per proofing tool. This module loads with the Studio, so entries hold only titles and
 * lazy chunks; the panel's icons and test ids live in `PROOFING_CHROME` inside the Review chunk.
 */
const PROOFING_TOOLS: { [T in ProofingTool]: ProofingToolEntry<T> } = {
  smart: { titleKey: 'edit.smartTypography', RulesPane: TextDiffRulesPane, ReviewBody: TextDiffReviewBody },
  find: { titleKey: 'edit.findReplace', RulesPane: TextDiffRulesPane, ReviewBody: TextDiffReviewBody },
  chapters: { titleKey: 'chapterSplit.title', RulesPane: SplitRulesPane, ReviewBody: SplitChaptersReviewBody },
};

/** Keeps the entry's components typed for `tool`, so `<entry.ReviewBody tool={tool} />` checks. */
export function proofingTool<T extends ProofingTool>(tool: T): ProofingToolEntry<T> {
  return PROOFING_TOOLS[tool];
}
