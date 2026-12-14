import { Toolbar, ToolbarGroup, ToolbarSeparator } from '@ui-sdk/react/toolbar';
import React, { createContext, useCallback, useContext, useLayoutEffect, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight } from './icons';
import { QScrollCue } from './QOverlays';
import { QSectionHeading } from './QPrimitives';
import { matchesMedia } from './useMediaQuery';
import { useVerticalScrollEdges } from './useVerticalScrollEdges';
import styles from './buttons.module.css';
import overlayStyles from './overlays.module.css';

/** Share of the visible track one scroll button click moves. */
const SCROLL_STEP = 0.7;
/** Below this toolbar width, trailing pinned groups join the scroll track so other controls stay usable. */
const TOOLBAR_UNPIN_WIDTH = 540;

export type QToolbarVariant = 'ribbon' | 'sheet';

interface ToolbarContextValue {
  variant: QToolbarVariant;
  onSheetAction?: () => void;
}

const ToolbarContext = createContext<ToolbarContextValue>({ variant: 'ribbon' });

/** Context provider allowing ribbon tabs to mount inside a phone `QSheet` with zero duplication. */
export function QToolbarVariantProvider({
  variant,
  onSheetAction,
  children,
}: {
  variant: QToolbarVariant;
  onSheetAction?: () => void;
  children: React.ReactNode;
}) {
  return (
    <ToolbarContext.Provider value={{ variant, onSheetAction }}>
      {children}
    </ToolbarContext.Provider>
  );
}

export function useToolbarContext(): ToolbarContextValue {
  return useContext(ToolbarContext);
}

/**
 * Shared ribbon toolbar; layout invariants are enforced by `e2e/13-ribbon-layout.spec.ts`.
 * The groups scroll inside a track, and a trailing pinned group (with the separator before it)
 * sits outside the track so it never covers the commands it follows.
 *
 * When rendered with `variant="sheet"` (or inside `QToolbarVariantProvider variant="sheet"`),
 * groups render as ruled sections, commands in a 2-column 44px touch grid, inputs/selects with
 * visible labels, and trailing output commands in a pinned 56px sheet footer.
 */
export function QToolbar({
  children,
  ariaLabel,
  testId,
  scrollLeftLabel,
  scrollRightLabel,
  variant,
  onSheetAction,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  scrollLeftLabel?: string;
  scrollRightLabel?: string;
  variant?: QToolbarVariant;
  onSheetAction?: () => void;
}) {
  const ctx = useToolbarContext();
  const resolvedVariant = variant ?? ctx.variant;
  const resolvedSheetAction = onSheetAction ?? ctx.onSheetAction;

  if (resolvedVariant === 'sheet') {
    return (
      <QSheetToolbar
        ariaLabel={ariaLabel}
        testId={testId}
        onSheetAction={resolvedSheetAction}
      >
        {children}
      </QSheetToolbar>
    );
  }

  return (
    <QRibbonToolbar
      ariaLabel={ariaLabel}
      testId={testId}
      scrollLeftLabel={scrollLeftLabel}
      scrollRightLabel={scrollRightLabel}
    >
      {children}
    </QRibbonToolbar>
  );
}

