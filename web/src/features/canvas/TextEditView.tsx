import {
  ArrowUp,
  ArrowDown,
  AlignCenter,
  AlignLeft,
  AlignRight,
  Check,
  Image as ImageIcon,
  Link2,
  Pencil,
  Trash2,
  TriangleAlert,
  Undo2,
  X,
} from '@/ui/icons';
import {
  type Dispatch,
  memo,
  type ReactNode,
  type RefObject,
  type SetStateAction,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from 'react';
import { createPortal, flushSync } from 'react-dom';
import type {
  BlockAlignPatch,
  EditBlockOptions,
  EditBlockResult,
  ImageDiagnostic,
  PlainSpanKind,
  ReadableBlock,
  SplitPoint,
  TextFormat,
} from '@/client/types';
import { detectVisitorPlatform } from '@/features/panels/visitorPlatform';
import type { ParagraphPractice } from '@/features/tutorial/useParagraphPractice';
import { TextChangeMarks } from '@/features/tutorial/TextChangeMarks';
import { type MessageKey, numberFormat, type Translate, useI18n } from '@/i18n';
import { blockEnd, firstBlock } from '@/state/store/chapterWindow';
import { remapDeletedBlockKey } from '@/state/store/runtimeHelpers';
import { draftLostTarget } from '@/state/store/textWrites';
import type { EditTextMark, TextDraft } from '@/state/store/types';
import { findNodeSummary } from '@/state/structureTree';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import {
  modalDialogOpen,
  QButton,
  QCheckbox,
  type CheckboxMeta,
  useRangeSelection,
  QTextarea,
  scrollElementIntoContainer,
  useCoarsePointer,
  usePhoneLayout,
} from '@/ui';
import { BlockActions, type RepairAction } from './BlockActions';
import studioStyles from '@/components/studio.module.css';
import { CanvasPill, PillDivider } from './CanvasPill';
import { useFindTarget } from './useFindTarget';
import { ChapterStepper } from './ChapterStepper';
import { ChapterSeamBottom, ChapterSeamTop } from './ChapterSeam';
import { DraftRecovery } from './DraftRecovery';
import { InlineRuns } from './InlineRuns';
import { parseDraftKey } from './readingSync';
import {
  getPhoneKeyBarHostSnapshot,
  setPhoneKeyBarHostEl,
  subscribePhoneKeyBarHost,
} from './phoneKeyBarHost';
import { preformattedEditFormat, preformattedEditorText } from './preformattedText';
import { alignAttr, CaptionRuns, headingClass, ReadOnlyBlockContent } from './ReadOnlyBlockContent';
import {
  chapterHasCjk,
  findRichInlineKinds,
  findTouchedPlainSpans,
  browserCjkHintSignature,
} from './textViewCues';
import { ChapterTitleHeading, DividerSlip, TitleSlip } from './TitleSlip';
import styles from './TextEditView.module.css';

export { setPhoneKeyBarHostEl };

const EDITABLE_KINDS = new Set(['paragraph', 'heading', 'preformatted']);

type MarkupToolId = 'b' | 'i' | 'sup' | 'sub' | 'br' | 'fn' | 'ruby';

interface MarkupToolDef {
  id: MarkupToolId;
  face: string;
  label: string;
  tip: string;
}

function MarkupFormatButtons({
  tools,
  effectiveFormat,
  isDirty,
  hasActiveSelection,
  dirtyTip,
  rubyNeedsSelTip,
  nodeId,
  blockIndex,
  onTrigger,
}: {
  tools: readonly MarkupToolDef[];
  effectiveFormat: TextFormat;
  isDirty: boolean;
  hasActiveSelection: boolean;
  dirtyTip: string;
  rubyNeedsSelTip: string;
  nodeId: number;
  blockIndex: number;
  onTrigger: (tool: MarkupToolId) => void;
}) {
  return (
    <>
      {tools.map((tool) => {
        const rubyNeedsSel =
          tool.id === 'ruby' && effectiveFormat === 'markup' && !hasActiveSelection;
        const disabled = (effectiveFormat === 'plain' && isDirty) || rubyNeedsSel;
        const tip =
          effectiveFormat === 'plain' && isDirty
            ? dirtyTip
            : rubyNeedsSel
              ? rubyNeedsSelTip
              : tool.tip;
        return (
          <QButton
            key={tool.id}
            variant="ghost"
            size="xs"
            disabled={disabled}
            ariaLabel={tool.label}
            title={tip}
            testId={`block-fmt-${tool.id}-${nodeId}-${blockIndex}`}
            onClick={() => onTrigger(tool.id)}
          >
            <span
              className={
                tool.id === 'b'
                  ? styles.fmtBold
                  : tool.id === 'i'
                    ? styles.fmtItalic
                    : undefined
              }
            >
              {tool.face}
            </span>
          </QButton>
        );
      })}
    </>
  );
}

const BLOCK_KIND_KEYS: Record<string, MessageKey> = {
  paragraph: 'edit.blockKind.paragraph',
  heading: 'edit.blockKind.heading',
  preformatted: 'edit.blockKind.preformatted',
};

const SPAN_KIND_KEYS: Record<PlainSpanKind, MessageKey> = {
  footnote: 'edit.richInline.footnote',
  ruby: 'edit.richInline.ruby',
  line_break: 'edit.richInline.lineBreak',
};

/**
 * The format a block edits in and its unedited editor text in that format. `picked` is the
 * format the writer chose for this block, if any. Preformatted text follows
 * `preformattedEditFormat`, and in markup shows its lines as newlines.
 */
function blockEditBaseline(
  block: ReadableBlock,
  picked: TextFormat | undefined,
  defaultFormat: TextFormat,
): { format: TextFormat; markupBaseline: string; baseline: string } {
  const isPreformatted = block.kind === 'preformatted';
  const format: TextFormat = isPreformatted
    ? preformattedEditFormat(block, picked)
    : (picked ?? defaultFormat);
  const markup = block.markup ?? block.text;
  const markupBaseline = isPreformatted ? preformattedEditorText(markup) : markup;
  return { format, markupBaseline, baseline: format === 'markup' ? markupBaseline : block.text };
}

/** Computes the scroll offset placing `blockIndex` cleanly below the top padding, or null if unloaded. */
function computeSyncedBlockTop(stage: HTMLDivElement, blockIndex: number): number | null {
  if (blockIndex <= 0) return 0;
  const el = stage.querySelector<HTMLElement>(`[data-block-index="${blockIndex}"]`);
  if (!el) return null;
  const stageRect = stage.getBoundingClientRect();
  const elRect = el.getBoundingClientRect();
  return Math.max(0, elRect.top - stageRect.top + stage.scrollTop - 16);
}

/** Renders a translated template with its one `{slot}` placeholder filled by bold text. */
function withStrong(template: string, slot: string, strong: string) {
  const [before, after = ''] = template.split(`{${slot}}`);
  return (
    <>
      {before}
      <strong>{strong}</strong>
      {after}
    </>
  );
}

/** Formats a short feature list using the active locale's conjunction list style. */
function formatFeatureList(items: string[], locale: string): string {
  if (items.length <= 1) return items[0] ?? '';
  try {
    return new Intl.ListFormat(locale, { style: 'long', type: 'conjunction' }).format(items);
  } catch {
    return items.join(', ');
  }
}

function ParagraphHint({ practice }: { practice: ParagraphPractice }) {
  const { t } = useI18n();
  const touch = useCoarsePointer();
  const wrong = practice.phase === 'wrong';
  const shortcut = t(detectVisitorPlatform()?.startsWith('macos') ? 'tutorial.undoMac' : 'tutorial.undo');
  return (
    <div className={styles.msMarkerTag} id="tutorial-edit-hint">
      <span role="status">
        {practice.marker
          ? withStrong(t(wrong ? 'tutorial.wrongEdit' : 'edit.removeMeHint'), 'marker',
              t('tutorial.literal', { text: practice.marker }))
          : t(wrong ? 'tutorial.step.edit.title' : 'common.apply')}
        {!touch && <> {t('tutorial.editUndo', { shortcut })}</>}
      </span>
      {wrong && (
        <QButton
          size="xs"
          testId="tutorial-restore-paragraph"
          tutorialTarget="tutorial-restore-paragraph"
          icon={<Undo2 size={14} />}
          onClick={practice.restore}
        >
          {t('tutorial.restoreParagraph')}
        </QButton>
      )}
    </div>
  );
}

interface BlockCardProps {
  nodeId: number;
  stateVersion: number | undefined;
  block: ReadableBlock;
  draft: TextDraft | undefined;
  detached: boolean;
  saving: TextDraft | undefined;
  blockError: string | null;
  isExplicitlyActive: boolean;
  formatOverride: TextFormat | undefined;
  defaultFormat: TextFormat;
  showPlainEnterError: boolean;
  hasActiveSelection: boolean;
  mobileFormatOpen: boolean;
  phoneKeyBarHost: HTMLElement | null;
  isSelected: boolean;
  isFocused: boolean;
  isKeptWithNext: boolean;
  blockMarks: readonly EditTextMark[] | undefined;
  imageItem: ImageDiagnostic | undefined;
  bookDir: 'ltr' | 'rtl';
  sceneBreakGlyph: string;
  footnoteLabel: string;
  isPhone: boolean;
  practice?: ParagraphPractice;
  hasAnyDraft: boolean;
  structuralBusy: boolean;
  deleting: boolean;
  markupTools: readonly MarkupToolDef[];
  stageRef: RefObject<HTMLDivElement | null>;
  storeApi: ReturnType<typeof useStudioStoreApi>;
  t: Translate;
  locale: string;
  onOpenEditor: (nodeId: number, blockIndex: number) => void;
  onToggleSelect: (nodeId: number, blockIndex: number, checked: boolean, meta?: CheckboxMeta) => void;
  onToggleKeepWithNext: (nodeId: number, blockIndex: number) => Promise<void>;
  maxTitleChars: number;
  canTypeset: boolean;
  selecting: boolean;
  onSplitChapter: (point: SplitPoint) => Promise<void>;
  onDeleteBlock: (nodeId: number, blockIndex: number) => void;
  onOpenImages: (open: boolean, focusAssetId?: string | null, focusOccurrenceKey?: string) => void;
  onMarkClick: (key: string) => void;
  onSetTextDraft: (key: string, draft: TextDraft | string | null) => void;
  onClearBlockError: (key: string) => void;
  onEditBlock: (
    nodeId: number,
    blockIndex: number,
    patch: string | EditBlockOptions,
  ) => Promise<EditBlockResult | null>;
  onSetActiveBlockKey: Dispatch<SetStateAction<string | null>>;
  onSetBlockFormatOverrides: Dispatch<SetStateAction<Record<string, TextFormat>>>;
  onSetPlainEnterErrorKey: Dispatch<SetStateAction<string | null>>;
  onSetSelectionState: Dispatch<SetStateAction<{ key: string; hasSelection: boolean }>>;
  onSetMobileFormatOpenKey: Dispatch<SetStateAction<string | null>>;
}

const BlockCard = memo(function BlockCard({
  nodeId,
  stateVersion,
  block,
  draft,
  detached,
  saving,
  blockError,
  isExplicitlyActive,
  formatOverride,
  defaultFormat,
  showPlainEnterError,
  hasActiveSelection,
  mobileFormatOpen,
  phoneKeyBarHost,
  isSelected,
  isFocused,
  isKeptWithNext,
  blockMarks,
  imageItem,
  bookDir,
  sceneBreakGlyph,
  footnoteLabel,
  isPhone,
  practice,
  hasAnyDraft,
  structuralBusy,
  deleting,
  markupTools,
  stageRef,
  storeApi,
  t,
  locale,
  onOpenEditor,
  onToggleSelect,
  onToggleKeepWithNext,
  maxTitleChars,
  canTypeset,
  selecting,
  onSplitChapter,
  onDeleteBlock,
  onOpenImages,
  onMarkClick,
  onSetTextDraft,
  onClearBlockError,
  onEditBlock,
  onSetActiveBlockKey,
  onSetBlockFormatOverrides,
  onSetPlainEnterErrorKey,
  onSetSelectionState,
  onSetMobileFormatOpenKey,
}: BlockCardProps) {
  const draftKey = `${nodeId}:${block.index}`;
  const blockNumber = numberFormat(locale, 0).format(block.index + 1);
  const isEditable = !detached && EDITABLE_KINDS.has(block.kind);
  // The core keeps no alignment for preformatted text, so its editor has no format
  // or alignment switches.
  const isPreformatted = block.kind === 'preformatted';
  const {
    format: effectiveFormat,
    markupBaseline,
    baseline,
  } = blockEditBaseline(block, draft?.format ?? formatOverride, defaultFormat);
  const draftValue = draft ? draft.value : baseline;
  // A refreshed paragraph can equal an unacknowledged draft. Keep Apply and Discard
  // available until the user resolves it, just as the navigation guard does.
  const isDirty = draft !== undefined;
  const submitted = saving?.value === draftValue && saving.format === effectiveFormat;
  const showHint = practice?.phase === 'remove' || practice?.phase === 'wrong';
  const isActive =
    isEditable &&
    (isExplicitlyActive || isDirty || blockError !== null || showPlainEnterError || Boolean(practice));

  const assetId = block.kind === 'image' ? block.asset_id?.trim() || null : null;
  const imageOcc = imageItem?.occurrences?.find((occ) => occ.occurrence_key === draftKey);
  const effectiveImageOverride = imageOcc?.caption_override ?? imageItem?.caption_override ?? null;
  const parsedImage =
    block.kind === 'image'
      ? {
          assetId,
          caption:
            block.caption?.trim() ||
            (effectiveImageOverride === null ? block.alt?.trim() : null) ||
            null,
        }
      : null;
  const imagePlacement = imageItem?.placement ?? 'inline';
  const keepWithNextBlockedTip =
    imagePlacement === 'full_page_plate'
      ? t('edit.keepWithNextPlateTip')
      : imagePlacement === 'hidden'
        ? t('edit.keepWithNextHiddenTip')
        : null;
  const keptWithNext = isKeptWithNext && keepWithNextBlockedTip === null;
  const editor = useRef<HTMLTextAreaElement | null>(null);
  const [splitOffset, setSplitOffset] = useState<number | null>(null);
  const editorRef = useCallback((field: HTMLTextAreaElement | null) => {
    editor.current = field;
    practice?.inputRef(field);
  }, [practice]);
  const busy = structuralBusy || deleting || Boolean(saving);
  const splitTip = !isActive || block.kind !== 'paragraph' ? undefined
    : effectiveFormat !== 'plain' ? t('edit.splitPlainTip')
    : splitOffset === null ? t('edit.splitCursorTip') : null;
  const repair = async (action: RepairAction) => {
    const state = storeApi.getState();
    if (stateVersion === undefined) return;
    let ok: boolean;
    if (action === 'split') {
      if (splitOffset === null || splitTip !== null) return;
      ok = await state.splitParagraph(nodeId, block.index, splitOffset, stateVersion);
    } else if (action === 'join') {
      ok = await state.joinParagraph(nodeId, block.index, stateVersion);
    } else {
      ok = await state.moveFigure(nodeId, block.index, action, stateVersion);
    }
    if (!ok || state.projectGen !== storeApi.getState().projectGen) return;
    const prefix = `${nodeId}:`;
    const clearMovedKey = (key: string | null) => key?.startsWith(prefix) ? null : key;
    onSetActiveBlockKey(clearMovedKey);
    onSetBlockFormatOverrides((overrides) => Object.fromEntries(
      Object.entries(overrides).filter(([key]) => !key.startsWith(prefix)),
    ));
    onSetPlainEnterErrorKey(clearMovedKey);

    const target = storeApi.getState().focusedBlock;
    if (target?.nodeId !== nodeId || target.token === state.focusedBlock?.token) return;
    requestAnimationFrame(() => {
      const now = storeApi.getState();
      if (document.activeElement !== document.body || modalDialogOpen() || now.activeModal ||
          now.projectGen !== state.projectGen || now.focusedBlock?.token !== target.token ||
          now.activeChapter?.node_id !== nodeId || now.canvasView !== 'edit') return;
      const stage = document.querySelector<HTMLElement>('[data-text-canvas]');
      const card = stage?.querySelector<HTMLElement>(`[data-block-index="${target.blockIndex}"]`);
      if (action === 'up' || action === 'down') {
        const arrows = card?.querySelectorAll<HTMLButtonElement>(
          `.${styles.msImageCardHead} button:not(:disabled, [aria-disabled="true"])`,
        );
        if (arrows?.length) {
          arrows[action === 'up' ? 0 : arrows.length - 1].focus({ preventScroll: true });
          return;
        }
      }
      (card?.querySelector<HTMLElement>('[aria-haspopup="menu"]') ?? stage)?.focus({ preventScroll: true });
    });
  };
  const actions = (
    <BlockActions
      nodeId={nodeId}
      block={block}
      canTypeset={canTypeset}
      maxTitleChars={maxTitleChars}
      hasDrafts={hasAnyDraft}
      dirty={isDirty}
      busy={busy}
      onOpen={() => {
        const field = editor.current;
        // A textarea counts UTF-16 units. The core splits at a Unicode scalar offset.
        setSplitOffset(field && field.selectionStart > 0 && field.selectionStart < field.value.length
          ? Array.from(field.value.slice(0, field.selectionStart)).length : null);
      }}
      splitTip={splitTip}
      onRepair={(action) => {
        // Move focus out of the menu before the rewrite makes its trigger inert.
        stageRef.current?.focus({ preventScroll: true });
        void repair(action);
      }}
      kept={keptWithNext}
      keepBlocked={keepWithNextBlockedTip}
      onSplit={(keep) => void onSplitChapter({ node_id: nodeId, block_index: block.index, keep_block: keep })}
      onFrame={() => onOpenImages(true, assetId, imageOcc?.occurrence_key)}
      onKeep={() => void onToggleKeepWithNext(nodeId, block.index)}
      onSelect={() => {
        onSetActiveBlockKey(null);
        onToggleSelect(nodeId, block.index, true);
      }}
      onDelete={() => onDeleteBlock(nodeId, block.index)}
    />
  );

  const restoreEditFocus = (previous: Element) => {
    const blockIdx = block.index;
    window.requestAnimationFrame(() => {
      if (document.activeElement !== document.body && document.activeElement !== previous) return;
      const editBtn = stageRef.current?.querySelector<HTMLButtonElement>(
        `[data-testid="edit-block-${nodeId}-${blockIdx}"]`,
      );
      if (editBtn) {
        editBtn.focus();
        return;
      }
      const textarea = stageRef.current?.querySelector<HTMLTextAreaElement>(
        `[data-testid="block-editor-${nodeId}-${blockIdx}"]`,
      );
      textarea?.focus();
    });
  };

  const focusedControl = () => {
    const card = stageRef.current?.querySelector<HTMLElement>(
      `[data-testid="block-card-${nodeId}-${block.index}"]`,
    );
    const host = getPhoneKeyBarHostSnapshot();
    const focused = document.activeElement;
    const hadFocusInside = card?.contains(focused) ||
      (host?.contains(focused) &&
        host.querySelector(`[data-testid="save-block-${nodeId}-${block.index}"]`));
    return hadFocusInside ? focused : null;
  };

  const closeEditor = (discardDraft: boolean, submittedFrom?: Element | null) => {
    // A successful Apply can disable the focused button before React closes
    // the editor. Restore only if focus hasn't moved to another control.
    const focused = focusedControl() ?? submittedFrom;
    if (discardDraft) {
      onSetTextDraft(draftKey, null);
    }
    onClearBlockError(draftKey);
    onSetPlainEnterErrorKey((cur) => (cur === draftKey ? null : cur));
    onSetBlockFormatOverrides((prev) => {
      if (!(draftKey in prev)) return prev;
      const copy = { ...prev };
      delete copy[draftKey];
      return copy;
    });
    onSetActiveBlockKey((cur) => (cur === draftKey ? null : cur));
    if (focused) {
      restoreEditFocus(focused);
    }
  };

  const discardEdit = () => {
    if (!practice) return closeEditor(true);
    // Discard resets the controlled value and moves the caret to the end. Select only after
    // React has put the saved paragraph back, while the phone still has the tap's focus.
    flushSync(() => closeEditor(true));
    practice.selectMarker();
  };

  const commitDraft = async () => {
    if (!isDirty || submitted) return;
    const focused = focusedControl();
    if (await storeApi.getState().applyTextDraft(draftKey)) {
      // Mount the edit button before the focus restoration frame.
      flushSync(() => closeEditor(false, focused));
    }
  };

  const applyAlign = (nextAlign: BlockAlignPatch) => {
    const currentAlign: BlockAlignPatch = block.align ?? 'inherit';
    if (currentAlign === nextAlign) return;
    void onEditBlock(nodeId, block.index, { align: nextAlign });
  };

  const switchBlockFormat = (nextFormat: TextFormat) => {
    if (isDirty || effectiveFormat === nextFormat) return;
    onClearBlockError(draftKey);
    onSetPlainEnterErrorKey((cur) => (cur === draftKey ? null : cur));
    onSetBlockFormatOverrides((prev) => ({ ...prev, [draftKey]: nextFormat }));
  };

  const applyMarkupTool = (el: HTMLTextAreaElement, tool: MarkupToolId) => {
    const start = el.selectionStart ?? 0;
    const end = el.selectionEnd ?? start;
    const selected = el.value.slice(start, end);
    let insertedText: string;
    let nextSelStart = start;
    let nextSelEnd = end;
    if (tool === 'br') {
      insertedText = isPreformatted ? '\n' : '<br/>';
      nextSelStart = start + insertedText.length;
      nextSelEnd = nextSelStart;
    } else if (tool === 'ruby') {
      if (!selected) return;
      insertedText = `<ruby>${selected}<rt></rt></ruby>`;
      // Place caret inside `<rt>|</rt>` so typed furigana lands cleanly in the annotation.
      nextSelStart = start + `<ruby>${selected}<rt>`.length;
      nextSelEnd = nextSelStart;
    } else {
      insertedText = `<${tool}>${selected}</${tool}>`;
      const openLen = tool.length + 2;
      nextSelStart = start + openLen;
      nextSelEnd = end + openLen;
    }
    const expected = `${el.value.slice(0, start)}${insertedText}${el.value.slice(end)}`;
    el.focus();
    el.setSelectionRange(start, end);
    const inserted =
      typeof document.execCommand === 'function' &&
      document.execCommand('insertText', false, insertedText);
    const synced =
      inserted &&
      el.value === expected &&
      (expected === markupBaseline && !saving
        ? storeApi.getState().textDrafts[draftKey] === undefined
        : storeApi.getState().textDrafts[draftKey]?.value === expected);
    if (!synced) {
      onSetTextDraft(
        draftKey,
        expected === markupBaseline && !saving ? null : { value: expected, format: 'markup' },
      );
    }
    if (el.value === expected) {
      el.setSelectionRange(nextSelStart, nextSelEnd);
    } else {
      window.requestAnimationFrame(() => {
        if (document.activeElement === el && el.value === expected) {
          el.setSelectionRange(nextSelStart, nextSelEnd);
        }
      });
    }
  };

  const triggerMarkupTool = (tool: MarkupToolId) => {
    const ta = stageRef.current?.querySelector<HTMLTextAreaElement>(
      `[data-testid="block-editor-${nodeId}-${block.index}"]`,
    );
    if (effectiveFormat === 'plain') {
      if (isDirty) return;
      const selStart = ta?.selectionStart ?? 0;
      const selEnd = ta?.selectionEnd ?? selStart;
      const canWrapImmediately = markupBaseline === block.text;
      // The selection belongs to this click. Commit the format change before
      // wrapping it, so a later key cannot change the selection or its owner.
      flushSync(() => switchBlockFormat('markup'));
      const nextTa = stageRef.current?.querySelector<HTMLTextAreaElement>(
        `[data-testid="block-editor-${nodeId}-${block.index}"]`,
      );
      if (!nextTa) return;
      nextTa.focus();
      if (canWrapImmediately) {
        nextTa.setSelectionRange(selStart, selEnd);
        if (tool !== 'ruby' || selEnd > selStart) {
          applyMarkupTool(nextTa, tool);
        }
      }
      return;
    }
    if (ta) applyMarkupTool(ta, tool);
  };

  const alignOptions: Array<{
    patch: BlockAlignPatch;
    active: boolean;
    label: string;
    icon?: ReactNode;
  }> =
    isActive && !isPreformatted
      ? [
          {
            patch: 'inherit',
            active: block.align == null,
            label: t('edit.alignAuto'),
          },
          {
            patch: 'left',
            active: block.align === 'left',
            label: t('edit.alignLeft'),
            icon: <AlignLeft size={13} />,
          },
          {
            patch: 'center',
            active: block.align === 'center',
            label: t('edit.alignCenter'),
            icon: <AlignCenter size={13} />,
          },
          {
            patch: 'right',
            active: block.align === 'right',
            label: t('edit.alignRight'),
            icon: <AlignRight size={13} />,
          },
        ]
      : [];

  // Plain preformatted text holds only text and line breaks, which it shows as
  // newlines, so it has no cue to show.
  const richCounts =
    isActive && effectiveFormat === 'plain' && !isPreformatted
      ? findRichInlineKinds(block.inlines)
      : null;
  const cuePills = richCounts
    ? [
        ...(richCounts.footnote > 0
          ? [{ kind: 'footnote', label: t('edit.footnoteBadge'), count: richCounts.footnote }]
          : []),
        ...(richCounts.ruby > 0
          ? [{ kind: 'ruby', label: t('edit.fmt.rubyFace'), count: richCounts.ruby }]
          : []),
        ...(richCounts.lineBreak > 0
          ? [{ kind: 'line_break', label: '↵', count: richCounts.lineBreak }]
          : []),
      ]
    : [];
  const touchedSpans =
    isActive && effectiveFormat === 'plain' && isDirty
      ? findTouchedPlainSpans(block.text, draftValue, block.plain_spans)
      : [];
  const touchedKinds = Array.from(new Set(touchedSpans.map((sp) => t(SPAN_KIND_KEYS[sp.kind]))));
  const errorMessage = blockError
    ? blockError
    : showPlainEnterError
      ? t('errors.plainNewlineUnsupported')
      : null;

  return (
    <div
      className={`${styles.msBlock} ${isActive ? styles.msBlockEditing : ''} ${
        isDirty ? styles.msBlockDirty : ''
      } ${showHint ? styles.msBlockMarker : ''} ${isFocused ? styles.msBlockFocused : ''} ${
        keptWithNext ? styles.msBlockKeepWithNext : ''
      } ${isSelected ? styles.msBlockSelected : ''}`}
      data-q-draft-key={isActive ? draftKey : undefined}
      data-block-index={block.index}
      data-block-kind={block.kind}
      data-block-align={alignAttr(block.align)}
      data-q-active-block-editor={isActive ? 'true' : undefined}
      data-testid={`block-card-${nodeId}-${block.index}`}
      onKeyDown={(e) => {
        if (isDirty && e.ctrlKey !== e.metaKey && !e.shiftKey && !e.altKey && e.key === 'Enter') {
          if (e.nativeEvent.isComposing || e.defaultPrevented || modalDialogOpen(e.nativeEvent)) return;
          e.preventDefault();
          if (!e.repeat) void commitDraft();
          return;
        }
        if (
          isActive &&
          effectiveFormat === 'markup' &&
          (e.ctrlKey || e.metaKey) &&
          !e.altKey &&
          !e.shiftKey &&
          (e.key.toLowerCase() === 'b' || e.key.toLowerCase() === 'i') &&
          e.target instanceof HTMLTextAreaElement
        ) {
          e.preventDefault();
          applyMarkupTool(e.target, e.key.toLowerCase() as 'b' | 'i');
          return;
        }
        if (e.key === 'Escape' && isActive && !e.defaultPrevented) {
          // Escape belongs to the open menu, including its portaled items.
          if ((e.target instanceof Element && e.target.closest('[role="menu"]')) ||
              e.currentTarget.querySelector('[aria-expanded="true"]')) return;
          if (showPlainEnterError && !isDirty) {
            e.preventDefault();
            e.stopPropagation();
            onSetPlainEnterErrorKey((cur) => (cur === draftKey ? null : cur));
          } else if (!isDirty && !blockError && !practice) {
            e.preventDefault();
            e.stopPropagation();
            closeEditor(false);
          } else if (isDirty) {
            e.preventDefault();
            e.stopPropagation();
            // Decision 8: Escape on a dirty block moves focus to the Discard button.
            const discardBtn = document.querySelector<HTMLButtonElement>(
              `[data-testid="cancel-block-${nodeId}-${block.index}"]`,
            );
            discardBtn?.focus();
          }
        }
      }}
    >
      {selecting ? (
        <div className={styles.msGutter}>
          <QCheckbox
            label={t('edit.selectBlockAria', { index: blockNumber })}
            hideLabel
            checked={isSelected}
            onChange={(checked, meta) => onToggleSelect(nodeId, block.index, checked, meta)}
          />
        </div>
      ) : keptWithNext && (
        <div className={styles.msGutter}>
          <QButton
            variant="ghost"
            size="xs"
            icon={<Link2 size={13} />}
            ariaLabel={t('edit.keepWithNextAria', { index: blockNumber })}
            title={t('edit.keepWithNextOnTip')}
            disabled={structuralBusy || deleting}
            testId={`keep-pin-${nodeId}-${block.index}`}
            onClick={() => void onToggleKeepWithNext(nodeId, block.index)}
          />
        </div>
      )}
      {!isActive && !selecting && (
        <div className={styles.msTools}>
          {isEditable && (
            <QButton
              variant="ghost"
              size="xs"
              icon={<Pencil size={13} />}
              ariaLabel={t('edit.editBlockAria', { index: blockNumber })}
              title={t('edit.editBlockTip')}
              testId={`edit-block-${nodeId}-${block.index}`}
              onClick={() => onOpenEditor(nodeId, block.index)}
            />
          )}
          {actions}
        </div>
      )}
      {showHint && <ParagraphHint practice={practice} />}
      {parsedImage ? (
        <div
          className={styles.msImageCard}
          data-testid={`image-block-card-${nodeId}-${block.index}`}
        >
          <div className={styles.msImageCardHead}>
            <div className={styles.msFigureLabel}>
              <ImageIcon size={15} aria-hidden="true" />
              <span>{parsedImage.assetId ?? t('edit.figureBlock')}</span>
            </div>
            {canTypeset && !selecting && (['up', 'down'] as const).map((direction) => {
              const up = direction === 'up';
              const label = t(up ? 'edit.moveImageUp' : 'edit.moveImageDown');
              return (
                <QButton
                  key={direction}
                  variant="ghost"
                  size="xs"
                  icon={up ? <ArrowUp size={14} /> : <ArrowDown size={14} />}
                  ariaLabel={label}
                  title={hasAnyDraft ? t('structure.saveDraftsFirst') : label}
                  disabled={busy || hasAnyDraft || !(up ? block.can_move_figure_up : block.can_move_figure_down)}
                  testId={`figure-${direction}-${nodeId}-${block.index}`}
                  onClick={() => void repair(direction)}
                />
              );
            })}
          </div>
          {parsedImage.caption && (
            <div className={styles.msImageCaption} dir={bookDir}>
              {block.caption ? (
                <CaptionRuns
                  block={block}
                  marks={blockMarks}
                  footnoteLabel={footnoteLabel}
                  onClickMark={onMarkClick}
                />
              ) : parsedImage.caption}
            </div>
          )}
        </div>
      ) : isEditable ? (
        isActive ? (
          <div
            className={`${styles.msEditWrap} ${
              effectiveFormat === 'markup' ? styles.msEditWrapMarkup : ''
            } ${isPreformatted ? styles.msEditWrapPre : ''}`}
            data-align={effectiveFormat === 'plain' ? alignAttr(block.align) : 'inherit'}
          >
            <div className={styles.msTextareaHost}>
              {cuePills.length > 0 && (
                <div
                  className={styles.msPlainCornerCues}
                  data-testid={`block-plain-inline-cue-${nodeId}-${block.index}`}
                >
                  {cuePills.map((cue) => (
                    <button
                      key={cue.kind}
                      type="button"
                      className={styles.msCuePill}
                      disabled={isDirty}
                      data-q-tip={
                        isDirty ? t('edit.formatSwitchDirtyTip') : t('edit.plainCueOpenMarkupTip')
                      }
                      onClick={() => switchBlockFormat('markup')}
                    >
                      {cue.label}
                      {cue.count > 1 ? ` ×${cue.count}` : ''}
                    </button>
                  ))}
                </div>
              )}
              <div
                onSelectCapture={(e) => {
                  const ta = e.target;
                  if (ta instanceof HTMLTextAreaElement) {
                    const hasSel = (ta.selectionEnd ?? 0) > (ta.selectionStart ?? 0);
                    onSetSelectionState((prev) =>
                      prev.key === draftKey && prev.hasSelection === hasSel
                        ? prev
                        : { key: draftKey, hasSelection: hasSel },
                    );
                  }
                }}
              >
                <QTextarea
                  value={draftValue}
                  inputRef={editorRef}
                  tutorialTarget={practice && `block-editor-${nodeId}-${block.index}`}
                  ariaDescribedBy={showHint ? 'tutorial-edit-hint' : undefined}
                  rows={
                    isPreformatted
                      ? Math.min(12, Math.max(2, draftValue.split('\n').length))
                      : Math.min(8, Math.max(2, Math.ceil(draftValue.length / 88)))
                  }
                  dir={bookDir}
                  ariaLabel={t('edit.blockEditorAria', {
                    index: blockNumber,
                    kind: BLOCK_KIND_KEYS[block.kind] ? t(BLOCK_KIND_KEYS[block.kind]) : block.kind,
                  })}
                  testId={`block-editor-${nodeId}-${block.index}`}
                  onKeyDown={(e) => {
                    if (
                      effectiveFormat === 'plain' &&
                      !isPreformatted &&
                      e.key === 'Enter' &&
                      !e.nativeEvent.isComposing &&
                      !e.ctrlKey &&
                      !e.metaKey &&
                      !e.altKey
                    ) {
                      e.preventDefault();
                      onSetPlainEnterErrorKey(draftKey);
                    }
                  }}
                  onChange={(next) => {
                    if (showPlainEnterError) {
                      onSetPlainEnterErrorKey((cur) => (cur === draftKey ? null : cur));
                    }
                    onSetTextDraft(
                      draftKey,
                      next === baseline && !saving ? null : { value: next, format: effectiveFormat },
                    );
                  }}
                />
              </div>
            </div>

            {errorMessage && (
              <div
                className={styles.msBlockError}
                role="alert"
                data-testid={`block-error-${nodeId}-${block.index}`}
              >
                {errorMessage}
              </div>
            )}

            <div
              className={styles.msEditBar}
              data-testid={`block-edit-bar-${nodeId}-${block.index}`}
            >
              {!isPreformatted && (
                <div
                  className={styles.msEditBarGroup}
                  role="group"
                  aria-label={t('edit.formatGroupAria')}
                >
                  <QButton
                    variant={effectiveFormat === 'plain' ? 'secondary' : 'ghost'}
                    size="xs"
                    pressed={effectiveFormat === 'plain'}
                    disabled={isDirty && effectiveFormat !== 'plain'}
                    title={
                      isDirty && effectiveFormat !== 'plain'
                        ? t('edit.formatSwitchDirtyTip')
                        : t('edit.formatPlainTip')
                    }
                    testId={`block-format-plain-${nodeId}-${block.index}`}
                    onClick={() => switchBlockFormat('plain')}
                  >
                    {t('edit.formatPlain')}
                  </QButton>
                  <QButton
                    variant={effectiveFormat === 'markup' ? 'secondary' : 'ghost'}
                    size="xs"
                    pressed={effectiveFormat === 'markup'}
                    disabled={isDirty && effectiveFormat !== 'markup'}
                    title={
                      isDirty && effectiveFormat !== 'markup'
                        ? t('edit.formatSwitchDirtyTip')
                        : t('edit.formatMarkupTip')
                    }
                    testId={`block-format-markup-${nodeId}-${block.index}`}
                    onClick={() => switchBlockFormat('markup')}
                  >
                    {t('edit.formatMarkup')}
                  </QButton>
                </div>
              )}

              {!isPhone && (
                <>
                  <div
                    className={`${styles.msEditBarGroup} ${styles.msFmtGroupDesktop}`}
                    role="group"
                    aria-label={t('edit.markupToolsAria')}
                  >
                    <MarkupFormatButtons
                      tools={markupTools}
                      effectiveFormat={effectiveFormat}
                      isDirty={isDirty}
                      hasActiveSelection={hasActiveSelection}
                      dirtyTip={t('edit.formatSwitchDirtyTip')}
                      rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                      nodeId={nodeId}
                      blockIndex={block.index}
                      onTrigger={triggerMarkupTool}
                    />
                  </div>

                  <div className={styles.msFmtGroupCompact}>
                    <QButton
                      variant={mobileFormatOpen ? 'secondary' : 'ghost'}
                      size="xs"
                      pressed={mobileFormatOpen}
                      onClick={() =>
                        onSetMobileFormatOpenKey((cur) => (cur === draftKey ? null : draftKey))
                      }
                    >
                      {t('edit.markupToolsLabel')}
                    </QButton>
                  </div>
                </>
              )}

              {!isPreformatted && (
                <div
                  className={styles.msEditBarGroup}
                  role="group"
                  aria-label={t('edit.alignGroupAria')}
                >
                  {alignOptions.map((opt) => (
                    <QButton
                      key={opt.patch}
                      variant={opt.active ? 'secondary' : 'ghost'}
                      size="xs"
                      pressed={opt.active}
                      icon={opt.icon}
                      ariaLabel={opt.icon ? opt.label : undefined}
                      title={opt.label}
                      testId={`block-align-${opt.patch}-${nodeId}-${block.index}`}
                      onClick={() => applyAlign(opt.patch)}
                    >
                      {opt.icon ? undefined : opt.label}
                    </QButton>
                  ))}
                </div>
              )}

              {isPhone && !phoneKeyBarHost && actions}
              {touchedKinds.length > 0 && (
                <span
                  className={styles.msTouchedWarn}
                  role="status"
                  data-testid={`block-touched-spans-${nodeId}-${block.index}`}
                >
                  <TriangleAlert size={12} aria-hidden="true" />
                  {t('edit.touchedSpans', {
                    kinds: formatFeatureList(touchedKinds, locale),
                  })}
                </span>
              )}

              {!isPhone && (
                <div className={styles.msEditBarActions}>
                  {actions}
                  <QButton
                    variant="primary"
                    size="xs"
                    icon={<Check size={13} />}
                    disabled={!isDirty}
                    held={submitted}
                    ariaLabel={t('edit.saveBlockAria', { index: blockNumber })}
                    title={isDirty ? t('edit.saveBlockTip') : t('edit.tip.nothingToSave')}
                    tutorialTarget={practice && `save-block-${nodeId}-${block.index}`}
                    testId={`save-block-${nodeId}-${block.index}`}
                    onClick={commitDraft}
                  >
                    {t('common.apply')}
                  </QButton>
                  <span className={styles.msExitSlot}>
                    {(isDirty || !practice) && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={<X size={13} />}
                        title={isDirty ? t('edit.discardBlockTip') : t('edit.closeBlockTip')}
                        testId={`cancel-block-${nodeId}-${block.index}`}
                        onClick={discardEdit}
                      >
                        {isDirty ? t('common.discard') : t('common.close')}
                      </QButton>
                    )}
                  </span>
                </div>
              )}
            </div>

            {!isPhone && mobileFormatOpen && (
              <div
                className={styles.msFmtDrawer}
                role="group"
                aria-label={t('edit.markupToolsAria')}
              >
                <MarkupFormatButtons
                  tools={markupTools}
                  effectiveFormat={effectiveFormat}
                  isDirty={isDirty}
                  hasActiveSelection={hasActiveSelection}
                  dirtyTip={t('edit.formatSwitchDirtyTip')}
                  rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                  nodeId={nodeId}
                  blockIndex={block.index}
                  onTrigger={triggerMarkupTool}
                />
              </div>
            )}

            {phoneKeyBarHost &&
              createPortal(
                <div
                  className={styles.phoneKeyBar}
                  role="toolbar"
                  aria-label={t('edit.markupToolsAria')}
                  data-testid="phone-key-bar"
                >
                  <div
                    className={styles.phoneKeyBarScroll}
                    onPointerDown={(e) => e.preventDefault()}
                  >
                    <MarkupFormatButtons
                      tools={markupTools}
                      effectiveFormat={effectiveFormat}
                      isDirty={isDirty}
                      hasActiveSelection={hasActiveSelection}
                      dirtyTip={t('edit.formatSwitchDirtyTip')}
                      rubyNeedsSelTip={t('edit.tip.fmtRubyNeedsSelection')}
                      nodeId={nodeId}
                      blockIndex={block.index}
                      onTrigger={triggerMarkupTool}
                    />
                  </div>
                  <span className={styles.phoneKeyBarDiv} aria-hidden="true" />
                  <div className={styles.phoneKeyBarActions}>
                    {actions}
                    <QButton
                      variant="primary"
                      size="xs"
                      icon={<Check size={14} />}
                      disabled={!isDirty}
                      held={submitted}
                      ariaLabel={t('edit.saveBlockAria', { index: blockNumber })}
                      title={isDirty ? t('edit.saveBlockTip') : t('edit.tip.nothingToSave')}
                      tutorialTarget={practice && `save-block-${nodeId}-${block.index}`}
                      testId={`save-block-${nodeId}-${block.index}`}
                      onClick={commitDraft}
                    />
                    {(isDirty || !practice) && (
                      <QButton
                        variant="ghost"
                        size="xs"
                        icon={isDirty ? <Undo2 size={14} /> : <X size={14} />}
                        ariaLabel={isDirty ? t('common.discard') : t('common.close')}
                        title={isDirty ? t('edit.discardBlockTip') : t('edit.closeBlockTip')}
                        testId={`cancel-block-${nodeId}-${block.index}`}
                        onClick={discardEdit}
                      />
                    )}
                  </div>
                </div>,
                phoneKeyBarHost,
              )}
          </div>
        ) : (
          <div
            className={`${styles.msProse} ${
              block.kind === 'heading' ? headingClass(block.heading_level) : ''
            } ${isPreformatted ? styles.msPre : ''}`}
            dir={bookDir}
            data-align={alignAttr(block.align)}
            data-block-prose=""
            data-testid={`block-prose-${nodeId}-${block.index}`}
            onMouseDown={(event) => {
              if (selecting && event.shiftKey) event.preventDefault();
            }}
            onClick={(event) => {
              const sel = window.getSelection();
              if (sel && !sel.isCollapsed && sel.toString().trim().length > 0) return;
              if (selecting) onToggleSelect(nodeId, block.index, !isSelected, { shiftKey: event.shiftKey });
              else onOpenEditor(nodeId, block.index);
            }}
          >
            <InlineRuns
              inlines={block.inlines}
              fallbackText={block.text}
              footnoteLabel={footnoteLabel}
              marks={blockMarks}
              onClickMark={onMarkClick}
            />
          </div>
        )
      ) : (
        <ReadOnlyBlockContent
          block={block}
          bookDir={bookDir}
          sceneBreakGlyph={sceneBreakGlyph}
          footnoteLabel={footnoteLabel}
          marks={blockMarks}
          onClickMark={onMarkClick}
        />
      )}
    </div>
  );
});

