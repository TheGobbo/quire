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
    // A font swap can change the text width while the space available stays the same.
    const resize = new ResizeObserver(() => {
      const width = box.getBoundingClientRect().width;
      const natural = full.getBoundingClientRect().width;
      if (!width || natural <= width) {
        setFit(null);
        return;
      }
      const measure = measureIn(full);
      const short = measure && fitFilename(name, { start, end }, width * measure(name) / natural, measure, fixed);
      setFit({ name, label: short ?? name });
    });
    resize.observe(box);
    resize.observe(full);
    return () => resize.disconnect();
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
