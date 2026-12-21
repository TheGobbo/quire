import { type RefObject, useEffect, useMemo, useRef, useState } from 'react';
import type { ChapterView, NodeKind, NodeSummary } from '@/client/types';
import { useInFlight } from '@/features/ribbon/useInFlight';
import { SectionMenu } from '@/features/structure/SectionMenu';
import { type MessageKey, useI18n } from '@/i18n';
import type { EditTextMark } from '@/state/store/types';
import { nodeDisplayTitle } from '@/state/structureTree';
import { useStudioShallow } from '@/state/studioStore';
import { QButton, QInput, QSelect, QSwitch, scrollElementIntoContainer } from '@/ui';
import { BookPages } from '@/ui/icons';
import { InlineRuns } from './InlineRuns';
import styles from './TitleSlip.module.css';

const NODE_KIND_KEYS: Record<NodeKind, MessageKey> = {
  front_matter: 'structure.kind.front_matter',
  part: 'structure.kind.part',
  volume: 'structure.kind.volume',
  book: 'structure.kind.book',
  chapter: 'structure.kind.chapter',
  back_matter: 'structure.kind.back_matter',
};

/** The kinds a chapter takes in place; a chapter of another kind keeps its own as an option. */
const SLIP_KINDS: readonly NodeKind[] = ['chapter', 'front_matter', 'back_matter'];

export interface ChapterTitleMarks {
  /** Find and review marks on the title, drawn by `InlineRuns`. */
  marks: readonly EditTextMark[] | undefined;
  /** The current Find match is in the title. */
  findHit: boolean;
  /** Draw each mark's result instead of the current text. */
  showAfter: boolean;
  footnoteLabel: string;
  onClickMark: (key: string) => void;
}

/**
 * The shown chapter's title with its find marks. On the slip it wraps, and `onRename` makes it
 * the button that opens the rename field; in the head it keeps to one line with a full-text tip.
 */
export function ChapterTitleHeading({
  chapter,
  marks,
  findHit,
  showAfter,
  footnoteLabel,
  onClickMark,
  variant,
  onRename,
  renameRef,
}: ChapterTitleMarks & {
  chapter: ChapterView;
  variant: 'slip' | 'head';
  onRename?: () => void;
  renameRef?: RefObject<HTMLButtonElement | null>;
}) {
  const { t } = useI18n();
  const runs = (
    <InlineRuns
      fallbackText={marks ? chapter.title : nodeDisplayTitle(chapter)}
      footnoteLabel={footnoteLabel}
      marks={marks}
      showAfter={showAfter}
      onClickMark={onClickMark}
    />
  );
  return (
    <h2
      className={variant === 'slip' ? styles.title : styles.headTitle}
      data-find-hit={findHit || undefined}
      ref={(heading) => {
        if (!heading) return;
        if (variant === 'head') heading.title = heading.textContent ?? '';
        // A one-line title scrolls sideways to its current match; a wrapping one has nothing to scroll.
        const hit = findHit && heading.querySelector('mark[aria-current=true]');
        if (hit) scrollElementIntoContainer(hit, { container: heading, inline: 'nearest' });
        else heading.scrollLeft = 0;
      }}
    >
      {onRename ? (
        <button
          ref={renameRef}
          type="button"
          className={styles.titleButton}
          data-q-tip={t('slip.renameTip')}
          data-testid="slip-title"
          onClick={onRename}
        >
          {runs}
        </button>
      ) : (
        runs
      )}
    </h2>
  );
}

/**
 * The head of the chapter's paper: its kind, title, print inclusion, size and Section Menu, each
 * edited in place. Mount it with `key` set to the chapter id, so a rename in progress belongs to
 * one chapter.
 */
