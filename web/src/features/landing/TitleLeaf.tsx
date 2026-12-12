import type { ShelfEntry } from '@/client/shelf';
import { useI18n } from '@/i18n';
import styles from './StudioLanding.module.css';

/** The typographic cover of a book without an image: title, rule, first author. */
export function TitleLeaf({ entry, thumb = false }: { entry: ShelfEntry; thumb?: boolean }) {
  const { locale } = useI18n();
  const author = entry.authors?.[0];
  return (
    <div
      className={`${styles.leaf} ${thumb ? styles.leafThumb : ''}`}
      lang={locale}
      aria-hidden={thumb || undefined}
    >
      <span className={styles.leafTitle}>{entry.title}</span>
      <span className={styles.leafRule} />
      {author && !thumb && <span className={styles.leafBy}>{author}</span>}
    </div>
  );
}