export function TextEditView({
  practice,
  dismissedCjkHintKey = null,
  onDismissCjkHint,
}: {
  practice?: ParagraphPractice;
  dismissedCjkHintKey?: string | null;
  onDismissCjkHint?: (key: string) => void;
} = {}) {
  const { t, tp, locale, formatNumber } = useI18n();
  const storeApi = useStudioStoreApi();
  const {
    runtime,
    canTypeset,
    diagnostics,
    chapterPreview,
    structure,
    selectedNodeId,
    openingChapter,
    activeChapter,
    volumeSettings,
    focusedBlock,
    pendingTextScrollBlock,
    projectGen,
    openingProject,
    textRewrite,
    savingText,
    textSelection,
    textDrafts,
    textEditFormat,
    textBlockErrors,
    activeChapterMarks,
    setTextDraft,
    setTextEditFormat,
    clearTextBlockError,
    setTextScrollTop,
    setTextReadingBlock,
    clearPendingTextScroll,
    setTextSelection,
    markFocusedBlockScrolled,
    setImagesModalOpen,
    setAssetsOpen,
    patchEditTool,
    editBlock,
    deleteBlock,
    deleteBlocks,
    splitChaptersAt,
    structuralBusy,
    toggleKeepWithNext,
    loadMoreBlocks,
    images,
    inspectorPeekActive,
    setPhoneKeyBarActive,
  } = useStudioShallow((s) => ({
    runtime: s.runtime,
    canTypeset: s.capabilities.can_typeset,
    diagnostics: s.diagnostics,
    chapterPreview: s.chapterPreview,
    structure: s.structure,
    selectedNodeId: s.selectedNodeId,
    openingChapter: !s.activeChapter && s.previewBusyLabel !== null,
    activeChapter: s.activeChapter,
    volumeSettings: s.volumeSettings,
    focusedBlock: s.focusedBlock,
    pendingTextScrollBlock: s.pendingTextScrollBlock,
    projectGen: s.projectGen,
    openingProject: s.openingProject,
    textRewrite: s.textRewrite,
    savingText: s.savingText,
    textSelection: s.textSelection,
    textDrafts: s.textDrafts,
    textEditFormat: s.textEditFormat,
    textBlockErrors: s.textBlockErrors,
    activeChapterMarks: s.editTool.activeChapterMarks,
    setTextDraft: s.setTextDraft,
    setTextEditFormat: s.setTextEditFormat,
    clearTextBlockError: s.clearTextBlockError,
    setTextScrollTop: s.setTextScrollTop,
    setTextReadingBlock: s.setTextReadingBlock,
    clearPendingTextScroll: s.clearPendingTextScroll,
    setTextSelection: s.setTextSelection,
    markFocusedBlockScrolled: s.markFocusedBlockScrolled,
    setImagesModalOpen: s.setImagesModalOpen,
    setAssetsOpen: s.setAssetsOpen,
    patchEditTool: s.patchEditTool,
    editBlock: s.editBlock,
    deleteBlock: s.deleteBlock,
    deleteBlocks: s.deleteBlocks,
    splitChaptersAt: s.splitChaptersAt,
    structuralBusy: s.structuralBusy,
    toggleKeepWithNext: s.toggleKeepWithNext,
    loadMoreBlocks: s.loadMoreBlocks,
    images: s.images,
    inspectorPeekActive: s.inspectorPeek !== null,
    setPhoneKeyBarActive: s.setPhoneKeyBarActive,
  }));

  const isPhone = usePhoneLayout();
  const keyBarHost = useSyncExternalStore(
    subscribePhoneKeyBarHost,
    getPhoneKeyBarHostSnapshot,
    () => null,
  );

  const selectedContainer = useMemo(() => {
    if (!structure || selectedNodeId === null) return null;
    const node = findNodeSummary(structure.tree, selectedNodeId);
    return node && node.children.length > 0 && node.id !== activeChapter?.node_id ? node : null;
  }, [structure, selectedNodeId, activeChapter?.node_id]);

  const chapterNodeId = activeChapter?.node_id ?? null;
  const chapterStart = activeChapter ? firstBlock(activeChapter) : 0;
  const maxTitleChars = structure?.bounds.chapter_split.max_title_chars ?? 0;
  const selectedIndices = useMemo(
    () =>
      new Set(textSelection && textSelection.nodeId === chapterNodeId ? textSelection.indices : []),
    [textSelection, chapterNodeId],
  );
  const [activeBlockKey, setActiveBlockKey] = useState<string | null>(null);
  const [blockFormatOverrides, setBlockFormatOverrides] = useState<Record<string, TextFormat>>({});
  const [plainEnterErrorKey, setPlainEnterErrorKey] = useState<string | null>(null);
  const [selectionState, setSelectionState] = useState<{ key: string; hasSelection: boolean }>({
    key: '',
    hasSelection: false,
  });
  const [mobileFormatOpenKey, setMobileFormatOpenKey] = useState<string | null>(null);
  const activeChapterHasCjk = useMemo(() => chapterHasCjk(activeChapter), [activeChapter]);

  const deleting = textRewrite !== null;
  const editorInert = openingProject || textRewrite === 'all' || (deleting && textRewrite === chapterNodeId);
  const selectedDraft = Array.from(selectedIndices).some((i) => textDrafts[`${chapterNodeId}:${i}`]);

  const applyDeleteRemap = useCallback((deletedNodeId: number, deletedIndices: number[]) => {
    const deletedSet = new Set(deletedIndices);
    const sortedDeleted = Array.from(deletedSet).sort((a, b) => a - b);
    const remapKey = (key: string) =>
      remapDeletedBlockKey(key, deletedNodeId, sortedDeleted, deletedSet);
    setActiveBlockKey((cur) => (cur ? remapKey(cur) : null));
    setBlockFormatOverrides((prev) => {
      const next: Record<string, TextFormat> = {};
      let changed = false;
      for (const [k, v] of Object.entries(prev)) {
        const mapped = remapKey(k);
        if (mapped !== k) changed = true;
        if (mapped !== null) next[mapped] = v;
      }
      return changed ? next : prev;
    });
  }, []);

  const splittingRef = useRef(false);
  const hasAnyDraft = Object.keys(textDrafts).length > 0;
  // One split at a time: the block indices of a second press were read before the first moved them.
  const runSpotSplit = useCallback(
    async (point: SplitPoint) => {
      if (splittingRef.current) return;
      splittingRef.current = true;
      try {
        if (await splitChaptersAt([point]) && storeApi.getState().projectGen === projectGen) {
          setActiveBlockKey(null);
        }
      } finally {
        splittingRef.current = false;
      }
    },
    [splitChaptersAt, storeApi, projectGen],
  );

  const selecting = textSelection?.nodeId === chapterNodeId;
  useEffect(() => {
    if (!selecting) return;
    const cancel = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || event.defaultPrevented || modalDialogOpen(event)) return;
      if (document.querySelector('[data-q-active-block-editor], [role="menu"], [role="listbox"]')) return;
      event.preventDefault();
      setTextSelection(null);
    };
    window.addEventListener('keydown', cancel);
    return () => window.removeEventListener('keydown', cancel);
  }, [selecting, setTextSelection]);

  const runDelete = useCallback(
    async (nodeId: number, indices: number[], batch: boolean) => {
      const removed = batch ? await deleteBlocks(nodeId, indices) : await deleteBlock(nodeId, indices[0]);
      if (!removed || storeApi.getState().projectGen !== projectGen) return;
      applyDeleteRemap(nodeId, indices);
    },
    [deleteBlocks, deleteBlock, storeApi, projectGen, applyDeleteRemap],
  );

  const deleteSingleBlock = useCallback(
    (nodeId: number, blockIndex: number) => void runDelete(nodeId, [blockIndex], false),
    [runDelete],
  );

  const stageRef = useRef<HTMLDivElement | null>(null);
  useFindTarget(stageRef, activeChapter, activeChapterMarks);
  const sheetRef = useRef<HTMLDivElement | null>(null);

  const openBlockEditor = useCallback((nodeId: number, blockIndex: number) => {
    flushSync(() => {
      setActiveBlockKey(`${nodeId}:${blockIndex}`);
      setPlainEnterErrorKey(null);
    });
    stageRef.current?.querySelector<HTMLTextAreaElement>(
      `[data-testid="block-editor-${nodeId}-${blockIndex}"]`,
    )?.focus();
  }, []);

  const scrollTopRef = useRef(0);
  const programmaticScrollRef = useRef(false);
  const programmaticScrollRafRef = useRef<number | null>(null);
  const scrollRafRef = useRef<number | null>(null);

  const setStageScrollProgrammatic = useCallback((stage: HTMLDivElement, top: number) => {
    programmaticScrollRef.current = true;
    stage.scrollTop = top;
    scrollTopRef.current = stage.scrollTop;
    if (scrollRafRef.current !== null) {
      window.cancelAnimationFrame(scrollRafRef.current);
      scrollRafRef.current = null;
    }
    if (programmaticScrollRafRef.current !== null) {
      window.cancelAnimationFrame(programmaticScrollRafRef.current);
    }
    programmaticScrollRafRef.current = window.requestAnimationFrame(() => {
      programmaticScrollRafRef.current = null;
      programmaticScrollRef.current = false;
    });
  }, []);

  useEffect(() => {
    return () => {
      if (programmaticScrollRafRef.current !== null) {
        window.cancelAnimationFrame(programmaticScrollRafRef.current);
        programmaticScrollRafRef.current = null;
      }
      if (scrollRafRef.current !== null) {
        window.cancelAnimationFrame(scrollRafRef.current);
        scrollRafRef.current = null;
      }
    };
  }, []);

  const handleStageScroll = useCallback(() => {
    const stage = stageRef.current;
    if (!stage) return;
    scrollTopRef.current = stage.scrollTop;
    if (programmaticScrollRef.current) return;
    if (scrollRafRef.current !== null) return;
    const { projectGen: capturedGen, activeChapter: capturedChapter } = storeApi.getState();
    const capturedNodeId = capturedChapter?.node_id ?? null;
    if (capturedNodeId === null) return;
    scrollRafRef.current = window.requestAnimationFrame(() => {
      scrollRafRef.current = null;
      if (programmaticScrollRef.current) return;
      const liveStage = stageRef.current;
      const sheet = sheetRef.current;
      if (!liveStage || !sheet) return;
      const curState = storeApi.getState();
      if (
        curState.projectGen !== capturedGen ||
        curState.activeChapter?.node_id !== capturedNodeId
      ) {
        return;
      }
      const cards = sheet.children;
      const len = cards.length;
      if (len === 0) return;
      const threshold = liveStage.getBoundingClientRect().top + 8;
      let lo = 0;
      let hi = len;
      while (lo < hi) {
        const mid = (lo + hi) >>> 1;
        if (cards[mid].getBoundingClientRect().bottom > threshold) {
          hi = mid;
        } else {
          lo = mid + 1;
        }
      }
      // The title slip, draft recoveries and chapter-break dividers carry no block index: the
      // reading block is the first block at or after the line.
      for (let i = lo; i < len; i += 1) {
        const idx = Number((cards[i] as HTMLElement).dataset.blockIndex);
        if (Number.isInteger(idx) && idx >= 0) {
          setTextReadingBlock(capturedGen, capturedNodeId, idx, true);
          break;
        }
      }
    });
  }, [storeApi, setTextReadingBlock]);

  const blockIds = useMemo(() => activeChapter?.blocks.map((block) => block.index) ?? [], [activeChapter?.blocks]);
  const { range, resetAnchor } = useRangeSelection(blockIds, chapterNodeId);
  useLayoutEffect(() => {
    if (!selecting) resetAnchor();
  }, [selecting, resetAnchor]);
  const toggleSelect = useCallback(
    (nodeId: number, idx: number, checked: boolean, meta?: CheckboxMeta) => {
      const cur = storeApi.getState().textSelection;
      const next = range(idx, checked, meta).update(cur?.nodeId === nodeId ? cur.indices : []);
      setTextSelection({ nodeId, indices: [...next].sort((a, b) => a - b) });
    },
    [range, storeApi, setTextSelection],
  );

  const imageByAsset = useMemo(
    () => new Map(images.map((img) => [img.asset_id, img])),
    [images],
  );
  const keepWithNextBlocks =
    chapterNodeId !== null
      ? volumeSettings?.layout.keep_with_next_blocks?.[String(chapterNodeId)]
      : undefined;
  const keepWithNextSet = useMemo(
    () => new Set(keepWithNextBlocks ?? []),
    [keepWithNextBlocks],
  );
  const markupTools = useMemo<readonly MarkupToolDef[]>(
    () => [
      { id: 'b', face: 'B', label: t('edit.fmt.bold'), tip: t('edit.fmt.boldTip') },
      { id: 'i', face: 'I', label: t('edit.fmt.italic'), tip: t('edit.fmt.italicTip') },
      { id: 'sup', face: 'x²', label: t('edit.fmt.sup'), tip: t('edit.fmt.supTip') },
      { id: 'sub', face: 'x₂', label: t('edit.fmt.sub'), tip: t('edit.fmt.subTip') },
      { id: 'br', face: '↵', label: t('edit.fmt.lineBreak'), tip: t('edit.fmt.lineBreakTip') },
      {
        id: 'fn',
        face: t('edit.footnoteBadge'),
        label: t('edit.fmt.footnote'),
        tip: t('edit.fmt.footnoteTip'),
      },
      {
        id: 'ruby',
        face: t('edit.fmt.rubyFace'),
        label: t('edit.fmt.ruby'),
        tip: t('edit.fmt.rubyTip'),
      },
    ],
    [t],
  );

  useLayoutEffect(() => {
    if (chapterNodeId === null) return;
    const state = storeApi.getState();
    const pending = state.pendingTextScrollBlock;
    if (pending && pending.nodeId === chapterNodeId && stageRef.current) {
      const targetTop = computeSyncedBlockTop(stageRef.current, pending.blockIndex);
      if (targetTop !== null) {
        setStageScrollProgrammatic(stageRef.current, targetTop);
        clearPendingTextScroll(pending.token);
      }
    } else {
      const saved = state.textScrollPositions[chapterNodeId];
      const top = saved?.first === chapterStart ? saved.top : 0;
      if (stageRef.current) setStageScrollProgrammatic(stageRef.current, top);
      else scrollTopRef.current = top;
    }
    return () => setTextScrollTop(projectGen, chapterNodeId, scrollTopRef.current, chapterStart);
  }, [
    chapterNodeId,
    chapterStart,
    projectGen,
    storeApi,
    setTextScrollTop,
    clearPendingTextScroll,
    setStageScrollProgrammatic,
  ]);

  useLayoutEffect(() => {
    if (
      !pendingTextScrollBlock ||
      !activeChapter ||
      activeChapter.node_id !== pendingTextScrollBlock.nodeId
    ) {
      return;
    }
    if (focusedBlock && !focusedBlock.scrolled && focusedBlock.nodeId === activeChapter.node_id) {
      clearPendingTextScroll(pendingTextScrollBlock.token);
      return;
    }
    if (stageRef.current) {
      const targetTop = computeSyncedBlockTop(stageRef.current, pendingTextScrollBlock.blockIndex);
      if (targetTop !== null) {
        setStageScrollProgrammatic(stageRef.current, targetTop);
        clearPendingTextScroll(pendingTextScrollBlock.token);
      }
    }
  }, [
    pendingTextScrollBlock,
    activeChapter,
    focusedBlock,
    clearPendingTextScroll,
    setStageScrollProgrammatic,
  ]);

  useEffect(() => {
    if (
      !focusedBlock ||
      focusedBlock.scrolled ||
      !activeChapter ||
      activeChapter.node_id !== focusedBlock.nodeId
    ) {
      return;
    }
    const id = window.requestAnimationFrame(() => {
      const target = `${focusedBlock.nodeId}-${focusedBlock.blockIndex}`;
      const el = document.querySelector(
        `[data-testid="moved-draft-${target}"], [data-testid="block-card-${target}"]`,
      );
      if (el) {
        // Only an explicit draft review moves the caret. A delayed chapter
        // read must leave a newly focused field or modal alone.
        if (focusedBlock.reviewDraft && !modalDialogOpen() &&
            !document.activeElement?.matches('input, textarea, select, [contenteditable="true"]')) {
          el.querySelector<HTMLTextAreaElement>('textarea')?.focus({ preventScroll: true });
        }
        scrollElementIntoContainer(el, {
          block: 'center',
          behavior: 'smooth',
          container: stageRef.current,
        });
      }
      markFocusedBlockScrolled(focusedBlock.token);
    });
    return () => window.cancelAnimationFrame(id);
  }, [focusedBlock, activeChapter, markFocusedBlockScrolled]);

  const handleMarkClick = useCallback(
    (key: string) => {
      patchEditTool({ currentOccurrenceKey: key });
    },
    [patchEditTool],
  );

  const detached = useMemo(() => {
    const keys = new Set<string>();
    if (!activeChapter) return keys;
    for (const [key, draft] of Object.entries(textDrafts)) {
      const target = parseDraftKey(key);
      if (target?.nodeId === activeChapter.node_id &&
        draftLostTarget(draft, activeChapter, target.blockIndex)) keys.add(key);
    }
    return keys;
  }, [activeChapter, textDrafts]);

  const phoneKeyBarKey = useMemo(() => {
    if (!isPhone || !activeChapter || editorInert) return null;
    if (activeBlockKey && !detached.has(activeBlockKey)) {
      const matched = activeChapter.blocks.find(
        (b) => EDITABLE_KINDS.has(b.kind) && `${activeChapter.node_id}:${b.index}` === activeBlockKey,
      );
      if (matched) return activeBlockKey;
    }
    // While peeking from Craft Inspector, let the 36px PhoneReturnBar own the bottom
    // slot unless the user actively opened/focused a block editor (`activeBlockKey !== null`).
    if (inspectorPeekActive) return null;
    for (const block of activeChapter.blocks) {
      if (!EDITABLE_KINDS.has(block.kind)) continue;
      const key = `${activeChapter.node_id}:${block.index}`;
      if (detached.has(key)) continue;
      const hasErr = (textBlockErrors[key] ?? null) !== null || plainEnterErrorKey === key;
      if (textDrafts[key] || hasErr) return key;
    }
    return null;
  }, [
    isPhone,
    activeChapter,
    editorInert,
    detached,
    activeBlockKey,
    inspectorPeekActive,
    textDrafts,
    textBlockErrors,
    plainEnterErrorKey,
  ]);

  useEffect(() => {
    setPhoneKeyBarActive(phoneKeyBarKey !== null);
  }, [phoneKeyBarKey, setPhoneKeyBarActive]);

  useEffect(() => {
    return () => setPhoneKeyBarActive(false);
  }, [setPhoneKeyBarActive]);

  if (!activeChapter) {
    return (
      <div className={studioStyles.canvasStage}>
        {!openingChapter && !openingProject && (selectedNodeId !== null && canTypeset ? (
          <QButton
            variant="secondary"
            testId="retry-open-chapter"
            disabled={structuralBusy}
            onClick={() => void storeApi.getState().selectNode(selectedNodeId)}
          >
            {t('edit.retryChapter')}
          </QButton>
        ) : (
          <p style={{ color: 'var(--q-ink-muted)' }}>{t('edit.selectChapterPrompt')}</p>
        ))}
      </div>
    );
  }

  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  const sceneBreakGlyph = volumeSettings?.layout.scene_break_glyph ?? '* * *';
  const footnoteLabel = t('edit.footnoteBadge');

  const ownPreview = chapterPreview?.node_id === activeChapter.node_id ? chapterPreview : null;
  const cjkWarningSignature = browserCjkHintSignature({
    runtimeMode: runtime?.mode,
    canTypeset,
    chapterHasCjk: activeChapterHasCjk,
    chapterPreviewWarnings: ownPreview?.structured_warnings,
    partialPreview: Boolean(ownPreview && (ownPreview.truncated || ownPreview.page_offset > 0)),
    compiledWarnings: diagnostics?.structured_warnings,
    volumePreviewWarnings: chapterPreview?.structured_warnings,
  });
  const cjkHintKey = `${projectGen}:${cjkWarningSignature}`;
  const showCjkFallbackHint = cjkWarningSignature !== null && dismissedCjkHintKey !== cjkHintKey;

  const chooseFormat = (next: TextFormat) => {
    if (next === textEditFormat) return;
    setTextEditFormat(next);
    setBlockFormatOverrides({});
    setPlainEnterErrorKey(null);
  };

  const titleMarks = {
    marks: activeChapterMarks.title,
    findHit: Boolean(activeChapterMarks.title?.some((mark) => mark.current)),
    footnoteLabel,
    onClickMark: handleMarkClick,
  };
  // The seams and the title slip belong to the chapter's edges, so each shows only while the
  // loaded block window reaches that edge.
  const atChapterStart = chapterStart === 0;
  const atChapterEnd = blockEnd(activeChapter) >= activeChapter.total_blocks;
  const prevNeighbor = canTypeset && atChapterStart ? activeChapter.prev_neighbor : null;
  const nextNeighbor = canTypeset && atChapterEnd ? activeChapter.next_neighbor : null;

  return (
    <div
      className={styles.textViewShell}
      data-testid="text-edit-view"
      inert={editorInert}
    >
      {showCjkFallbackHint && (
        <div
          className={`${studioStyles.banner} ${studioStyles.inlineBanner} ${styles.msCjkHint}`}
          role="note"
          data-testid="text-cjk-fallback-hint"
        >
          <span>{t('edit.cjkFallbackHint')}</span>
          <div className={studioStyles.ribbonRow}>
            <QButton
              variant="secondary"
              size="xs"
              testId="btn-text-cjk-add-font"
              onClick={() => setAssetsOpen(true)}
            >
              {t('glyphBanner.addFont')}
            </QButton>
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={13} />}
              ariaLabel={t('oversize.dismiss')}
              onClick={() => onDismissCjkHint?.(cjkHintKey)}
            />
          </div>
        </div>
      )}

      <div
        ref={stageRef}
        tabIndex={-1}
        data-text-canvas=""
        className={`${studioStyles.canvasStage} ${styles.manuscriptStage}`}
        data-testid="text-edit-scroll"
        onScroll={handleStageScroll}
      >
        <div className={`${styles.editorContainer} ${styles.manuscriptColumn}`} data-testid="manuscript-column">
          {chapterStart > 0 && (
            <QButton variant="secondary" size="sm" testId="btn-load-earlier-blocks" onClick={() => void loadMoreBlocks('before')}>
              {t('edit.loadEarlierBlocks')} ({formatNumber(chapterStart, 0)})
            </QButton>
          )}
          {prevNeighbor && <ChapterSeamTop chapterId={activeChapter.node_id} neighbor={prevNeighbor} />}
          {selectedContainer && <DividerSlip container={selectedContainer} canTypeset={canTypeset} />}
          <div
            ref={sheetRef}
            className={styles.manuscriptSheet}
          >
            {atChapterStart ? (
              <TitleSlip key={activeChapter.node_id} chapter={activeChapter} {...titleMarks} />
            ) : (
              <ChapterTitleHeading chapter={activeChapter} {...titleMarks} variant="head" />
            )}
            {Array.from(detached, (key) => (
              <DraftRecovery key={key} draftKey={key} text={textDrafts[key].value} />
            ))}
            {activeChapter.blocks.map((block) => {
              const draftKey = `${activeChapter.node_id}:${block.index}`;
              const assetId = block.kind === 'image' ? block.asset_id?.trim() || null : null;
              return (
                <BlockCard
                  key={block.index}
                  nodeId={activeChapter.node_id}
                  stateVersion={activeChapter.state_version}
                  block={block}
                  draft={textDrafts[draftKey]}
                  detached={detached.has(draftKey)}
                  saving={savingText[draftKey]}
                  blockError={textBlockErrors[draftKey] ?? null}
                  isExplicitlyActive={activeBlockKey === draftKey}
                  formatOverride={blockFormatOverrides[draftKey]}
                  defaultFormat={textEditFormat}
                  showPlainEnterError={plainEnterErrorKey === draftKey}
                  hasActiveSelection={selectionState.key === draftKey && selectionState.hasSelection}
                  mobileFormatOpen={mobileFormatOpenKey === draftKey}
                  phoneKeyBarHost={isPhone && draftKey === phoneKeyBarKey ? keyBarHost : null}
                  isSelected={selectedIndices.has(block.index)}
                  isFocused={
                    focusedBlock !== null &&
                    focusedBlock.nodeId === activeChapter.node_id &&
                    focusedBlock.blockIndex === block.index
                  }
                  isKeptWithNext={keepWithNextSet.has(block.index)}
                  blockMarks={activeChapterMarks[block.index]}
                  imageItem={assetId ? imageByAsset.get(assetId) : undefined}
                  bookDir={bookDir}
                  sceneBreakGlyph={sceneBreakGlyph}
                  footnoteLabel={footnoteLabel}
                  isPhone={isPhone}
                  practice={practice?.key === draftKey ? practice : undefined}
                  hasAnyDraft={hasAnyDraft}
                  structuralBusy={structuralBusy}
                  maxTitleChars={maxTitleChars}
                  canTypeset={canTypeset}
                  selecting={selecting}
                  deleting={deleting}
                  markupTools={markupTools}
                  stageRef={stageRef}
                  storeApi={storeApi}
                  t={t}
                  locale={locale}
                  onOpenEditor={openBlockEditor}
                  onToggleSelect={toggleSelect}
                  onToggleKeepWithNext={toggleKeepWithNext}
                  onSplitChapter={runSpotSplit}
                  onDeleteBlock={deleteSingleBlock}
                  onOpenImages={setImagesModalOpen}
                  onMarkClick={handleMarkClick}
                  onSetTextDraft={setTextDraft}
                  onClearBlockError={clearTextBlockError}
                  onEditBlock={editBlock}
                  onSetActiveBlockKey={setActiveBlockKey}
                  onSetBlockFormatOverrides={setBlockFormatOverrides}
                  onSetPlainEnterErrorKey={setPlainEnterErrorKey}
                  onSetSelectionState={setSelectionState}
                  onSetMobileFormatOpenKey={setMobileFormatOpenKey}
                />
              );
            })}
          </div>

          {!atChapterEnd && (
            <QButton variant="secondary" size="sm" testId="btn-load-more-blocks" onClick={() => void loadMoreBlocks()}>
              {t('edit.loadMoreBlocks')} ({formatNumber(blockEnd(activeChapter), 0)}/{formatNumber(activeChapter.total_blocks, 0)})
            </QButton>
          )}
          {nextNeighbor && <ChapterSeamBottom neighbor={nextNeighbor} />}
          <TextChangeMarks nodeId={activeChapter.node_id} />
        </div>
      </div>
      <CanvasPill testId="text-pill" ariaLabel={t('ribbon.tab.manuscript')}>
        {selecting ? (
          <>
            <span role="status">{tp('structure.groupSelectedCount', selectedIndices.size)}</span>
            <PillDivider />
            <QButton
              variant="danger"
              size="xs"
              icon={<Trash2 size={13} />}
              disabled={selectedIndices.size === 0}
              held={deleting || structuralBusy || selectedDraft}
              title={selectedDraft ? t('toast.deleteBlockedByDrafts') : undefined}
              testId="btn-delete-selected-blocks"
              onClick={() => {
                const indices = Array.from(selectedIndices);
                void runDelete(activeChapter.node_id, indices, true);
              }}
            >
              {t('edit.deleteCount', { count: formatNumber(selectedIndices.size, 0) })}
            </QButton>
            <PillDivider />
            <QButton
              variant="ghost"
              size="xs"
              icon={<X size={14} />}
              ariaLabel={t('edit.clearSelection')}
              title={t('edit.clearSelection')}
              testId="btn-clear-selected-blocks"
              onClick={() => setTextSelection(null)}
            />
          </>
        ) : (
          <>
            <ChapterStepper chapter={activeChapter} />
            <PillDivider />
            {(['plain', 'markup'] as const).map((format) => (
              <QButton
                key={format}
                variant="ghost"
                size="xs"
                active={textEditFormat === format}
                pressed={textEditFormat === format}
                testId={format === 'plain' ? 'btn-plain-mode' : 'btn-toggle-markup-mode'}
                ariaLabel={format === 'markup' ? t('edit.markupMode') : undefined}
                title={format === 'markup' ? t('edit.markupModeTip') : undefined}
                onClick={() => chooseFormat(format)}
              >
                {t(format === 'plain' ? 'edit.formatPlain' : 'edit.formatMarkup')}
              </QButton>
            ))}
          </>
        )}
      </CanvasPill>
    </div>
  );
}
