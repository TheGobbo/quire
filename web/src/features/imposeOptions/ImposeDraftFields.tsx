import { useEffect, useId, useRef, useState } from 'react';
import type { ImpositionPatch, IntBound } from '@/client/types';
import studioStyles from '@/components/studio.module.css';
import styles from '@/features/ribbon/OptionsDialog.module.css';
import { useReportDirty } from '@/features/useDirtyGuard';
import { type I18nContextValue, useI18n } from '@/i18n';
import { QButton, QInput } from '@/ui';

type Translate = I18nContextValue['t'];

function parseCustomSigDraft(
  raw: string,
  sheetsBounds: IntBound,
  t: Translate,
): { list: number[] | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { list: null, error: null };
  const parts = trimmed.split(/[\s,]+/).filter(Boolean);
  const out: number[] = [];
  for (const p of parts) {
    if (!/^\d+$/.test(p)) {
      return { list: null, error: t('impose.customSigsError.invalid', { value: p }) };
    }
    const n = Number(p);
    if (n < sheetsBounds.min || n > sheetsBounds.max) {
      return { list: null, error: t('impose.customSigsError.outOfRange', { n }) };
    }
    out.push(n);
  }
  return { list: out.length > 0 ? out : null, error: null };
}

function validatePageRangeDraft(
  raw: string,
  maxPages: number | null,
  t: Translate,
): { normalized: string | null; error: string | null } {
  const trimmed = raw.trim();
  if (!trimmed) return { normalized: null, error: null };

  const segments = trimmed.split(',');
  for (const rawSeg of segments) {
    const seg = rawSeg.trim();
    if (!seg) {
      return { normalized: null, error: t('impose.pageRangeError.empty') };
    }
    if (seg.includes('-')) {
      const bounds = seg.split('-');
      if (bounds.length !== 2) {
        return { normalized: null, error: t('impose.pageRangeError.invalidRange', { seg }) };
      }
      const startStr = bounds[0].trim();
      const endStr = bounds[1].trim();
      if (!/^\d+$/.test(startStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidStart', { seg }) };
      }
      const start = Number(startStr);
      if (start < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (endStr === '') {
        if (maxPages !== null && start > maxPages) {
          return {
            normalized: null,
            error: t('impose.pageRangeError.exceeds', { page: start, total: maxPages }),
          };
        }
        continue;
      }
      if (!/^\d+$/.test(endStr)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidEnd', { seg }) };
      }
      const end = Number(endStr);
      if (end < start) {
        return { normalized: null, error: t('impose.pageRangeError.reversed', { seg }) };
      }
      if (maxPages !== null && end > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: end, total: maxPages }),
        };
      }
    } else {
      if (!/^\d+$/.test(seg)) {
        return { normalized: null, error: t('impose.pageRangeError.invalidPage', { seg }) };
      }
      const n = Number(seg);
      if (n < 1) {
        return { normalized: null, error: t('impose.pageRangeError.startAtOne') };
      }
      if (maxPages !== null && n > maxPages) {
        return {
          normalized: null,
          error: t('impose.pageRangeError.exceeds', { page: n, total: maxPages }),
        };
      }
    }
  }
  return { normalized: trimmed, error: null };
}

/** Resolves `true` once the engine accepted the patch. */
type Patch = (patch: ImpositionPatch) => Promise<boolean>;

