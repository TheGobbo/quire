import type { TutorialProgress } from '@/features/tutorial/progress';
import { filenameEdges } from '@/ui';
import { ImportCell } from './ImportCards';
import type { LandingModel } from './landingModel';
import { BookCard, ShelfFullCell, TutorialCard, ViewAllCell } from './ShelfCards';
import styles from './StudioLanding.module.css';

interface ShelfGridProps {
  model: LandingModel;
  progress: TutorialProgress | null;
  /** Browser shelf capacity, shown in the full cell's tip. */
  maxEntries: number | null;
  onPick: () => void;
  dragActive: boolean;
}

/** One row of equal cells: books, the tutorial card, View all, then Import (or Shelf full). */
export function ShelfGrid({ model, progress, maxEntries, onPick, dragActive }: ShelfGridProps) {
  const labels = filenameEdges(model.books.map(({ entry }) => entry.title));
  return (
    <ul className={styles.grid} data-testid="welcome-shelf-card">
      {model.books.map((book) => (
        <li key={book.entry.id}>
          <BookCard book={book} labels={labels} />
        </li>
      ))}
      {model.tutorial === 'active' && progress && (
        <li>
          <TutorialCard progress={progress} />
        </li>
      )}
      {model.viewAll && (
        <li>
          <ViewAllCell hidden={model.viewAll.hidden} total={model.viewAll.total} />
        </li>
      )}
      <li>
        {model.trailing === 'full' ? (
          <ShelfFullCell max={maxEntries ?? 0} />
        ) : (
          <ImportCell onPick={onPick} dragActive={dragActive} />
        )}
      </li>
    </ul>
  );
}
