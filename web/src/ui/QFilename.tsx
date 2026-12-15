import { useLayoutEffect, useRef, useState } from 'react';
import { fitFilename, type filenameEdges } from './filename';
import styles from './QFilename.module.css';

interface FilenameProps {
  name: string;
  edges?: ReturnType<typeof filenameEdges>;
  fixed?: boolean;
  /** Only when there is no existing row action that can reveal the name on focus. */
  focusable?: boolean;
}

// Only used for overflowing labels. Measure each candidate as one run because cutting
// changes shaping at the join. Reuse a single context, with no page layout per candidate.
let ruler: CanvasRenderingContext2D | null | undefined;
function measureIn(element: HTMLElement) {
  if (ruler === undefined) ruler = document.createElement('canvas').getContext('2d');
  const context = ruler;
  if (!context) return null;
  const style = getComputedStyle(element);
  context.font = [style.fontStyle, style.fontWeight, style.fontSize, style.fontFamily].join(' ');
  return (text: string) => context.measureText(text).width;
}

// A mounted row can resize at either end of a font swap. Deliver both entries together
// so a virtual list shares one observer and fits each changed name only once per batch.
const labels = new WeakMap<Element, () => void>();
let resize: ResizeObserver | undefined;
function observeLabel(box: Element, source: Element, fit: () => void) {
  resize ??= new ResizeObserver((entries) => {
    const pending = new Set(entries.map((entry) => labels.get(entry.target)));
    for (const update of pending) update?.();
  });
  for (const element of [box, source]) {
    labels.set(element, fit);
    resize.observe(element);
  }
  return () => {
    for (const element of [box, source]) {
      labels.delete(element);
      resize?.unobserve(element);
    }
  };
}

/** Keep the original text available for copying and assistive tech, including archive paths. */
export function QFilename({ name, edges, fixed = false, focusable = false }: FilenameProps) {
  const label = useRef<HTMLSpanElement>(null);
  const source = useRef<HTMLSpanElement>(null);
  const [fit, setFit] = useState<{ name: string; label: string } | null>(null);
  const { start, end } = edges?.get(name) ?? { start: 0, end: 0 };

  useLayoutEffect(() => {
    const box = label.current;
    const full = source.current;
    if (!box || !full || typeof ResizeObserver === 'undefined') return;
    return observeLabel(box, full, () => {
      const available = box.getBoundingClientRect();
      const natural = full.getBoundingClientRect();
      if (!available.width || (natural.width <= available.width && natural.height <= available.height)) {
        setFit(null);
        return;
      }
      const measure = measureIn(full);
      // The natural width calibrates the canvas except when the source already wraps.
      const width = measure && natural.width > available.width
        ? available.width * measure(name) / natural.width
        : available.width;
      const label = measure && fitFilename(name, { start, end }, width, measure, fixed);
      setFit({ name, label: label ?? name });
    });
  }, [name, start, end, fixed]);

  // A virtualized row can receive a new name before the next resize delivery.
  const display = fit?.name === name ? fit.label : null;
  const truncated = display !== null && (fixed || display !== name);
  return (
    <span
      ref={label}
      className={styles.label}
      data-q-slot="filename"
      data-q-user-text=""
      data-q-tip={truncated ? name : undefined}
      tabIndex={truncated && focusable ? 0 : undefined}
    >
      <bdi ref={source} className={styles.source} data-hidden={display !== null || undefined}>{name}</bdi>
      {display !== null && (
        <bdi aria-hidden="true" className={styles.display} data-fixed={fixed || undefined} data-display={display} />
      )}
    </span>
  );
}
