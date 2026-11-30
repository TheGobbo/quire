import { BookOpen, Image as ImageIcon, Trash2, Upload } from '@/ui/icons';
import { useEffect, useMemo, useRef, useState } from 'react';
import type { ImageDiagnostic, NodeSummary } from '@/client/types';
import styles from '@/components/studio.module.css';
import { useDirtyGuard, useReportDirty } from '@/features/useDirtyGuard';
import { useI18n } from '@/i18n';
import { type PageDesignTarget, useStudio } from '@/state/studioStore';
import { QBadge, QButton, QDialog, QInput, QSelect, QSeparator, QSwitch } from '@/ui';
import { shortAssetName } from './assetNames';
import { dpiSeverityLabel, imageWarningHint } from './inspectorWarnings';

function collectContainerNodes(nodes: NodeSummary[], out: NodeSummary[] = []): NodeSummary[] {
  for (const n of nodes) {
    if (n.children.length > 0) {
      out.push(n);
      collectContainerNodes(n.children, out);
    }
  }
  return out;
}

function PageArtworkPreview({
  assetId,
  trimW,
  trimH,
  rev,
  diagnostic,
}: {
  assetId: string;
  trimW: number;
  trimH: number;
  rev: number;
  diagnostic: ImageDiagnostic | null;
}) {
  const { t } = useI18n();
  const { client } = useStudio();
  const [url, setUrl] = useState<string | null>(null);

  useEffect(() => {
    if (!client) return;
    let cancelled = false;
    let objectUrl: string | null = null;
    client
      .getAssetBytes(assetId, 'pages')
      .then((bin) => {
        if (cancelled) return;
        const blob = new Blob([bin.bytes as BlobPart], { type: bin.mime });
        objectUrl = URL.createObjectURL(blob);
        setUrl(objectUrl);
      })
      .catch(() => {
        if (!cancelled) setUrl(null);
      });
    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [client, assetId, rev]);

  const ratio = trimW > 0 && trimH > 0 ? trimW / trimH : 148 / 210;
  const dpiHint = diagnostic ? imageWarningHint(diagnostic, t) : null;
  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 8,
        padding: 12,
        borderRadius: 'var(--q-radius-md)',
        background: 'var(--q-bg-workbench)',
        border: '1px solid var(--q-border-subtle)',
      }}
      data-testid="page-design-artwork-preview"
      data-agent-watch=""
    >
      <div
        style={{
          width: Math.round(168 * ratio * 1.3),
          aspectRatio: `${trimW} / ${trimH}`,
          background: 'var(--q-bg-paper)',
          border: '1px solid var(--q-border-strong)',
          borderRadius: 3,
          overflow: 'hidden',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
          boxShadow: '0 6px 16px rgba(0, 0, 0, 0.22)',
        }}
      >
        {url ? (
          <img
            src={url}
            alt={assetId}
            style={{ width: '100%', height: '100%', objectFit: 'contain', display: 'block' }}
          />
        ) : (
          <span style={{ fontSize: 'var(--q-text-xs)', color: 'var(--q-ink-on-paper-muted)' }}>
            {t('common.loading')}
          </span>
        )}
      </div>
      <div className={styles.ribbonRow}>
        <QBadge tone="accent">{assetId}</QBadge>
        {diagnostic && (
          <QBadge
            tone={
              diagnostic.severity === 'critical'
                ? 'danger'
                : diagnostic.severity === 'low'
                  ? 'warn'
                  : 'ok'
            }
            testId="page-design-artwork-dpi"
          >
            {diagnostic.effective_dpi != null
              ? t('images.dpiValue', { dpi: Math.floor(diagnostic.effective_dpi) })
              : diagnostic.severity === 'ok'
                ? t('images.vector')
                : dpiSeverityLabel(diagnostic.severity, t)}
          </QBadge>
        )}
      </div>
      {diagnostic && dpiHint && (
        <span
          className={styles.optHint}
          style={{
            color: diagnostic.severity === 'critical' ? 'var(--q-danger)' : 'var(--q-warn)',
          }}
          data-testid="page-design-artwork-dpi-note"
        >
          {dpiHint}
        </span>
      )}
    </div>
  );
}

