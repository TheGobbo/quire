import { Upload } from '@/ui/icons';
import { useI18n } from '@/i18n';
import { useStudioSelector } from '@/state/studioStore';
import { useCoarsePointer } from '@/ui';
import styles from './StudioLanding.module.css';

const FORMAT_CHIPS = ['EPUB', 'PDF', 'DOCX', 'Markdown', 'TXT', 'HTML', '.quire'] as const;

interface ImportCardProps {
  onPick: () => void;
  /** A file drag is over the window: this card alone takes the drop look. */
  dragActive: boolean;
}

function ImportArt({ small = false }: { small?: boolean }) {
  return (
    <svg
      className={`${styles.heroArt} ${small ? styles.heroArtSmall : ''}`}
      viewBox="0 0 120 92"
      aria-hidden="true"
    >
      <rect className={styles.artBack} x="30" y="12" width="46" height="60" rx="4" transform="rotate(-11 53 42)" />
      <rect className={styles.artBack} x="44" y="12" width="46" height="60" rx="4" transform="rotate(9 67 42)" />
      <path className={styles.artFront} d="M40 14h28l14 14v50a4 4 0 0 1-4 4H40a4 4 0 0 1-4-4V18a4 4 0 0 1 4-4Z" />
      <path className={styles.artEar} d="M68 14v10a4 4 0 0 0 4 4h10Z" />
      <path className={styles.artRule} d="M44 36h26M44 43h30M44 50h22M44 57h28" />
      <circle className={styles.artBadge} cx="82" cy="76" r="13" />
      <path className={styles.artPlus} d="M82 70v12M76 76h12" />
    </svg>
  );
}

function DropMessage() {
  const { t } = useI18n();
  return (
    <span className={styles.dropMessage} aria-hidden="true">
      <Upload size={20} />
      {t('canvas.dropToImport')}
    </span>
  );
}

/** The first-visit Import card: the one door for every format, `.quire` included. */
export function ImportHero({ onPick, dragActive }: ImportCardProps) {
  const { t } = useI18n();
  const touch = useCoarsePointer();
  const structuralBusy = useStudioSelector((s) => s.structuralBusy);
  return (
    <button
      type="button"
      className={`${styles.importCard} ${styles.hero}`}
      data-testid="welcome-import-file"
      data-first-visit-card=""
      data-drop-active={dragActive || undefined}
      aria-label={t('file.openFile')}
      title={t('tip.openFile')}
      disabled={structuralBusy}
      onClick={onPick}
    >
      <ImportArt />
      <span className={styles.heroTitle}>{t('file.openFile')}</span>
      <span className={styles.importHint}>
        {t(touch ? 'canvas.importCardHintTouch' : 'canvas.importCardHint')}
      </span>
      <span className={styles.chips} aria-hidden="true">
        {FORMAT_CHIPS.map((chip) => (
          <span key={chip}>{chip}</span>
        ))}
      </span>
      {dragActive && <DropMessage />}
    </button>
  );
}

/** The dashed Import cell that ends the shelf row; it stretches to the height of a book card. */
export function ImportCell({ onPick, dragActive }: ImportCardProps) {
  const { t } = useI18n();
  const touch = useCoarsePointer();
  const structuralBusy = useStudioSelector((s) => s.structuralBusy);
  return (
    <button
      type="button"
      className={styles.importCard}
      data-testid="welcome-import-file"
      data-shelf-cell=""
      data-drop-active={dragActive || undefined}
      aria-label={t('file.openFile')}
      title={t('tip.openFile')}
      disabled={structuralBusy}
      onClick={onPick}
    >
      <ImportArt small />
      <span className={styles.importTitle}>{t('file.openFile')}</span>
      <span className={styles.importHint}>
        {t(touch ? 'canvas.importCardHintShelfTouch' : 'canvas.importCardHintShelf')}
      </span>
      {dragActive && <DropMessage />}
    </button>
  );
}
