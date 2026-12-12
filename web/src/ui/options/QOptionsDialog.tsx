import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronUp } from '../icons';
import { QButton } from '../QButton';
import { QDialog, QScrollCue } from '../QOverlays';
import { QPendingSpinner } from '../QPreviewStage';
import { QBadge } from '../QPrimitives';
import { QSegmentedControl } from '../QToggles';
import { scrollElementIntoContainer } from '../scroll';
import { useHorizontalScrollEdges } from '../useHorizontalScrollEdges';
import { useMediaQuery, usePhoneLayout } from '../useMediaQuery';
import { useVerticalScrollEdges } from '../useVerticalScrollEdges';
import {
  type OptionsDialogConfig,
  type OptionsFieldDef,
  type OptionsPreviewPartAttrs,
} from './optionsTypes';
import { QOptionsSheet } from './QOptionsSheet';
import { useOptionsState } from './useOptionsState';
import styles from './options.module.css';

const NARROW_RAIL_QUERY = '(max-width: 1024px)';

export type QOptionsDialogProps<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
> = OptionsDialogConfig<V, TPart, TView>;

/**
 * Shared options dialog shell (`Sections` pattern, `In the row, cut` long values).
 * Left 168px section/subject rail (collapsing to a horizontal strip at <= 1024px / phone),
 * middle preview stage with measured box and `Linked part` dimensions, and right 344px
 * property-sheet column showing one section at a time.
 */
export function QOptionsDialog<
  V extends object,
  TPart extends string = string,
  TView extends string = string,