export function TitleSlip({ chapter, ...titleMarks }: ChapterTitleMarks & { chapter: ChapterView }) {
  const { t, tp, formatNumber } = useI18n();
  const { structure, canEdit, canExclude, updateNode, setNodeExcluded } = useStudioShallow((s) => ({
    structure: s.structure,
    canEdit: s.capabilities.can_edit_structure,
    canExclude: s.capabilities.can_split_volumes,
    updateNode: s.updateNode,
    setNodeExcluded: s.setNodeExcluded,
  }));
  const nodeId = chapter.node_id;
  const displayTitle = nodeDisplayTitle(chapter);

  // A chapter no book lists is left out of print, unless no book lists any chapter yet.
  const inPrint = useMemo(() => {
    const printed = new Set(structure?.volumes.flatMap((v) => v.node_ids ?? []));
    return printed.size === 0 || printed.has(nodeId);
  }, [structure, nodeId]);
  const [kindPending, runKind] = useInFlight();
  const [printPending, runPrint] = useInFlight();
  const [renaming, runRename] = useInFlight();

  // `draft` is the rename field's text, `null` while the title shows. `openRef` follows it
  // synchronously, so the blur that follows a commit or Escape cannot commit a second time.
  const [draft, setDraft] = useState<string | null>(null);
  const openRef = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const renameRef = useRef<HTMLButtonElement>(null);
  const refocusRef = useRef(false);
  const editing = draft !== null;

  useEffect(() => {
    if (editing) {
      inputRef.current?.focus();
      inputRef.current?.select();
    } else if (refocusRef.current) {
      refocusRef.current = false;
      renameRef.current?.focus();
    }
  }, [editing]);

  const open = () => {
    openRef.current = true;
    setDraft(chapter.title);
  };
  const close = (refocus: boolean) => {
    openRef.current = false;
    refocusRef.current = refocus;
    setDraft(null);
  };
  // A title the chapter already has, or a blank one for a titled chapter, closes the field
  // unsent, as Edit Section refuses a blank title. A refused write keeps the field and its text.
  const commit = (refocus: boolean) => {
    if (!openRef.current || draft === null) return;
    const title = draft.trim();
    const was = chapter.title.trim();
    if (title === was || (was !== '' && title === '')) {
      close(refocus);
      return;
    }
    void runRename(async () => {
      if (await updateNode(nodeId, title)) close(refocus);
    });
  };

  const kindOptions = (SLIP_KINDS.includes(chapter.kind) ? SLIP_KINDS : [...SLIP_KINDS, chapter.kind]).map(
    (kind) => ({ value: kind, label: t(NODE_KIND_KEYS[kind]) }),
  );

  return (
    <div className={styles.slip} data-testid="title-slip">
      <div className={styles.bar}>
        <QSelect<NodeKind>
          compact
          value={chapter.kind}
          options={kindOptions}
          ariaLabel={t('structure.nodeKind')}
          disabled={!canEdit || kindPending}
          testId="slip-kind"
          onChange={(kind) => {
            if (kind !== chapter.kind) void runKind(() => updateNode(nodeId, undefined, kind));
          }}
        />
        <span className={styles.meta}>
          {tp('slip.words', chapter.word_count, { count: formatNumber(chapter.word_count, 0) })}
          <span aria-hidden="true"> · </span>
          {tp('slip.blocks', chapter.total_blocks, { count: formatNumber(chapter.total_blocks, 0) })}
        </span>
        <span className={styles.barEnd}>
          <QSwitch
            label={t('slip.inPrint')}
            checked={inPrint}
            disabled={!canExclude || printPending}
            testId="slip-in-print"
            onChange={(next) => void runPrint(() => setNodeExcluded(nodeId, !next))}
          />
          <SectionMenu nodeId={nodeId} title={displayTitle} surface="slip" testId="slip-section-menu" />
        </span>
      </div>
      {editing ? (
        <QInput
          inputRef={inputRef}
          className={styles.titleField}
          ariaLabel={t('structure.nodeTitle')}
          value={draft}
          placeholder={chapter.display_title ?? undefined}
          readOnly={renaming}
          testId="slip-title-input"
          onChange={setDraft}
          onEnter={() => commit(true)}
          onBlur={() => commit(false)}
          onKeyDown={(e) => {
            if (e.key !== 'Escape') return;
            // Escape belongs to this field: it must not also close Find or a panel behind it.
            e.preventDefault();
            e.stopPropagation();
            if (!renaming) close(true);
          }}
        />
      ) : (
        <ChapterTitleHeading
          chapter={chapter}
          {...titleMarks}
          variant="slip"
          onRename={canEdit ? open : undefined}
          renameRef={renameRef}
        />
      )}
    </div>
  );
}

/**
 * The card shown above a container's first chapter while the container is selected: it prints as
 * a divider page, which is designed in Book Pages, and is edited or ungrouped as a whole.
 */
export function DividerSlip({ container, canTypeset }: { container: NodeSummary; canTypeset: boolean }) {
  const { t } = useI18n();
  const { setPageDesignTarget, setRenameNodeTarget, ungroupLiterary, structuralBusy } = useStudioShallow((s) => ({
    setPageDesignTarget: s.setPageDesignTarget,
    setRenameNodeTarget: s.setRenameNodeTarget,
    ungroupLiterary: s.ungroupLiterary,
    structuralBusy: s.structuralBusy,
  }));
  const [ungrouping, runUngroup] = useInFlight();
  const title = nodeDisplayTitle(container);
  return (
    <div className={styles.divider} data-testid="divider-slip">
      <p className={styles.dividerHead}>
        <strong className={styles.dividerTitle} data-q-user-text="">
          {title}
        </strong>
        <span aria-hidden="true"> · </span>
        <span className={styles.dividerKind}>{t(NODE_KIND_KEYS[container.kind])}</span>
      </p>
      <p className={styles.dividerNote}>{t('slip.dividerNote')}</p>
      <div className={styles.dividerActions}>
        <QButton
          variant="secondary"
          size="xs"
          icon={<BookPages size={13} />}
          title={t('tip.bookPages')}
          disabled={!canTypeset}
          testId="divider-slip-design"
          onClick={() => setPageDesignTarget({ kind: 'divider_page', nodeId: container.id, title })}
        >
          {t('slip.designDivider')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          held={structuralBusy}
          testId="divider-slip-edit"
          onClick={() => setRenameNodeTarget(container.id)}
        >
          {t('structure.renameTitle')}
        </QButton>
        <QButton
          variant="ghost"
          size="xs"
          busy={ungrouping}
          held={structuralBusy && !ungrouping}
          testId="divider-slip-ungroup"
          onClick={() => runUngroup(() => ungroupLiterary(container.id))}
        >
          {t('structure.ungroupSelected')}
        </QButton>
      </div>
    </div>
  );
}
