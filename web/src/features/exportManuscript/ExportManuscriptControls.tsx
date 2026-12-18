import { copyTextToClipboard } from '@/ui/clipboard';
import {
  type KeyboardEvent,
  type ReactNode,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react';
import { useI18n } from '@/i18n';
import type { ManuscriptDownload } from '@/state/store/types';
import { QBadge, QButton, scrollElementIntoContainer } from '@/ui';
import {
  BookOpen,
  Check,
  Code2,
  Copy,
  Download,
  FileDown,
  FileEdit,
  FileText,
  TriangleAlert,
} from '@/ui/icons';
import {
  EXPORT_CHOICES,
  type ExportChoice,
  formatExportReportText,
  isChoiceAvailable,
  localizeExportReportLines,
} from './exportManuscriptModel';
import styles from './ExportManuscript.module.css';

export interface ExportFormatCardsProps {
  format: ExportChoice;
  bundleImages: boolean;
  disabled: boolean;
  /** False for an imported PDF: every choice but the `.quire` file shows its reason instead. */
  canTypeset: boolean;
  onSelect: (format: ExportChoice) => void;
}

/** The six export choices as one radiogroup of equal cards; the arrow keys move the choice. */
export function ExportFormatCards({
  format,
  bundleImages,
  disabled,
  canTypeset,
  onSelect,
}: ExportFormatCardsProps) {
  const { t } = useI18n();
  const cardRefs = useRef(new Map<ExportChoice, HTMLButtonElement>());

  const cards = useMemo(() => {
    const manuscriptOff = canTypeset ? undefined : t('tip.exportManuscriptDisabledPdf');
    // A card for every choice, in the order `EXPORT_CHOICES` gives: one list, one order.
    const byChoice: Record<ExportChoice, {
      label: string;
      ext: string;
      desc: string;
      icon: ReactNode;
      /** Why the choice is off for an imported PDF; absent while it can be chosen. */
      offReason?: string;
    }> = {
      quire: {
        label: t('exportManuscript.format.quire.label'),
        ext: '.quire',
        desc: t('exportManuscript.format.quire.desc'),
        icon: <Download size={16} className={styles.formatIcon} />,
      },
      reading_pdf: {
        label: t('file.exportReadingPdf'),
        ext: '.pdf',
        desc: t('tip.readingPdf'),
        icon: <FileDown size={16} className={styles.formatIcon} />,
        offReason: canTypeset ? undefined : t('tip.readingPdfDisabledPdf'),
      },
      epub: {
        label: t('exportManuscript.format.epub.label'),
        ext: '.epub',
        desc: t('exportManuscript.format.epub.desc'),
        icon: <BookOpen size={16} className={styles.formatIcon} />,
        offReason: manuscriptOff,
      },
      docx: {
        label: t('exportManuscript.format.docx.label'),
        ext: '.docx',
        desc: t('exportManuscript.format.docx.desc'),
        icon: <FileText size={16} className={styles.formatIcon} />,
        offReason: manuscriptOff,
      },
      markdown: {
        label: t('exportManuscript.format.markdown.label'),
        ext: bundleImages ? '.md / .zip' : '.md',
        desc: t('exportManuscript.format.markdown.desc'),
        icon: <FileEdit size={16} className={styles.formatIcon} />,
        offReason: manuscriptOff,
      },
      typst_bundle: {
        label: t('exportManuscript.format.typst.label'),
        ext: '.zip',
        desc: t('exportManuscript.format.typst.desc'),
        icon: <Code2 size={16} className={styles.formatIcon} />,
        offReason: manuscriptOff,
      },
    };
    return EXPORT_CHOICES.map((id) => ({ id, ...byChoice[id] }));
  }, [t, bundleImages, canTypeset]);

  const reasonIdPrefix = useId();
  const choosable = cards.filter((card) => isChoiceAvailable(card.id, canTypeset)).map((c) => c.id);

  const handleKeyDown = (id: ExportChoice, e: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    const step =
      e.key === 'ArrowRight' || e.key === 'ArrowDown'
        ? 1
        : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
          ? -1
          : 0;
    if (step === 0) return;
    e.preventDefault();
    const idx = choosable.indexOf(id);
    const next = choosable[(Math.max(idx, 0) + step + choosable.length) % choosable.length];
    if (next === undefined) return;
    onSelect(next);
    cardRefs.current.get(next)?.focus();
  };

  return (
    <div className={styles.formatGrid} role="radiogroup" aria-label={t('exportManuscript.formatHeading')}>
      {cards.map((card) => {
        const selected = format === card.id;
        const off = !isChoiceAvailable(card.id, canTypeset);
        const reasonId = `${reasonIdPrefix}-${card.id}-reason`;
        return (
          <button
            key={card.id}
            ref={(el) => {
              if (el) cardRefs.current.set(card.id, el);
              else cardRefs.current.delete(card.id);
            }}
            type="button"
            role="radio"
            aria-checked={selected}
            // An unavailable choice takes no focus and the arrow keys skip it. A pointer reads its
            // reason in the hover tip, assistive tech in its description.
            aria-disabled={off || undefined}
            aria-describedby={off ? reasonId : undefined}
            data-q-tip={off ? card.offReason : undefined}
            tabIndex={selected ? 0 : -1}
            disabled={disabled}
            data-testid={`export-format-${card.id}`}
            className={selected ? `${styles.formatCard} ${styles.formatCardSelected}` : styles.formatCard}
            onClick={() => {
              if (!off) onSelect(card.id);
            }}
            onKeyDown={(e) => handleKeyDown(card.id, e)}
          >
            <span className={styles.formatHeader}>
              <span className={styles.formatTitleRow}>
                {card.icon}
                <span>{card.label}</span>
              </span>
              <QBadge tone={selected ? 'accent' : 'neutral'}>{card.ext}</QBadge>
            </span>
            <span className={styles.formatDesc}>{card.desc}</span>
            {off && (
              <span id={reasonId} hidden>
                {card.offReason}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}

/** Typst always exports one volume: the scope reads as a fixed value, its reason on hover. */
export function ExportTypstScope({ label, tip }: { label: string; tip: string }) {
  return (
    <span className={styles.fixedValue} tabIndex={0} data-q-tip={tip} data-testid="export-scope-typst-note">
      {label}
    </span>
  );
}

export interface ExportReportCardProps {
  bookTitle: string;
  report: ManuscriptDownload;
  onCopyFailed: () => void;
}

/** Notes the last export left (dropped images, skipped fonts), with a copy for bug reports. */
export function ExportReportCard({ bookTitle, report, onCopyFailed }: ExportReportCardProps) {
  const i18n = useI18n();
  const { t, tp, formatNumber } = i18n;
  const [copiedForReport, setCopiedForReport] = useState<ManuscriptDownload | null>(null);
  const copiedTimerRef = useRef<number | null>(null);
  const copied = copiedForReport === report;
  const reportRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    if (reportRef.current) scrollElementIntoContainer(reportRef.current);
  }, [report]);

  useEffect(() => {
    return () => {
      if (copiedTimerRef.current !== null) {
        window.clearTimeout(copiedTimerRef.current);
        copiedTimerRef.current = null;
      }
    };
  }, [report]);

  const lines = useMemo(() => localizeExportReportLines(report, i18n), [report, i18n]);
  if (lines.length === 0) return null;

  const handleCopy = async () => {
    const ok = await copyTextToClipboard(formatExportReportText(bookTitle, report, i18n));
    if (!ok) {
      setCopiedForReport(null);
      onCopyFailed();
      return;
    }
    setCopiedForReport(report);
    if (copiedTimerRef.current !== null) window.clearTimeout(copiedTimerRef.current);
    copiedTimerRef.current = window.setTimeout(() => {
      setCopiedForReport(null);
      copiedTimerRef.current = null;
    }, 1800);
  };

  return (
    <div ref={reportRef} className={styles.reportCard} role="status" data-testid="export-manuscript-report">
      <div className={styles.reportHeader}>
        <span className={styles.reportTitle}>
          <TriangleAlert size={15} />
          <span>
            {tp('toast.exportedManuscriptWithNotes', lines.length, {
              filename: report.filename,
              count: formatNumber(lines.length, 0),
            })}
          </span>
        </span>
        <QButton
          variant="secondary"
          size="xs"
          icon={copied ? <Check size={13} /> : <Copy size={13} />}
          testId="export-manuscript-copy-report"
          onClick={() => void handleCopy()}
        >
          {copied ? t('exportManuscript.reportCopied') : t('exportManuscript.copyReport')}
        </QButton>
      </div>
      <ul className={styles.reportList}>
        {lines.map((line, i) => (
          <li key={i}>{line}</li>
        ))}
      </ul>
    </div>
  );
}
