import { ChevronDown, ChevronUp, Upload, X } from '@/ui/icons';
import { useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { formatByteLimit } from '@/client/humanizeError';
import type { CombineInput, CombineMode, ImportBounds, StructurePolicy } from '@/client/types';
import { structurePolicyOptions } from '@/features/panels/inspectorWarnings';
import { useI18n } from '@/i18n';
import {
  type CombineFileBadge,
  DEFAULT_IMPORT_BOUNDS,
  MANUSCRIPT_ACCEPT,
  detectCombineFileBadge,
} from '@/state/store/helpers';
import {
  QBadge, QButton, QFilename, filenameEdges, QInput, QSelect, type QSelectOption,
  scrollElementIntoContainer,
} from '@/ui';
import styles from './CombineImport.module.css';

export interface CombineValidation {
  totalBytes: number;
  tooManyFiles: boolean;
  tooLargeBytes: boolean;
  unsupportedFiles: File[];
  canSubmit: boolean;
}

export function deriveCombineTitle(firstFilename: string | undefined): string {
  if (!firstFilename) return '';
  const base = firstFilename.split(/[\\/]/).pop() ?? firstFilename;
  const dot = base.lastIndexOf('.');
  const stem = dot > 0 ? base.slice(0, dot) : base;
  return stem.replace(/[_-]+/g, ' ').replace(/\s+/g, ' ').trim();
}

/** What the user has chosen in the combine dialog so far. */
export interface CombineChoices {
  files: File[];
  title: string;
  mode: CombineMode;
  structurePolicy: StructurePolicy;
}

/** The choices a freshly opened dialog starts from: the dropped files, in drop order. */
export function initialCombineChoices(files: readonly File[]): CombineChoices {
  return {
    files: [...files],
    title: deriveCombineTitle(files[0]?.name),
    mode: 'auto',
    structurePolicy: 'auto',
  };
}

/** Whether closing the dialog would throw away something the user changed. */
export function combineChoicesChanged(next: CombineChoices, initial: CombineChoices): boolean {
  if (
    next.title !== initial.title ||
    next.mode !== initial.mode ||
    next.structurePolicy !== initial.structurePolicy ||
    next.files.length !== initial.files.length
  ) {
    return true;
  }
  return next.files.some((file, i) => file !== initial.files[i]);
}

/** The combine request for the chosen options. A blank title lets the core derive one. */
export function combineInputFor(choices: CombineChoices): CombineInput {
  const title = choices.title.trim();
  return {
    mode: choices.mode,
    structure_policy: choices.structurePolicy,
    title: title.length > 0 ? title : undefined,
  };
}

export function naturalSortFiles(files: readonly File[], locale: string): File[] {
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: 'base' });
  return [...files].sort((a, b) => collator.compare(a.name, b.name));
}

export function validateCombineSelection(
  files: readonly File[],
  bounds: ImportBounds = DEFAULT_IMPORT_BOUNDS,
): CombineValidation {
  let totalBytes = 0;
  const unsupportedFiles: File[] = [];
  for (const file of files) {
    totalBytes += file.size;
    const badge = detectCombineFileBadge(file.name);
    if (badge === 'pdf' || badge === 'quire') {
      unsupportedFiles.push(file);
    }
  }
  const tooManyFiles = files.length > bounds.max_combine_files;
  const tooLargeBytes = totalBytes > bounds.max_combine_input_bytes;
  return {
    totalBytes,
    tooManyFiles,
    tooLargeBytes,
    unsupportedFiles,
    canSubmit:
      files.length >= 1 && !tooManyFiles && !tooLargeBytes && unsupportedFiles.length === 0,
  };
}

function badgeLabel(badge: CombineFileBadge, otherLabel: string): string {
  switch (badge) {
    case 'epub':
      return 'EPUB';
    case 'docx':
      return 'DOCX';
    case 'html':
      return 'HTML';
    case 'md':
      return 'MD';
    case 'txt':
      return 'TXT';
    case 'pdf':
      return 'PDF';
    case 'quire':
      return 'QUIRE';
    case 'other':
      return otherLabel;
  }
}

function formatFileSize(
  bytes: number,
  formatNumber: (n: number, maxFrac?: number, minFrac?: number) => string,
  t: (k: 'common.sizeMb' | 'bookshelf.sizeKb', params: { size: string }) => string,
): string {
  if (bytes >= 1024 * 1024) {
    return t('common.sizeMb', { size: formatNumber(bytes / (1024 * 1024), 1, 1) });
  }
  return t('bookshelf.sizeKb', { size: formatNumber(Math.max(1, Math.round(bytes / 1024)), 0) });
}

export interface CombineImportBodyProps {
  files: readonly File[];
  onFilesChange: (next: File[]) => void;
  title: string;
  onTitleChange: (next: string) => void;
  mode: CombineMode;
  onModeChange: (next: CombineMode) => void;
  structurePolicy: StructurePolicy;
  onStructurePolicyChange: (next: StructurePolicy) => void;
  importBounds: ImportBounds;
  disabled?: boolean;
}