function QSheetToolbar({
  children,
  ariaLabel,
  testId,
  onSheetAction,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  onSheetAction?: () => void;
}) {
  const [bodyEl, setBodyEl] = useState<HTMLDivElement | null>(null);
  const bodyScroll = useVerticalScrollEdges(bodyEl, true);

  const bodyNodes: React.ReactNode[] = [];
  const footerNodes: React.ReactNode[] = [];

  for (const child of React.Children.toArray(children)) {
    if (!React.isValidElement(child)) {
      bodyNodes.push(child);
      continue;
    }
    if (child.type === QToolbarSeparator) continue;
    if (child.type === QToolbarGroup) {
      const props = child.props as QToolbarGroupProps;
      const groupChildren = React.Children.toArray(props.children);
      if (props.sheetFooterOnly) {
        footerNodes.push(...groupChildren);
        continue;
      }
      const kept: React.ReactNode[] = [];
      for (const item of groupChildren) {
        if (
          React.isValidElement<{ sheetFooter?: boolean }>(item) &&
          item.props.sheetFooter
        ) {
          footerNodes.push(item);
        } else {
          kept.push(item);
        }
      }
      if (kept.length > 0) {
        bodyNodes.push(React.cloneElement(child, {}, kept));
      }
      continue;
    }
    bodyNodes.push(child);
  }

  return (
    <ToolbarContext.Provider value={{ variant: 'sheet', onSheetAction }}>
      <div
        role="group"
        aria-label={ariaLabel}
        data-testid={testId}
        data-q-slot="sheet-toolbar"
        className={styles.sheetToolbar}
      >
        <div className={overlayStyles.dialogBodyWrap}>
          <div ref={setBodyEl} className={styles.sheetToolbarBody}>
            {bodyNodes}
          </div>
          <QScrollCue visible={bodyScroll.canScrollBottom} />
        </div>
        {footerNodes.length > 0 && (
          <div
            className={`${overlayStyles.sheetFooter} ${
              footerNodes.length === 1 ? overlayStyles.sheetFooterSingle : overlayStyles.sheetFooterSplit
            }`}
            data-q-dialog-footer=""
            data-q-sheet-footer-actions=""
          >
            {footerNodes}
          </div>
        )}
      </div>
    </ToolbarContext.Provider>
  );
}

function QRibbonToolbar({
  children,
  ariaLabel,
  testId,
  scrollLeftLabel,
  scrollRightLabel,
}: {
  children: React.ReactNode;
  ariaLabel: string;
  testId?: string;
  scrollLeftLabel?: string;
  scrollRightLabel?: string;
}) {
  const trackRef = useRef<HTMLDivElement>(null);
  const [unpinTrailing, setUnpinTrailing] = useState(() =>
    matchesMedia(`(max-width: ${TOOLBAR_UNPIN_WIDTH - 1}px)`),
  );

  const items = React.Children.toArray(children);
  const last = items.at(-1);
  let pinned: React.ReactNode[] = [];
  if (
    !unpinTrailing &&
    React.isValidElement<{ pinned?: boolean }>(last) &&
    last.type === QToolbarGroup &&
    last.props.pinned
  ) {
    const before = items.at(-2);
    const cut = React.isValidElement(before) && before.type === QToolbarSeparator ? 2 : 1;
    pinned = items.splice(items.length - cut, cut);
  }

  const [canScrollStart, setCanScrollStart] = useState(false);
  const [canScrollEnd, setCanScrollEnd] = useState(false);

  const measure = useCallback(() => {
    const track = trackRef.current;
    if (!track) return;
    // The arrows consume track width. Once the commands fit without them, release both gutters.
    if (track.parentElement && track.scrollWidth <= track.parentElement.clientWidth + 1) {
      setCanScrollStart(false);
      setCanScrollEnd(false);
      return;
    }
    // RTL scroll offsets run from 0 toward negative values, so the distance from the start is absolute.
    const offset = Math.abs(track.scrollLeft);
    const max = track.scrollWidth - track.clientWidth;
    setCanScrollStart(offset > 1);
    setCanScrollEnd(offset < max - 1);
  }, []);

  useLayoutEffect(() => {
    const track = trackRef.current;
    if (!track) return;
    const toolbar = track.closest<HTMLElement>('[data-q-slot="ribbon-toolbar"]');
    const mediaQuery = `(max-width: ${TOOLBAR_UNPIN_WIDTH - 1}px)`;
    const syncWidth = () => {
      if (!toolbar) return;
      const width = toolbar.clientWidth;
      const narrow = width > 0 ? width < TOOLBAR_UNPIN_WIDTH : matchesMedia(mediaQuery);
      setUnpinTrailing((prev) => (prev === narrow ? prev : narrow));
      if (width > 0) measure();
    };
    syncWidth();
    const observer = new ResizeObserver(syncWidth);
    if (toolbar) observer.observe(toolbar);
    observer.observe(track);
    for (const child of track.children) observer.observe(child);
    const mql =
      typeof window !== 'undefined' && typeof window.matchMedia === 'function'
        ? window.matchMedia(mediaQuery)
        : null;
    mql?.addEventListener('change', syncWidth);
    track.addEventListener('scroll', measure, { passive: true });
    return () => {
      observer.disconnect();
      mql?.removeEventListener('change', syncWidth);
      track.removeEventListener('scroll', measure);
    };
  }, [measure, unpinTrailing]);

  const scrollTrack = (towardEnd: boolean) => {
    const track = trackRef.current;
    if (!track) return;
    const rtl = getComputedStyle(track).direction === 'rtl';
    const step = track.clientWidth * SCROLL_STEP * (towardEnd ? 1 : -1) * (rtl ? -1 : 1);
    track.scrollBy({ left: step, behavior: 'smooth' });
  };

  return (
    <Toolbar
      orientation="horizontal"
      aria-label={ariaLabel}
      data-testid={testId}
      data-q-slot="ribbon-toolbar"
      className={styles.toolbar}
    >
      <div
        className={styles.toolbarTrackWrap}
        data-q-slot="ribbon-track-wrap"
        data-scroll-start={canScrollStart ? '' : undefined}
        data-scroll-end={canScrollEnd ? '' : undefined}
      >
        {/* Pointer affordances only: non-focusable, no tooltip per §2.3 (a tip needs a focusable owner). */}
        {canScrollStart && (
          <button
            type="button"
            tabIndex={-1}
            className={styles.toolbarScroll}
            data-q-slot="ribbon-scroll-prev"
            aria-label={scrollLeftLabel}
            onClick={() => scrollTrack(false)}
          >
            <ChevronLeft size={14} aria-hidden="true" />
          </button>
        )}
        <div ref={trackRef} className={styles.toolbarTrack} data-q-slot="ribbon-track">
          {items}
        </div>
        {canScrollEnd && (
          <button
            type="button"
            tabIndex={-1}
            className={styles.toolbarScroll}
            data-q-slot="ribbon-scroll-next"
            aria-label={scrollRightLabel}
            onClick={() => scrollTrack(true)}
          >
            <ChevronRight size={14} aria-hidden="true" />
          </button>
        )}
      </div>
      {pinned}
    </Toolbar>
  );
}