>({
  open,
  onOpenChange,
  title,
  description,
  size = 'xl',
  testId,
  sections,
  values,
  bounds,
  onChange,
  preview,
  subjects,
  footer,
  labels,
  dirtyGuard,
  float,
  sideTop,
  initialSectionId,
  revealSelector,
  onFlushDrafts,
}: QOptionsDialogProps<V, TPart, TView>) {
  const phone = usePhoneLayout();
  const narrowRail = useMediaQuery(NARROW_RAIL_QUERY);

  const state = useOptionsState({
    open,
    sections,
    values,
    preview,
    initialSectionId,
    revealSelector,
    onChange,
    onFlushDrafts,
  });

  const railRef = useRef<HTMLDivElement | null>(null);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const setScrollNode = useCallback((node: HTMLDivElement | null) => {
    scrollRef.current = node;
    setScrollEl(node);
  }, []);
  const [figureEl, setFigureEl] = useState<HTMLDivElement | null>(null);
  const [box, setBox] = useState<{ w: number; h: number }>(() =>
    phone ? { w: 330, h: 138 } : { w: 560, h: 420 },
  );

  const [focusRequest, setFocusRequest] = useState<{ fieldId: string; seq: number } | null>(null);
  const handledFocusSeqRef = useRef(0);
  const primaryCloseRef = useRef<HTMLDivElement | null>(null);
  const resetWasFocusedRef = useRef(false);

  const railScroll = useHorizontalScrollEdges(
    railRef,
    `${open}:${narrowRail}:${state.visibleSections.length}`,
  );
  const sideScroll = useVerticalScrollEdges(scrollEl, open);

  // Measure the preview stage content box so schematic diagrams size floors cleanly in px.
  useLayoutEffect(() => {
    if (!open || !figureEl) return;
    const measure = () => {
      const cs = getComputedStyle(figureEl);
      const w = figureEl.clientWidth - (parseFloat(cs.paddingLeft) || 0) - (parseFloat(cs.paddingRight) || 0);
      const h = figureEl.clientHeight - (parseFloat(cs.paddingTop) || 0) - (parseFloat(cs.paddingBottom) || 0);
      if (w < 40 || h < 40) return;
      setBox((prev) =>
        Math.abs(prev.w - w) > 1 || Math.abs(prev.h - h) > 1 ? { w, h } : prev,
      );
    };
    measure();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(measure);
    observer.observe(figureEl);
    return () => observer.disconnect();
  }, [open, figureEl, state.folded, state.activeView]);

  // Keep the selected rail tab scrolled into view when the rail is a horizontal strip.
  useEffect(() => {
    const railEl = railRef.current;
    if (!open || !railEl) return;
    const selected = railEl.querySelector<HTMLElement>('[aria-selected="true"]');
    if (selected) {
      scrollElementIntoContainer(selected, {
        inline: 'nearest',
        block: 'nearest',
        behavior: 'auto',
        container: railEl,
      });
    }
  }, [open, state.sectionId, subjects?.activeId]);

  // Reset vertical scroll position on section switch, or scroll & focus the field jumped to from a part click.
  useEffect(() => {
    const scroller = scrollRef.current;
    if (!open || !scroller) return;
    if (focusRequest && focusRequest.seq !== handledFocusSeqRef.current) {
      const row = scroller.querySelector<HTMLElement>(
        `[data-field="${CSS.escape(focusRequest.fieldId)}"]`,
      );
      if (row) {
        handledFocusSeqRef.current = focusRequest.seq;
        scrollElementIntoContainer(row, { block: 'center', inline: 'nearest', container: scroller });
        const focusable = row.querySelector<HTMLElement>(
          'button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])',
        );
        focusable?.focus({ preventScroll: true });
        return;
      }
    }
    scroller.scrollTo({ top: 0 });
  }, [open, state.sectionId, focusRequest]);

  // When Reset Defaults becomes disabled right after clicking it, hand focus to the primary button.
  useEffect(() => {
    if (!resetWasFocusedRef.current) return;
    if (footer?.reset?.atDefaults) {
      resetWasFocusedRef.current = false;
      primaryCloseRef.current
        ?.querySelector<HTMLElement>('button:not(:disabled)')
        ?.focus({ preventScroll: true });
    }
  }, [footer?.reset?.atDefaults]);

  const handleOpenChange = useCallback(
    (next: boolean) => {
      if (!next) onFlushDrafts?.();
      onOpenChange(next);
    },
    [onFlushDrafts, onOpenChange],
  );

  const handlePartClick = useCallback(
    (part: TPart) => {
      const owner = state.locatePartOwner(part);
      if (!owner) return;
      setFocusRequest((prev) => ({ fieldId: owner.fieldId, seq: (prev?.seq ?? 0) + 1 }));
    },
    [state],
  );

  const isLinked = useCallback(
    (part: TPart | readonly TPart[]) => {
      if (state.activePart === null) return false;
      return Array.isArray(part)
        ? (part as readonly TPart[]).includes(state.activePart)
        : state.activePart === part;
    },
    [state.activePart],
  );

  const linkPartProps = useCallback(
    (part: TPart): OptionsPreviewPartAttrs<TPart> => ({
      'data-part': part,
      'data-link': part,
      'data-linked': state.activePart === part ? '' : undefined,
      onClick: () => handlePartClick(part),
    }),
    [state.activePart, handlePartClick],
  );

  const handleRailKeyDown = (ev: React.KeyboardEvent<HTMLDivElement>) => {
    const items = state.visibleSections;
    if (items.length < 2) return;
    const prevKey = narrowRail ? 'ArrowLeft' : 'ArrowUp';
    const nextKey = narrowRail ? 'ArrowRight' : 'ArrowDown';
    const currentIdx = items.findIndex((s) => s.id === state.sectionId);
    if (currentIdx < 0) return;

    let nextIdx = -1;
    if (ev.key === nextKey) nextIdx = (currentIdx + 1) % items.length;
    else if (ev.key === prevKey) nextIdx = (currentIdx - 1 + items.length) % items.length;
    else if (ev.key === 'Home') nextIdx = 0;
    else if (ev.key === 'End') nextIdx = items.length - 1;
    if (nextIdx < 0) return;

    ev.preventDefault();
    const target = items[nextIdx];
    state.selectSection(target.id);
    const btn = railRef.current?.querySelector<HTMLElement>(
      `[data-section-tab="${CSS.escape(target.id)}"]`,
    );
    btn?.focus();
  };

  const hasSectionRail = !subjects && state.visibleSections.length > 1;
  const hasRail = Boolean(subjects) || hasSectionRail;

  const previewResult = preview
    ? preview.render({
        view: state.activeView,
        values,
        box,
        phone,
        activePart: state.activePart,
        isLinked,
        onPartClick: handlePartClick,
        linkPartProps,
      })
    : null;

  const scaleBadge = previewResult?.notToScale ? (
    <QBadge
      tone="neutral"
      focusable={Boolean(previewResult.notToScaleTip)}
      title={previewResult.notToScaleTip}
      testId={previewResult.notToScaleTestId}
      className={styles.optStageFootBadge}
    >
      {previewResult.notToScaleLabel ?? 'Not to scale'}
    </QBadge>
  ) : null;

  const scaleInFoot = Boolean(phone || previewResult?.tools);
  const toggleLabel = state.folded
    ? (labels?.showPreview ?? 'Show preview')
    : (labels?.hidePreview ?? 'Hide preview');

  const bodyClassName = [
    styles.optBody,
    hasRail ? styles.optHasRail : '',
    !preview ? styles.optPlain : '',
  ]
    .filter(Boolean)
    .join(' ');

  const renderRail = () => {
    if (subjects) {
      const items = subjects.items(values);
      let lastGroup: string | undefined;
      return (
        <div
          ref={railRef}
          className={styles.optRail}
          role="listbox"
          aria-label={subjects.label}
          data-scroll-start={railScroll.canScrollStart ? '' : undefined}
          data-scroll-end={railScroll.canScrollEnd ? '' : undefined}
        >
          {subjects.top && <div className={styles.optRailTop}>{subjects.top}</div>}
          {items.map((item, idx) => {
            if (item.customRow) return <div key={`custom-${idx}`}>{item.customRow}</div>;
            const showGroup = item.group && item.group !== lastGroup;
            if (item.group) lastGroup = item.group;
            const selected = item.id !== undefined && item.id === subjects.activeId;
            return (
              <div key={item.id ?? idx}>
                {showGroup && <p className={styles.optRailLabel}>{item.group}</p>}
                <button
                  type="button"
                  role="option"
                  aria-selected={selected}
                  tabIndex={selected ? 0 : -1}
                  data-testid={item.testId}
                  className={`${styles.optRailItem} ${item.off ? styles.optRailItemOff : ''}`}
                  onClick={() => item.id && subjects.onSelect(item.id)}
                >
                  <span className={styles.optRailText}>{item.label}</span>
                  {item.meta && <span className={styles.optRailMeta}>{item.meta}</span>}
                </button>
              </div>
            );
          })}
        </div>
      );
    }

    if (!hasSectionRail) return null;

    return (
      <div
        ref={railRef}
        className={styles.optRail}
        role="tablist"
        aria-orientation={narrowRail ? 'horizontal' : 'vertical'}
        aria-label={title}
        data-q-slot="options-section-rail"
        data-scroll-start={railScroll.canScrollStart ? '' : undefined}
        data-scroll-end={railScroll.canScrollEnd ? '' : undefined}
        onKeyDown={handleRailKeyDown}
      >
        {state.visibleSections.map((sec) => {
          const selected = sec.id === state.sectionId;
          return (
            <button
              key={sec.id}
              type="button"
              role="tab"
              aria-selected={selected}
              tabIndex={selected ? 0 : -1}
              data-section-tab={sec.id}
              data-testid={sec.railTestId ?? `options-section-${sec.id}`}
              className={styles.optRailItem}
              onClick={() => state.selectSection(sec.id)}
            >
              <span className={styles.optRailText}>{sec.label}</span>
            </button>
          );
        })}
      </div>
    );
  };

  const offViewTab =
    preview?.offViewForPart && state.hoveredPart
      ? preview.offViewForPart(state.hoveredPart, state.activeView, values)
      : null;

  const renderStage = () => {
    if (!preview || !previewResult) return null;
    const hasFoot = Boolean(
      previewResult.caption ||
        previewResult.note ||
        previewResult.legend ||
        (scaleInFoot && scaleBadge),
    );
    return (
      <div
        className={styles.optStage}
        role="group"
        aria-label={preview.ariaLabel}
        data-view={state.activeView}
        data-collapsed={state.folded ? 'true' : undefined}
        data-testid={preview.testId}
        data-q-slot="options-stage"
      >
        <div className={styles.optStageBar} data-q-slot="preview-row">
          {state.availableViews.length > 1 && (
            <QSegmentedControl<TView>
              value={state.activeView}
              onChange={state.setActiveView}
              ariaLabel={preview.viewSwitchAriaLabel ?? preview.ariaLabel}
              testId={preview.viewSwitchTestId}
              linkedValue={offViewTab}
              options={state.availableViews.map((v) => ({
                value: v.id,
                label: v.label,
                icon: v.icon,
                testId: v.testId,
              }))}
            />
          )}
          <span className={styles.optStageTools}>
            {!phone && previewResult.tools}
            {!scaleInFoot && scaleBadge}
            <QButton
              variant="ghost"
              size="xs"
              className={styles.optFoldBtn}
              icon={
                state.folded ? (
                  <ChevronDown size={14} aria-hidden="true" />
                ) : (
                  <ChevronUp size={14} aria-hidden="true" />
                )
              }
              ariaLabel={toggleLabel}
              title={toggleLabel}
              ariaExpanded={!state.folded}
              testId={labels?.previewToggleTestId ?? 'btn-toggle-options-preview'}
              onClick={state.toggleFolded}
            />
          </span>
        </div>

        {phone && previewResult.phoneTools && !state.folded && (
          <div className={styles.optPhoneTools}>{previewResult.phoneTools}</div>
        )}

        <div
          ref={setFigureEl}
          className={styles.optFigure}
          data-agent-watch=""
          data-testid={preview.stageTestId}
          data-active-link={state.activePart ?? undefined}
          aria-busy={preview.pending ? true : undefined}
        >
          {previewResult.figure}
          {preview.pending !== undefined && (
            <span className={styles.optStagePending}>
              <QPendingSpinner
                pending={preview.pending}
                label={preview.pendingLabel}
                testId="preview-pending-spinner"
              />
            </span>
          )}
        </div>

        {hasFoot && (
          <div className={styles.optStageFoot}>
            {previewResult.caption && (
              <p className={styles.optCaption}>{previewResult.caption}</p>
            )}
            {previewResult.note && (
              <div className={styles.optCaptionNote}>{previewResult.note}</div>
            )}
            {previewResult.legend && (
              <div className={styles.optLegend}>{previewResult.legend}</div>
            )}
            {scaleInFoot && scaleBadge}
          </div>
        )}

        {previewResult.below && <div className={styles.optBelow}>{previewResult.below}</div>}
      </div>
    );
  };

  const renderSide = () => (
    <div className={styles.optSide}>
      {subjects?.head && <div className={styles.optSideHead}>{subjects.head}</div>}
      {subjects && state.visibleSections.length > 1 && (
        <div
          className={styles.optSideTabs}
          role="tablist"
          aria-label={subjects.tabsLabel ?? title}
        >
          {state.visibleSections.map((sec) => {
            const selected = sec.id === state.sectionId;
            return (
              <button
                key={sec.id}
                type="button"
                role="tab"
                aria-selected={selected}
                tabIndex={selected ? 0 : -1}
                data-testid={sec.railTestId ?? `options-section-${sec.id}`}
                className={styles.optSideTab}
                onClick={() => state.selectSection(sec.id)}
              >
                {sec.label}
              </button>
            );
          })}
        </div>
      )}
      <div
        ref={setScrollNode}
        className={styles.optScroll}
        role="tabpanel"
        aria-label={state.activeSection.label}
        data-q-slot="options-scroll"
      >
        {sideTop}
        <QOptionsSheet<V, TPart, TView>
          section={state.activeSection}
          values={values}
          bounds={bounds}
          hideHeading={Boolean(subjects) || state.visibleSections.length < 2}
          onChange={(patch, field?: OptionsFieldDef<V, TPart, TView>) => {
            if (field) state.handleFieldChange(patch, field, state.activeSection);
            else onChange(patch);
          }}
          onPartHover={state.setHoveredPart}
          onFieldFocus={(field, partOverride, viewOverride) =>
            state.handleFieldFocus(field, state.activeSection, partOverride, viewOverride)
          }
          onFieldBlur={() => state.setFocusedPart(null)}
        />
      </div>
      <QScrollCue visible={sideScroll.canScrollBottom} />
    </div>
  );

  return (
    <QDialog
      open={open}
      onOpenChange={handleOpenChange}
      title={title}
      description={description}
      size={size}
      bodyLayout="fill"
      testId={testId}
      dirtyGuard={dirtyGuard}
      footer={
        footer
          ? (actions) => (
              <div className={styles.optFooter}>
                <span className={styles.optFooterStart}>
                  {footer.start}
                  {footer.reset && (
                    <QButton
                      variant="ghost"
                      size="sm"
                      icon={footer.reset.icon}
                      disabled={footer.reset.atDefaults}
                      title={footer.reset.title}
                      testId={footer.reset.testId}
                      onClick={() => {
                        resetWasFocusedRef.current = true;
                        void footer.reset?.onReset();
                      }}
                    >
                      {footer.reset.label}
                    </QButton>
                  )}
                </span>
                <span ref={primaryCloseRef} className={styles.optFooterEnd}>
                  {footer.end ? (
                    footer.end(actions)
                  ) : (
                    <QButton
                      variant="primary"
                      size="sm"
                      ariaLabel={footer.closeAriaLabel}
                      testId={footer.closeTestId}
                      onClick={actions.requestClose}
                    >
                      {footer.closeLabel ?? 'Close'}
                    </QButton>
                  )}
                </span>
              </div>
            )
          : undefined
      }
    >
      <div className={bodyClassName} data-q-slot="options-dialog-body">
        {float}
        {renderRail()}
        {renderStage()}
        {renderSide()}
      </div>
    </QDialog>
  );
}