function PageDesignTextForm({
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
  volumeSettings: NonNullable<ReturnType<typeof useStudio>['volumeSettings']>;
  layout: NonNullable<ReturnType<typeof useStudio>['volumeSettings']>['layout'];
  containers: NodeSummary[];
  currentAssetId: string | null;
  onSaveText: (drafts: {
    title: string;
    subtitle: string;
    author: string;
    dividerTitle: string;
    endTitle: string;
    endSub: string;
  }) => Promise<void>;
  onToggleTitle: (enabled: boolean) => void;
  onToggleEnd: (enabled: boolean) => void;
  onDirtyChange: (dirty: boolean) => void;
}) {
  const { t } = useI18n();
  const initialDivider =
    activeTarget.kind === 'divider_page'
      ? (containers.find((c) => c.id === activeTarget.nodeId)?.title ?? activeTarget.title)
      : '';
  const [titleDraft, setTitleDraft] = useState(volumeSettings.title ?? '');
  const [subtitleDraft, setSubtitleDraft] = useState(volumeSettings.subtitle ?? '');
  const [authorDraft, setAuthorDraft] = useState(volumeSettings.author_line ?? '');
  const [dividerTitleDraft, setDividerTitleDraft] = useState(initialDivider);
  const [endTitleDraft, setEndTitleDraft] = useState(layout.end_page_title ?? '');
  const [endSubDraft, setEndSubDraft] = useState(layout.end_page_subtitle ?? '');

  // Only the text fields on screen count: hidden ones cannot hold edits the user expects to keep.
  const differs = (draft: string, saved: string | null | undefined) =>
    draft.trim() !== (saved ?? '').trim();
  const dirty =
    activeTarget.kind === 'title_page'
      ? layout.include_title_page &&
        !currentAssetId &&
        (differs(titleDraft, volumeSettings.title) ||
          differs(subtitleDraft, volumeSettings.subtitle) ||
          differs(authorDraft, volumeSettings.author_line))
      : activeTarget.kind === 'divider_page'
        ? differs(dividerTitleDraft, initialDivider)
        : Boolean(layout.include_end_page) &&
          !currentAssetId &&
          (differs(endTitleDraft, layout.end_page_title) ||
            differs(endSubDraft, layout.end_page_subtitle));
  useReportDirty(dirty, onDirtyChange);

  const defaultEndTitle = t('pageDesign.endTitleDefault', {
    name: volumeSettings.subtitle?.trim() || volumeSettings.title,
  });
  const defaultEndSub = volumeSettings.subtitle?.trim() ? volumeSettings.title : '';

  const submit = () =>
    void onSaveText({
      title: titleDraft,
      subtitle: subtitleDraft,
      author: authorDraft,
      dividerTitle: dividerTitleDraft,
      endTitle: endTitleDraft,
      endSub: endSubDraft,
    });

  if (activeTarget.kind === 'title_page') {
    return (
      <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div className={styles.blockCardHeader}>
          <span className={styles.optSectionTitle}>{t('pageDesign.titleHeading')}</span>
          <QSwitch
            label={t('pageDesign.includeTitle')}
            title={t('pageDesign.includeTitleTip')}
            checked={layout.include_title_page}
            testId="page-design-toggle-title"
            onChange={onToggleTitle}
          />
        </div>
        {layout.include_title_page && !currentAssetId && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <QInput
              label={t('pageDesign.bookTitle')}
              title={t('pageDesign.bookTitleTip')}
              value={titleDraft}
              testId="page-design-title-input"
              onChange={setTitleDraft}
            />
            <div className={styles.formGrid}>
              <QInput
                label={t('pageDesign.subtitle')}
                title={t('pageDesign.subtitleTip')}
                value={subtitleDraft}
                placeholder={t('pageDesign.subtitlePlaceholder')}
                testId="page-design-subtitle-input"
                onChange={setSubtitleDraft}
              />
              <QInput
                label={t('pageDesign.authorLine')}
                title={t('pageDesign.authorLineTip')}
                value={authorDraft}
                placeholder={t('pageDesign.authorPlaceholder')}
                testId="page-design-author-input"
                onChange={setAuthorDraft}
              />
            </div>
            <div>
              <QButton
                variant="secondary"
                size="xs"
                testId="page-design-save-text"
                onClick={submit}
              >
                {t('pageDesign.applyText')}
              </QButton>
            </div>
          </div>
        )}
      </div>
    );
  }

  if (activeTarget.kind === 'divider_page') {
    return (
      <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
        <div className={styles.blockCardHeader}>
          <span className={styles.optSectionTitle}>{t('pageDesign.dividerHeading')}</span>
          <QBadge tone="neutral">
            <BookOpen size={11} aria-hidden="true" /> {t('pageDesign.dividerRecto')}
          </QBadge>
        </div>
        <div className={styles.ribbonRow} style={{ alignItems: 'flex-end' }}>
          <div style={{ flex: 1 }}>
            <QInput
              label={t('pageDesign.dividerTitle')}
              title={t('pageDesign.dividerTitleTip')}
              value={dividerTitleDraft}
              testId="page-design-divider-title-input"
              onChange={setDividerTitleDraft}
            />
          </div>
          <QButton
            variant="secondary"
            size="sm"
            testId="page-design-save-text"
            onClick={submit}
          >
            {t('pageDesign.rename')}
          </QButton>
        </div>
      </div>
    );
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div className={styles.blockCardHeader}>
        <span className={styles.optSectionTitle}>{t('pageDesign.endHeading')}</span>
        <QSwitch
          label={t('pageDesign.includeEnd')}
          title={t('pageDesign.includeEndTip')}
          checked={Boolean(layout.include_end_page)}
          testId="page-design-toggle-end"
          onChange={onToggleEnd}
        />
      </div>
      {layout.include_end_page && !currentAssetId && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
          <QInput
            label={t('pageDesign.endTitle')}
            title={t('pageDesign.endTitleTip')}
            value={endTitleDraft}
            placeholder={defaultEndTitle}
            testId="page-design-end-title-input"
            onChange={setEndTitleDraft}
          />
          <QInput
            label={t('pageDesign.endSubtitle')}
            title={t('pageDesign.endSubtitleTip')}
            value={endSubDraft}
            placeholder={defaultEndSub || t('pageDesign.endSubtitlePlaceholder')}
            testId="page-design-end-subtitle-input"
            onChange={setEndSubDraft}
          />
          <div>
            <QButton
              variant="secondary"
              size="xs"
              testId="page-design-save-text"
              onClick={submit}
            >
              {t('pageDesign.applyText')}
            </QButton>
          </div>
        </div>
      )}
    </div>
  );
}