export interface QToolbarGroupProps {
  label: string;
  children: React.ReactNode;
  disabled?: boolean;
  /** Keep this group visible after the scrolling track. Only a toolbar's last group can be pinned. */
  pinned?: boolean;
  /** In `sheet` variant, lift all children directly into the fixed sheet footer (omit section head). */
  sheetFooterOnly?: boolean;
}

export function QToolbarGroup({
  label,
  children,
  disabled,
  pinned = false,
}: QToolbarGroupProps) {
  const { variant } = useToolbarContext();

  if (variant === 'sheet') {
    const kids = React.Children.toArray(children);
    const allRibbonCommands =
      kids.length > 0 &&
      kids.every(
        (child) =>
          React.isValidElement<{ variant?: string }>(child) &&
          typeof child.type === 'function' &&
          (child.type as { displayName?: string }).displayName === 'QButton' &&
          (child.props.variant === 'ribbon' || child.props.variant === 'ribbonPrimary'),
      );
    return (
      <section
        className={styles.sheetSection}
        data-q-slot="sheet-group"
        data-disabled={disabled ? '' : undefined}
      >
        <QSectionHeading ruled as="h3">
          {label}
        </QSectionHeading>
        <div
          className={allRibbonCommands ? styles.sheetCmdGrid : styles.sheetFieldStack}
          data-q-slot="sheet-group-body"
        >
          {children}
        </div>
      </section>
    );
  }

  return (
    <ToolbarGroup
      disabled={disabled}
      data-q-slot="ribbon-group"
      data-q-pinned={pinned ? '' : undefined}
      className={styles.toolbarGroup}
    >
      <div className={styles.toolbarGroupBody} data-q-slot="ribbon-group-body">
        {children}
      </div>
      <div className={styles.toolbarGroupLabel} data-q-slot="ribbon-group-label">
        {label}
      </div>
    </ToolbarGroup>
  );
}

export function QToolbarSeparator() {
  const { variant } = useToolbarContext();
  if (variant === 'sheet') return null;
  return <ToolbarSeparator data-q-slot="ribbon-separator" className={styles.toolbarSeparator} />;
}
