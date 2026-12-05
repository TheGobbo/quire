import { BookOpen } from '@/ui/icons';
import { useState } from 'react';
import type { LayoutSpec, NodeSummary, VolumeSettingsView } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import type { PageDesignTarget } from '@/state/studioStore';
import { QBadge, QButton, QInput, QSwitch } from '@/ui';
import panelStyles from './PageDesignDialog.module.css';

/** The text a title, divider, or end page prints, as typed in the form. */
export interface PageDesignTextDrafts {
  title: string;
  subtitle: string;
  author: string;
  dividerTitle: string;
  endTitle: string;
  endSub: string;
}

const FIELDS: ReadonlyArray<keyof PageDesignTextDrafts> = [
  'title',
  'subtitle',
  'author',
  'dividerTitle',
  'endTitle',
  'endSub',
];

/** The typographic text of the selected page: title block, divider title, or end-page lines. */
export function PageDesignTextForm({
  activeTarget,
  volumeSettings,
  layout,
  containers,
  currentAssetId,
  onSaveText,
  onToggleTitle,
  onToggleEnd,
  onDirtyChange,
}: {
  activeTarget: PageDesignTarget;
  volumeSettings: VolumeSettingsView;
  layout: LayoutSpec;
  containers: NodeSummary[];
  currentAssetId: string | null;
  /** Resolves `true` once the text is saved; the drafts stay on a failed save. */
  onSaveText: (drafts: PageDesignTextDrafts) => Promise<boolean>;
  onToggleTitle: (enabled: boolean) => void;
  onToggleEnd: (enabled: boolean) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const saved: PageDesignTextDrafts = {
    title: volumeSettings.title ?? '',
    subtitle: volumeSettings.subtitle ?? '',
    author: volumeSettings.author_line ?? '',
    dividerTitle:
      activeTarget.kind === 'divider_page'
        ? (containers.find((c) => c.id === activeTarget.nodeId)?.title ?? activeTarget.title)
        : '',
    endTitle: layout.end_page_title ?? '',
    endSub: layout.end_page_subtitle ?? '',
  };
  // A field without an entry shows its saved text; typing gives it one.
  const [edits, setEdits] = useState<Partial<PageDesignTextDrafts>>({});
  const [syncedSaved, setSyncedSaved] = useState(saved);
  // While a save is in flight, optimistic updates may change `saved` to match `edits` and then
  // roll back on failure; suspend external sync until the call settles so drafts survive rollback.
  const [saving, setSaving] = useState(false);

  // Only the text fields on screen count: hidden ones cannot hold edits the user expects to keep.
  const differs = (draft: string, savedText: string) => draft.trim() !== savedText.trim();
  const dirtyAgainst = (values: PageDesignTextDrafts, base: PageDesignTextDrafts) =>
    activeTarget.kind === 'title_page'
      ? layout.include_title_page &&
        !currentAssetId &&
        (differs(values.title, base.title) ||
          differs(values.subtitle, base.subtitle) ||
          differs(values.author, base.author))
      : activeTarget.kind === 'divider_page'
        ? differs(values.dividerTitle, base.dividerTitle)
        : Boolean(layout.include_end_page) &&
          !currentAssetId &&
          (differs(values.endTitle, base.endTitle) || differs(values.endSub, base.endSub));

  // Saved text changed outside the form (undo, an agent, another dialog). A form without unsaved
  // edits follows it; a form with unsaved edits keeps every draft.
  if (!saving && FIELDS.some((field) => syncedSaved[field] !== saved[field])) {
    if (!dirtyAgainst({ ...syncedSaved, ...edits }, syncedSaved)) setEdits({});
    setSyncedSaved(saved);
  }

  const values: PageDesignTextDrafts = { ...saved, ...edits };
  const dirty = dirtyAgainst(values, saved);
  useReportDirty(dirty, onDirtyChange);

  const edit = (field: keyof PageDesignTextDrafts) => (next: string) => {
    setEdits((prev) => ({ ...prev, [field]: next }));
    onDirtyChange(dirtyAgainst({ ...values, [field]: next }, saved));
  };

  const defaultEndTitle = t('pageDesign.endTitleDefault', {
    name: volumeSettings.subtitle?.trim() || volumeSettings.title,
  });
  const defaultEndSub = volumeSettings.subtitle?.trim() ? volumeSettings.title : '';

  const submit = async () => {
    setSaving(true);
    try {
      const ok = await onSaveText(values);
      if (!ok) return;
      setEdits({});
      onDirtyChange(false);
    } finally {
      setSaving(false);
    }
  };

  if (activeTarget.kind === 'title_page') {
    return (
      <div className={panelStyles.textSection}>
        <div className={styles.blockCardHeader}>
          <h3 className={styles.optSectionTitle}>{t('pageDesign.titleHeading')}</h3>
          <QSwitch
            label={t('pageDesign.includeTitle')}
            title={t('pageDesign.includeTitleTip')}
            checked={layout.include_title_page}
            testId="page-design-toggle-title"
            onChange={onToggleTitle}
          />
        </div>
        {layout.include_title_page && !currentAssetId && (
          <form
            className={panelStyles.textFields}
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <QInput
              label={t('pageDesign.bookTitle')}
              title={t('pageDesign.bookTitleTip')}
              value={values.title}
              testId="page-design-title-input"
              onChange={edit('title')}
            />
            <div className={styles.formGrid}>
              <QInput
                label={t('pageDesign.subtitle')}
                title={t('pageDesign.subtitleTip')}
                value={values.subtitle}
                placeholder={t('pageDesign.subtitlePlaceholder')}
                testId="page-design-subtitle-input"
                onChange={edit('subtitle')}
              />
              <QInput
                label={t('pageDesign.authorLine')}
                title={t('pageDesign.authorLineTip')}
                value={values.author}
                placeholder={t('pageDesign.authorPlaceholder')}
                testId="page-design-author-input"
                onChange={edit('author')}
              />
            </div>
            <div>
              <QButton
                type="submit"
                variant={dirty ? 'primary' : 'secondary'}
                size="xs"
                disabled={!dirty}
                testId="page-design-save-text"
              >
                {t('pageDesign.applyText')}
              </QButton>
            </div>
          </form>
        )}
      </div>
    );
  }

  if (activeTarget.kind === 'divider_page') {
    return (
      <div className={panelStyles.textSection}>
        <div className={styles.blockCardHeader}>
          <h3 className={styles.optSectionTitle}>{t('pageDesign.dividerHeading')}</h3>
          <QBadge tone="neutral">
            <BookOpen size={11} aria-hidden="true" /> {t('pageDesign.dividerRecto')}
          </QBadge>
        </div>
        <form
          className={`${styles.ribbonRow} ${panelStyles.dividerRenameRow}`}
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <div className={panelStyles.dividerRenameInput}>
            <QInput
              label={t('pageDesign.dividerTitle')}
              title={t('pageDesign.dividerTitleTip')}
              value={values.dividerTitle}
              testId="page-design-divider-title-input"
              onChange={edit('dividerTitle')}
            />
          </div>
          <QButton
            type="submit"
            variant={dirty ? 'primary' : 'secondary'}
            size="sm"
            disabled={!dirty}
            testId="page-design-save-text"
          >
            {t('pageDesign.rename')}
          </QButton>
        </form>
      </div>
    );
  }

  return (
    <div className={panelStyles.textSection}>
      <div className={styles.blockCardHeader}>
        <h3 className={styles.optSectionTitle}>{t('pageDesign.endHeading')}</h3>
        <QSwitch
          label={t('pageDesign.includeEnd')}
          title={t('pageDesign.includeEndTip')}
          checked={Boolean(layout.include_end_page)}
          testId="page-design-toggle-end"
          onChange={onToggleEnd}
        />
      </div>
      {layout.include_end_page && !currentAssetId && (
        <form
          className={panelStyles.textFields}
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <QInput
            label={t('pageDesign.endTitle')}
            title={t('pageDesign.endTitleTip')}
            value={values.endTitle}
            placeholder={defaultEndTitle}
            testId="page-design-end-title-input"
            onChange={edit('endTitle')}
          />
          <QInput
            label={t('pageDesign.endSubtitle')}
            title={t('pageDesign.endSubtitleTip')}
            value={values.endSub}
            placeholder={defaultEndSub || t('pageDesign.endSubtitlePlaceholder')}
            testId="page-design-end-subtitle-input"
            onChange={edit('endSub')}
          />
          <div>
            <QButton
              type="submit"
              variant={dirty ? 'primary' : 'secondary'}
              size="xs"
              disabled={!dirty}
              testId="page-design-save-text"
            >
              {t('pageDesign.applyText')}
            </QButton>
          </div>
        </form>
      )}
    </div>
  );
}
