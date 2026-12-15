import type { CSSProperties, ReactNode } from 'react';
import { FoldGuides } from '@/components/FoldGuides';
import { DiagramBook } from '@/ui/diagram';
import type { SheetDiagramGeo } from './imposeDiagramGeometry';
import type { ImposePreviewTab } from './imposeOptionsModel';
import styles from './ImposeOptions.module.css';

type CssVars = CSSProperties & Record<`--${string}`, string | number | undefined>;
type DataAttrs = Record<`data-${string}`, string | number | undefined>;

/** Shared by the light table and creep diagrams. Padding has no page number. */
export function SheetNumber({ label, angle }: { label: number | null; angle: number }) {
  if (label === null) return null;
  return (
    <span
      className={styles.dgBlockNumber}
      data-page-label={label}
      style={{ transform: `rotate(${angle}deg)` }}
    >
      {label}
      {angle !== 0 && (
        <i className={styles.dgCellBaseline} data-testid="impose-preview-turned-baseline" />
      )}
    </span>
  );
}

export function SheetGuides({ g }: { g: SheetDiagramGeo }) {
  return (
    <FoldGuides
      testId="schematic-guides"
      vertical={g.vFolds.map((x) => x / g.W)}
      horizontal={g.hFolds.map((y) => y / g.H)}
    />
  );
}

export interface ImposeFigureProps {
  /** The preview view this figure draws (`data-tab`). */
  tab: ImposePreviewTab;
  /** The Creep sub-view (`data-view`), on Creep figures only. */
  view?: string;
  testId: string;
  data?: DataAttrs;
  children: ReactNode;
}

/**
 * The root of one Impose preview figure. It wraps the schematic book at the book's own size and
 * carries the figure's test id, its view, and the data attributes that report what it draws.
 */
export function ImposeFigure({ tab, view, testId, data, children }: ImposeFigureProps) {
  return (
    <div className={styles.figure} data-tab={tab} data-view={view} data-testid={testId} {...data}>
      {children}
    </div>
  );
}

export interface ImposeSheetFigureProps extends Omit<ImposeFigureProps, 'children'> {
  g: SheetDiagramGeo;
  rotated: boolean;
  ariaLabel: string;
  tip?: string;
  children: ReactNode;
}

/**
 * A sheet figure (Front / Back, Duplex, Creep sheet). The sheet is drawn in its true orientation;
 * Rotate view turns the drawing a quarter and swaps the frame. `data-frame` is the drawn frame,
 * width then height, in drawing units.
 */
export function ImposeSheetFigure({ g, rotated, ariaLabel, tip, data, children, ...figure }: ImposeSheetFigureProps) {
  const w = rotated ? g.H : g.W;
  const h = rotated ? g.W : g.H;
  return (
    <ImposeFigure
      {...figure}
      data={{
        'data-frame': `${w.toFixed(2)} ${h.toFixed(2)}`,
        'data-sheet-portrait': g.realH > g.realW ? 'true' : 'false',
        'data-rotated': rotated ? 'true' : undefined,
        ...data,
      }}
    >
      <DiagramBook scale={g.scale} w={w} h={h} ariaLabel={ariaLabel} tip={tip}>
        <div
          className={rotated ? `${styles.rot} ${styles.rotOn}` : styles.rot}
          style={{ '--x-w': g.W, '--x-h': g.H } as CssVars}
        >
          {children}
        </div>
      </DiagramBook>
    </ImposeFigure>
  );
}