export function PageDesignDialog() {
  const { t } = useI18n();
  const {
    structure,
    volumeSettings,
    images,
    localAssets,
    pageDesignTarget,
    setPageDesignTarget,
    updateTypography,
    updateNode,
    registerCraftAsset,
    refreshAssets,
    pushToast,
  } = useStudio();

  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const [thumbRev, setThumbRev] = useState(0);
  const [uploading, setUploading] = useState(false);
  const [textDirty, setTextDirty] = useState(false);
  const dirtyGuard = useDirtyGuard(textDirty);

  const containers = useMemo(
    () => (structure ? collectContainerNodes(structure.tree) : []),
    [structure],
  );
  const layout = volumeSettings?.layout;
  const open = pageDesignTarget !== null;

  useEffect(() => {
    if (open && !localAssets) {
      void refreshAssets();
    }
  }, [open, localAssets, refreshAssets]);

  const activeTarget: PageDesignTarget = pageDesignTarget ?? { kind: 'title_page' };

  if (!volumeSettings || !layout) return null;

  const slotKey =
    activeTarget.kind === 'title_page'
      ? 'title'
      : activeTarget.kind === 'end_page'
        ? 'end'
        : `div:${activeTarget.nodeId}`;

  const slotOptions = [
    { value: 'title', label: t('pageDesign.slotTitle') },
    ...containers.map((c) => ({
      value: `div:${c.id}`,
      label: t('pageDesign.slotDivider', { title: c.title }),
    })),
    { value: 'end', label: t('pageDesign.slotEnd') },
  ];

  const returnToBookOptions = activeTarget.returnToBookOptions;
  const handleSlotChange = (val: string) => {
    if (val === 'title') {
      setPageDesignTarget({ kind: 'title_page', returnToBookOptions });
    } else if (val === 'end') {
      setPageDesignTarget({ kind: 'end_page', returnToBookOptions });
    } else if (val.startsWith('div:')) {
      const nid = Number(val.slice(4));
      const found = containers.find((c) => c.id === nid);
      if (found) {
        setPageDesignTarget({
          kind: 'divider_page',
          nodeId: found.id,
          title: found.title,
          returnToBookOptions,
        });
      }
    }
  };

  const currentAssetId: string | null =
    activeTarget.kind === 'title_page'
      ? (layout.title_page_asset ?? null)
      : activeTarget.kind === 'end_page'
        ? (layout.end_page_asset ?? null)
        : (layout.divider_page_assets?.[String(activeTarget.nodeId)] ?? null);

  const currentArtworkDiagnostic =
    (currentAssetId &&
      (volumeSettings.artwork_diagnostics ?? []).find(
        (d) =>
          d.asset_id === currentAssetId &&
          d.role === activeTarget.kind &&
          (activeTarget.kind !== 'divider_page' || d.node_id === activeTarget.nodeId),
      )) ||
    null;

  const bookImageIdSet = new Set(images.map((img) => img.asset_id));
  const savedPages = (localAssets?.pages ?? []).filter((id) => !bookImageIdSet.has(id));
  const listed = new Set([...bookImageIdSet, ...savedPages]);
  const savedChoices =
    currentAssetId && !listed.has(currentAssetId) ? [...savedPages, currentAssetId] : savedPages;
  const formatBookImageLabel = (img: (typeof images)[number]) => {
    const name = shortAssetName(img.asset_id);
    const cap = (img.caption_override ?? img.source_caption ?? '').trim();
    if (!cap) return name;
    const snippet = cap.length > 40 ? `${cap.slice(0, 39).trimEnd()}…` : cap;
    return `${name} · ${snippet}`;
  };
  const artworkOptions = [
    ...images.map((img) => ({
      value: img.asset_id,
      label: formatBookImageLabel(img),
      group: t('pageDesign.bookImages'),
    })),
    ...savedChoices.map((id) => ({ value: id, label: id, group: t('pageDesign.savedArtwork') })),
  ];

  const assignArtwork = async (assetId: string | null) => {
    if (activeTarget.kind === 'title_page') {
      await updateTypography({
        include_title_page: true,
        title_page_asset: assetId,
      });
    } else if (activeTarget.kind === 'end_page') {
      await updateTypography({
        include_end_page: true,
        end_page_asset: assetId,
      });
    } else {
      await updateTypography({
        divider_page_assets: { [String(activeTarget.nodeId)]: assetId },
      });
    }
  };

  const handleUploadArtwork = async (file: File) => {
    const stem = file.name
      .replace(/\.[^.]+$/, '')
      .replace(/[^a-zA-Z0-9_-]/g, '-')
      .replace(/^-+/, '')
      .slice(0, 64);
    const prefix =
      activeTarget.kind === 'title_page'
        ? 'title'
        : activeTarget.kind === 'end_page'
          ? 'end'
          : `divider-${activeTarget.nodeId}`;
    const assetId = stem ? `page-${stem}` : `page-${prefix}`;
    setUploading(true);
    try {
      await registerCraftAsset('pages', assetId, file, true);
      setThumbRev((n) => n + 1);
      await assignArtwork(assetId);
    } finally {
      setUploading(false);
    }
  };

  const handleSaveText = async (drafts: {
    title: string;
    subtitle: string;
    author: string;
    dividerTitle: string;
    endTitle: string;
    endSub: string;
  }) => {
    if (activeTarget.kind === 'title_page') {
      if (!drafts.title.trim()) {
        pushToast('warn', t('pageDesign.titleEmpty'));
        return;
      }
      await updateTypography({
        title: drafts.title.trim(),
        subtitle: drafts.subtitle.trim() || null,
        author_line: drafts.author.trim() || null,
      });
      pushToast('ok', t('pageDesign.titleUpdated'));
    } else if (activeTarget.kind === 'divider_page') {
      const next = drafts.dividerTitle.trim();
      if (!next) {
        pushToast('warn', t('pageDesign.dividerEmpty'));
        return;
      }
      await updateNode(activeTarget.nodeId, next);
      setPageDesignTarget({
        kind: 'divider_page',
        nodeId: activeTarget.nodeId,
        title: next,
        returnToBookOptions,
      });
    } else {
      await updateTypography({
        include_end_page: true,
        end_page_title: drafts.endTitle.trim() || null,
        end_page_subtitle: drafts.endSub.trim() || null,
      });
      pushToast('ok', t('pageDesign.endUpdated'));
    }
  };

  const trimWidth = layout.trim_width_mm.toFixed(0);
  const trimHeight = layout.trim_height_mm.toFixed(0);
  const formKey = `${open ? 'open' : 'closed'}:${slotKey}:${volumeSettings.volume_id}:${volumeSettings.title}:${volumeSettings.subtitle ?? ''}:${volumeSettings.author_line ?? ''}:${layout.end_page_title ?? ''}:${layout.end_page_subtitle ?? ''}`;

  return (
    <QDialog
      open={open}
      onOpenChange={(next) => {
        if (!next) setPageDesignTarget(null);
      }}
      title={t('pageDesign.dialogTitle')}
      description={t('pageDesign.dialogDescription')}
      size="md"
      testId="page-design-dialog"
      dirtyGuard={dirtyGuard}
      footer={({ requestClose }) => (
        <div className={styles.dialogFooterSpread}>
          <span className={styles.optHint}>
            {t('pageDesign.trimSize', { width: trimWidth, height: trimHeight })}
          </span>
          <QButton variant="primary" size="sm" onClick={requestClose}>
            {t('common.done')}
          </QButton>
        </div>
      )}
    >
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <QSelect<string>
          label={t('pageDesign.slotLabel')}
          title={t('pageDesign.slotTip')}
          value={slotKey}
          testId="page-design-slot-select"
          options={slotOptions}
          onChange={handleSlotChange}
        />

        <QSeparator />

        <PageDesignTextForm
          key={formKey}
          activeTarget={activeTarget}
          volumeSettings={volumeSettings}
          layout={layout}
          containers={containers}
          currentAssetId={currentAssetId}
          onSaveText={handleSaveText}
          onToggleTitle={(include_title_page) => void updateTypography({ include_title_page })}
          onToggleEnd={(include_end_page) => void updateTypography({ include_end_page })}
          onDirtyChange={setTextDirty}
        />

        <QSeparator />

        <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
          <div className={styles.blockCardHeader}>
            <span className={styles.optSectionTitle}>
              <ImageIcon size={13} aria-hidden="true" />
              {t('pageDesign.artworkHeading')}
            </span>
            <input
              ref={fileInputRef}
              type="file"
              accept="image/png,image/jpeg,image/webp,image/svg+xml,.png,.jpg,.jpeg,.webp,.svg"
              style={{ display: 'none' }}
              data-testid="page-design-file-input"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) void handleUploadArtwork(f);
                e.currentTarget.value = '';
              }}
            />
            <div className={styles.ribbonRow}>
              <QButton
                variant="secondary"
                size="xs"
                icon={<Upload size={12} />}
                busy={uploading}
                title={t('pageDesign.importArtworkTip')}
                testId="page-design-upload-artwork"
                onClick={() => fileInputRef.current?.click()}
              >
                {t('pageDesign.importArtwork')}
              </QButton>
              {currentAssetId && (
                <QButton
                  variant="ghost"
                  size="xs"
                  icon={<Trash2 size={12} />}
                  title={t('pageDesign.useTypographyTip')}
                  testId="page-design-clear-artwork"
                  onClick={() => void assignArtwork(null)}
                >
                  {t('pageDesign.useTypography')}
                </QButton>
              )}
            </div>
          </div>

          {artworkOptions.length > 0 && (
            <QSelect<string>
              label={t('pageDesign.assignedArtwork')}
              title={t('pageDesign.assignedArtworkTip')}
              value={currentAssetId ?? '__none__'}
              testId="page-design-artwork-select"
              options={[{ value: '__none__', label: t('pageDesign.noArtwork') }, ...artworkOptions]}
              onChange={(val) => void assignArtwork(val === '__none__' ? null : val)}
            />
          )}

          {currentAssetId ? (
            <PageArtworkPreview
              assetId={currentAssetId}
              trimW={layout.trim_width_mm}
              trimH={layout.trim_height_mm}
              rev={thumbRev}
              diagnostic={currentArtworkDiagnostic}
            />
          ) : (
            <span className={styles.optHint}>
              {t('pageDesign.artworkHint', { width: trimWidth, height: trimHeight })}
            </span>
          )}
        </div>
      </div>
    </QDialog>
  );
}