/**
 * Single reusable multi-file manuscript combine body (`DA-10`): mounted inside one responsive
 * `QDialog` shell (`size="md"` desktop, `size="xl"` full-screen phone sheet).
 */
export function CombineImportBody({
  files,
  onFilesChange,
  title,
  onTitleChange,
  mode,
  onModeChange,
  structurePolicy,
  onStructurePolicyChange,
  importBounds,
  disabled = false,
}: CombineImportBodyProps) {
  const { t, tp, locale, formatNumber } = useI18n();
  const titleId = useId();
  const addInputRef = useRef<HTMLInputElement | null>(null);
  const listRef = useRef<HTMLOListElement>(null);
  const afterRemoval = useRef<HTMLButtonElement | null>(null);

  // File identity survives sorting and moves, even for picks with identical metadata.
  const [fileKey] = useState(() => {
    const keys = new WeakMap<File, number>();
    let next = 0;
    return (file: File) => {
      if (!keys.has(file)) keys.set(file, next++);
      return keys.get(file);
    };
  });

  useLayoutEffect(() => {
    // Focus after layout so the filename tip opens at the surviving row's new position.
    const target = afterRemoval.current;
    afterRemoval.current = null;
    if (document.activeElement === document.body) target?.focus();
    const active = listRef.current?.querySelector(':focus');
    if (active) scrollElementIntoContainer(active);
  }, [files]);

  const labels = useMemo(() => filenameEdges(files.map((file) => file.name)), [files]);
  const validation = useMemo(
    () => validateCombineSelection(files, importBounds),
    [files, importBounds],
  );

  const modeOptions = useMemo<QSelectOption<CombineMode>[]>(
    () => [
      { value: 'auto', label: t('combine.mode.auto') },
      { value: 'wrap_as_parts', label: t('combine.mode.wrapAsParts') },
      { value: 'wrap_as_books', label: t('combine.mode.wrapAsBooks') },
      { value: 'wrap_as_volumes', label: t('combine.mode.wrapAsVolumes') },
      { value: 'flat', label: t('combine.mode.flat') },
    ],
    [t],
  );

  const policyOptions = useMemo(() => structurePolicyOptions(t), [t]);

  const moveItem = (idx: number, delta: -1 | 1) => {
    const target = idx + delta;
    if (target < 0 || target >= files.length) return;
    const next = [...files];
    const [moved] = next.splice(idx, 1);
    if (!moved) return;
    next.splice(target, 0, moved);
    onFilesChange(next);
  };

  const removeItem = (idx: number) => {
    const row = listRef.current?.children[idx];
    if (row?.contains(document.activeElement)) {
      // The last action is Remove on a surviving row and Add files on the toolbar.
      const group = row.nextElementSibling ?? row.previousElementSibling ?? addInputRef.current?.parentElement;
      afterRemoval.current = group?.querySelector<HTMLButtonElement>('button:last-of-type') ?? null;
    }
    onFilesChange(files.filter((_, i) => i !== idx));
  };

  const handleAddFiles = (picked: FileList | null) => {
    if (disabled || !picked || picked.length === 0) return;
    onFilesChange([...files, ...Array.from(picked)]);
  };

  const overBudget = validation.tooManyFiles || validation.tooLargeBytes;
  const maxSizeLabel = formatByteLimit(importBounds.max_combine_input_bytes, t);
  const modeHintKey =
    mode === 'auto'
      ? 'combine.modeHint.auto'
      : mode === 'wrap_as_parts'
        ? 'combine.modeHint.wrapAsParts'
        : mode === 'wrap_as_books'
          ? 'combine.modeHint.wrapAsBooks'
          : mode === 'wrap_as_volumes'
            ? 'combine.modeHint.wrapAsVolumes'
            : 'combine.modeHint.flat';

  return (
    <div className={styles.body} data-testid="combine-import-body">
      <div className={styles.toolbar}>
        <p className={`${styles.summary} ${overBudget ? styles.summaryOver : ''}`}>
          {tp('combine.summary', files.length, {
            count: formatNumber(files.length, 0),
            size: formatFileSize(validation.totalBytes, formatNumber, t),
            maxFiles: formatNumber(importBounds.max_combine_files, 0),
            maxSize: maxSizeLabel,
          })}
        </p>
        <div className={styles.toolbarActions}>
          <QButton
            variant="secondary"
            size="xs"
            disabled={disabled || files.length < 2}
            testId="combine-natural-sort"
            onClick={() => onFilesChange(naturalSortFiles(files, locale))}
          >
            {t('combine.naturalSort')}
          </QButton>
          <QButton
            variant="secondary"
            size="xs"
            icon={<Upload size={13} />}
            disabled={disabled}
            testId="combine-add-files"
            onClick={() => addInputRef.current?.click()}
          >
            {t('combine.addFiles')}
          </QButton>
          <input
            ref={addInputRef}
            type="file"
            accept={MANUSCRIPT_ACCEPT}
            disabled={disabled}
            multiple
            tabIndex={-1}
            aria-label={t('combine.addFiles')}
            className="q-sr-only"
            data-testid="combine-add-files-input"
            onChange={(e) => {
              handleAddFiles(e.target.files);
              e.target.value = '';
            }}
          />
        </div>
      </div>

      {validation.unsupportedFiles.length > 0 && (
        <div role="alert" className={styles.alert} data-testid="combine-error-unsupported">
          {t('combine.errorUnsupported', {
            file: validation.unsupportedFiles[0]!.name,
          })}
        </div>
      )}
      {validation.tooManyFiles && (
        <div role="alert" className={styles.alert} data-testid="combine-error-too-many">
          {t('errors.combineTooManyFiles', { max: formatNumber(importBounds.max_combine_files, 0) })}
        </div>
      )}
      {validation.tooLargeBytes && (
        <div role="alert" className={styles.alert} data-testid="combine-error-too-large">
          {t('errors.combineTooLarge', { size: maxSizeLabel })}
        </div>
      )}

      {files.length === 0 ? (
        <p className={styles.empty}>{t('combine.emptyList')}</p>
      ) : (
        <ol ref={listRef} className={styles.list} data-testid="combine-file-list" aria-label={t('combine.listAria')}>
          {files.map((file, idx) => {
            const badge = detectCombineFileBadge(file.name);
            const unsupported = badge === 'pdf' || badge === 'quire';
            return (
              <li
                key={fileKey(file)}
                className={`${styles.row} ${unsupported ? styles.rowUnsupported : ''}`}
                data-testid={`combine-file-row-${idx}`}
              >
                <span className={styles.index}>{idx + 1}</span>
                <span className={styles.name}>
                  <QFilename name={file.name} edges={labels} />
                </span>
                <span className={styles.meta}>
                  <QBadge tone={unsupported ? 'danger' : 'neutral'}>
                    {badgeLabel(badge, t('combine.badgeOther'))}
                  </QBadge>
                  <span className={styles.size}>
                    {formatFileSize(file.size, formatNumber, t)}
                  </span>
                </span>
                <span className={styles.rowActions} data-q-tip={file.name}>
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<ChevronUp size={14} />}
                    disabled={disabled || idx === 0}
                    ariaLabel={t('combine.moveUpAria', { name: file.name })}
                    testId={`combine-move-up-${idx}`}
                    onClick={() => moveItem(idx, -1)}
                  />
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<ChevronDown size={14} />}
                    disabled={disabled || idx === files.length - 1}
                    ariaLabel={t('combine.moveDownAria', { name: file.name })}
                    testId={`combine-move-down-${idx}`}
                    onClick={() => moveItem(idx, 1)}
                  />
                  <QButton
                    variant="ghost"
                    size="xs"
                    icon={<X size={14} />}
                    disabled={disabled}
                    ariaLabel={t('combine.removeAria', { name: file.name })}
                    testId={`combine-remove-${idx}`}
                    onClick={() => removeItem(idx)}
                  />
                </span>
              </li>
            );
          })}
        </ol>
      )}

      <div className={styles.fieldsGrid}>
        <div className={styles.field}>
          <label htmlFor={titleId} className={styles.fieldLabel}>
            {t('combine.bookTitleLabel')}
          </label>
          <QInput
            id={titleId}
            value={title}
            disabled={disabled}
            placeholder={t('combine.bookTitlePlaceholder')}
            testId="combine-title-input"
            onChange={(value) => onTitleChange(value)}
          />
        </div>
        <div className={styles.field}>
          <span className={styles.fieldLabel}>{t('combine.groupingLabel')}</span>
          <QSelect<CombineMode>
            value={mode}
            options={modeOptions}
            disabled={disabled}
            ariaLabel={t('combine.groupingLabel')}
            testId="combine-mode-select"
            onChange={onModeChange}
          />
        </div>
      </div>
      <p className={styles.hint}>{t(modeHintKey)}</p>
      <div className={styles.fieldsGrid}>
        <div className={styles.field}>
          <span className={styles.fieldLabel} title={t('import.structurePolicyTip')}>
            {t('import.structurePolicyLabel')}
          </span>
          <QSelect<StructurePolicy>
            value={structurePolicy}
            options={policyOptions}
            disabled={disabled}
            ariaLabel={t('import.structurePolicyLabel')}
            title={t('import.structurePolicyTip')}
            testId="combine-structure-policy-select"
            onChange={onStructurePolicyChange}
          />
        </div>
      </div>
    </div>
  );
}