/** Custom signature schedule: a draft list of sheets per signature, applied on demand. */
export function CustomSigsField({
  savedValue,
  sheetsBounds,
  onPatch,
  onDirtyChange,
}: {
  savedValue: number[] | null | undefined;
  sheetsBounds: IntBound;
  onPatch: Patch;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const savedDisplay = savedValue?.join(', ') ?? '';
  const savedText = savedDisplay.trim();
  const [draft, setDraft] = useState(savedDisplay);
  const draftRef = useRef(draft);
  useEffect(() => {
    draftRef.current = draft;
  }, [draft]);
  const [syncedSaved, setSyncedSaved] = useState(savedText);
  const [saving, setSaving] = useState(false);

  // Follow external changes (undo, presets, agent) when clean; preserve drafts across failed save rollback.
  if (!saving && savedText !== syncedSaved) {
    if (draft.trim() === syncedSaved) setDraft(savedDisplay);
    setSyncedSaved(savedText);
  }

  const parsed = parseCustomSigDraft(draft, sheetsBounds, t);
  const isDirtyFor = (next: string) => next.trim() !== savedText;
  useReportDirty(isDirtyFor(draft), onDirtyChange);
  const inputId = useId();

  return (
    <div className={styles.optField}>
      <label className={studioStyles.optLabel} htmlFor={inputId}>
        {t('impose.customSigs')}
      </label>
      <div className={studioStyles.ribbonRow}>
        <QInput
          id={inputId}
          value={draft}
          placeholder={t('impose.customSigsPlaceholder')}
          title={t('impose.customSigsHint')}
          ariaLabel={t('impose.customSigs')}
          testId="input-custom-signatures"
          onChange={(next) => {
            draftRef.current = next;
            setDraft(next);
            onDirtyChange(isDirtyFor(next));
          }}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={saving || Boolean(parsed.error)}
          testId="btn-apply-custom-sigs"
          onClick={async () => {
            const submitted = draft;
            setSaving(true);
            try {
              const ok = await onPatch({ custom_signatures: parsed.list });
              if (!ok) return;
              const canonical = parsed.list?.join(', ') ?? '';
              setSyncedSaved(canonical.trim());
              if (draftRef.current === submitted) {
                draftRef.current = canonical;
                setDraft(canonical);
                onDirtyChange(false);
              } else {
                onDirtyChange(draftRef.current.trim() !== canonical.trim());
              }
            } finally {
              setSaving(false);
            }
          }}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && savedValue.length > 0 && (
          <QButton
            variant="ghost"
            size="xs"
            disabled={saving}
            testId="btn-clear-custom-sigs"
            onClick={async () => {
              const submitted = draft;
              setSaving(true);
              try {
                const ok = await onPatch({ custom_signatures: null });
                if (!ok) return;
                setSyncedSaved('');
                if (draftRef.current === submitted) {
                  draftRef.current = '';
                  setDraft('');
                  onDirtyChange(false);
                } else {
                  onDirtyChange(draftRef.current.trim() !== '');
                }
              } finally {
                setSaving(false);
              }
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
          role="alert"
          data-testid="custom-sigs-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}

/** Source page range: a draft expression validated against the compiled page count. */
export function PageRangeField({
  savedValue,
  compiledTotalPages,
  onPatch,
  onDirtyChange,
}: {
  savedValue: string | null | undefined;
  compiledTotalPages: number | null;
  onPatch: Patch;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const savedDisplay = savedValue ?? '';
  const savedText = savedDisplay.trim();
  const [draft, setDraft] = useState(savedDisplay);
  const draftRef = useRef(draft);
  useEffect(() => {
    draftRef.current = draft;
  }, [draft]);
  const [syncedSaved, setSyncedSaved] = useState(savedText);
  const [saving, setSaving] = useState(false);

  // Follow external changes (undo, agent) when clean; preserve drafts across failed save rollback.
  if (!saving && savedText !== syncedSaved) {
    if (draft.trim() === syncedSaved) setDraft(savedDisplay);
    setSyncedSaved(savedText);
  }

  const parsed = validatePageRangeDraft(draft, compiledTotalPages, t);
  const isDirtyFor = (next: string) => next.trim() !== savedText;
  useReportDirty(isDirtyFor(draft), onDirtyChange);
  const inputId = useId();

  return (
    <div className={styles.optField}>
      <label className={studioStyles.optLabel} htmlFor={inputId}>
        {t('impose.pageRange')}
      </label>
      <div className={studioStyles.ribbonRow}>
        <QInput
          id={inputId}
          value={draft}
          placeholder={t('impose.pageRangePlaceholder')}
          title={t('impose.pageRangeHint')}
          ariaLabel={t('impose.pageRange')}
          testId="input-page-range"
          onChange={(next) => {
            draftRef.current = next;
            setDraft(next);
            onDirtyChange(isDirtyFor(next));
          }}
        />
        <QButton
          variant="secondary"
          size="xs"
          disabled={saving || Boolean(parsed.error)}
          testId="btn-apply-page-range"
          onClick={async () => {
            const submitted = draft;
            setSaving(true);
            try {
              const ok = await onPatch({ page_range: parsed.normalized });
              if (!ok) return;
              const canonical = parsed.normalized ?? '';
              setSyncedSaved(canonical.trim());
              if (draftRef.current === submitted) {
                draftRef.current = canonical;
                setDraft(canonical);
                onDirtyChange(false);
              } else {
                onDirtyChange(draftRef.current.trim() !== canonical.trim());
              }
            } finally {
              setSaving(false);
            }
          }}
        >
          {t('common.apply')}
        </QButton>
        {savedValue && (
          <QButton
            variant="ghost"
            size="xs"
            disabled={saving}
            testId="btn-clear-page-range"
            onClick={async () => {
              const submitted = draft;
              setSaving(true);
              try {
                const ok = await onPatch({ page_range: null });
                if (!ok) return;
                setSyncedSaved('');
                if (draftRef.current === submitted) {
                  draftRef.current = '';
                  setDraft('');
                  onDirtyChange(false);
                } else {
                  onDirtyChange(draftRef.current.trim() !== '');
                }
              } finally {
                setSaving(false);
              }
            }}
          >
            {t('common.reset')}
          </QButton>
        )}
      </div>
      {parsed.error && (
        <span
          className={`${studioStyles.optHint} ${studioStyles.optHintError}`}
          role="alert"
          data-testid="page-range-error"
        >
          {parsed.error}
        </span>
      )}
    </div>
  );
}
