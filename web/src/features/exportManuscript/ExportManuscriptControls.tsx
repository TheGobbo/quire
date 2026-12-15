import { copyTextToClipboard } from '@/ui/clipboard';
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import type { ExportManuscriptFormat } from '@/client/types';
import { useI18n } from '@/i18n';
import type { ManuscriptDownload } from '@/state/store/types';
import { QBadge, QButton, scrollElementIntoContainer } from '@/ui';
import { BookOpen, Check, Code2, Copy, FileEdit, FileText, TriangleAlert } from '@/ui/icons';
import {
  EXPORT_FORMATS,
  formatExportReportText,
  localizeExportReportLines,
} from './exportManuscriptModel';
import styles from './ExportManuscript.module.css';

export interface ExportFormatCardsProps {
  format: ExportManuscriptFormat;
  bundleImages: boolean;
  disabled: boolean;
  onSelect: (format: ExportManuscriptFormat) => void;
}

/** The four export formats as one radiogroup of cards; the arrow keys move the choice. */
export function ExportFormatCards({ format, bundleImages, disabled, onSelect }: ExportFormatCardsProps) {
  const { t } = useI18n();
  const groupRef = useRef<HTMLDivElement | null>(null);

  const cards = useMemo(
    () =>
      [
        {
          id: 'epub',
          label: t('exportManuscript.format.epub.label'),
          ext: '.epub',
          desc: t('exportManuscript.format.epub.desc'),
          icon: <BookOpen size={16} className={styles.formatIcon} />,
        },
        {
          id: 'docx',
          label: t('exportManuscript.format.docx.label'),
          ext: '.docx',
          desc: t('exportManuscript.format.docx.desc'),
          icon: <FileText size={16} className={styles.formatIcon} />,
        },
        {
          id: 'markdown',
          label: t('exportManuscript.format.markdown.label'),
          ext: bundleImages ? '.md / .zip' : '.md',
          desc: t('exportManuscript.format.markdown.desc'),
          icon: <FileEdit size={16} className={styles.formatIcon} />,
        },
        {
          id: 'typst_bundle',
          label: t('exportManuscript.format.typst.label'),
          ext: '.zip',
          desc: t('exportManuscript.format.typst.desc'),
          icon: <Code2 size={16} className={styles.formatIcon} />,
        },
      ] as const,
    [t, bundleImages],
  );

  const handleKeyDown = (idx: number, e: KeyboardEvent<HTMLButtonElement>) => {
    if (disabled) return;
    let nextIdx: number | null = null;
    if (e.key === 'ArrowRight' || e.key === 'ArrowDown') {
      nextIdx = (idx + 1) % EXPORT_FORMATS.length;
    } else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') {
      nextIdx = (idx - 1 + EXPORT_FORMATS.length) % EXPORT_FORMATS.length;
    }
    if (nextIdx === null) return;
    e.preventDefault();
    const nextFmt = EXPORT_FORMATS[nextIdx]!;
    onSelect(nextFmt);
    groupRef.current
      ?.querySelector<HTMLButtonElement>(`[data-testid="export-format-${nextFmt}"]`)
      ?.focus();
  };

  return (
    <div
      ref={groupRef}
      className={styles.formatGrid}
      role="radiogroup"
      aria-label={t('exportManuscript.formatHeading')}
    >
      {cards.map((card, idx) => {
        const selected = format === card.id;
        return (
          <button
            key={card.id}
            type="button"
            role="radio"
            aria-checked={selected}
            tabIndex={selected ? 0 : -1}
            disabled={disabled}
            data-testid={`export-format-${card.id}`}
            className={selected ? `${styles.formatCard} ${styles.formatCardSelected}` : styles.formatCard}
            onClick={() => onSelect(card.id)}
            onKeyDown={(e) => handleKeyDown(idx, e)}
          >
            <span className={styles.formatHeader}>
              <span className={styles.formatTitleRow}>
                {card.icon}
                <span>{card.label}</span>
              </span>
              <QBadge tone={selected ? 'accent' : 'neutral'}>{card.ext}</QBadge>
            </span>
            <span className={styles.formatDesc}>{card.desc}</span>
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
