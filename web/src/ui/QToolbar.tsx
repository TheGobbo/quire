import { Toolbar, ToolbarGroup, ToolbarSeparator } from '@ui-sdk/react/toolbar';
import React, { useCallback, useEffect, useRef, useState } from 'react';
import { ChevronLeft, ChevronRight } from './icons';
import styles from './ui.module.css';

/** Share of the visible track one scroll button click moves. */
const SCROLL_STEP = 0.8;

/**
 * Shared ribbon toolbar; layout invariants are enforced by `e2e/13-ribbon-layout.spec.ts`.
 * The groups scroll inside a track, and a trailing pinned group (with the separator before it)
 * sits outside the track so it never covers the commands it follows.
 */
export function QToolbar({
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
  const items = React.Children.toArray(children);
  const last = items.at(-1);
  let pinned: React.ReactNode[] = [];
  if (React.isValidElement<{ pinned?: boolean }>(last) && last.type === QToolbarGroup && last.props.pinned) {
    const before = items.at(-2);
    const cut = React.isValidElement(before) && before.type === QToolbarSeparator ? 2 : 1;
    pinned = items.splice(items.length - cut, cut);
  }

  const trackRef = useRef<HTMLDivElement>(null);
  const [canScrollStart, setCanScrollStart] = useState(false);
  const [canScrollEnd, setCanScrollEnd] = useState(false);

  const measure = useCallback(() => {
    const track = trackRef.current;
    if (!track) return;
    // RTL scroll offsets run from 0 toward negative values, so the distance from the start is absolute.
    const offset = Math.abs(track.scrollLeft);
    const max = track.scrollWidth - track.clientWidth;
    setCanScrollStart(offset > 1);
    setCanScrollEnd(offset < max - 1);
  }, []);

  useEffect(() => {
    const track = trackRef.current;
    if (!track) return;
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(track);
    for (const child of track.children) observer.observe(child);
    track.addEventListener('scroll', measure, { passive: true });
    return () => {
      observer.disconnect();
      track.removeEventListener('scroll', measure);
    };
  }, [measure]);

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
        {/* Pointer affordances only: arrow keys already reach every command and scroll it into view. */}
        {canScrollStart && (
          <button
            type="button"
            tabIndex={-1}
            className={styles.toolbarScroll}
            data-q-slot="ribbon-scroll-prev"
            aria-label={scrollLeftLabel}
            title={scrollLeftLabel}
            onClick={() => scrollTrack(false)}
          >
            <ChevronLeft size={14} />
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
            title={scrollRightLabel}
            onClick={() => scrollTrack(true)}
          >
            <ChevronRight size={14} />
          </button>
        )}
      </div>
      {pinned}
    </Toolbar>
  );
}

export function QToolbarGroup({
  label,
  children,
  disabled,
  pinned = false,
}: {
  label: string;
  children: React.ReactNode;
  disabled?: boolean;
  /** Keep this group visible after the scrolling track. Only a toolbar's last group can be pinned. */
  pinned?: boolean;
}) {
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
  return <ToolbarSeparator data-q-slot="ribbon-separator" className={styles.toolbarSeparator} />;
}
