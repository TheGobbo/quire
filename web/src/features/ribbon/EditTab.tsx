import { Image as ImageIcon, Replace, Sparkles } from '@/ui/icons';
import { useState } from 'react';
import type { ReplaceReport, TypographyCleanReport } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import {
  QBadge,
  QButton,
  QCheckbox,
  QDialog,
  QInput,
  QToolbar,
  QToolbarGroup,
  QToolbarSeparator,
} from '@/ui';
import styles from '@/components/studio.module.css';

export function EditTab() {
  const { t, tp } = useI18n();
  const {
    structure,
    selectedNodeId,
    images,
    setImagesModalOpen,
    replaceText,
    applySmartTypography,
  } = useStudio();

  const [findOpen, setFindOpen] = useState(false);
  const [findStr, setFindStr] = useState('');
  const [replaceStr, setReplaceStr] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(true);
  const [includeTitles, setIncludeTitles] = useState(false);
  const [scopeCurrent, setScopeCurrent] = useState(false);
  const [replacePreview, setReplacePreview] = useState<ReplaceReport | null>(null);

  const [smartOpen, setSmartOpen] = useState(false);
  const [smartScopeCurrent, setSmartScopeCurrent] = useState(false);
  const [smartPreview, setSmartPreview] = useState<TypographyCleanReport | null>(null);

  const hasProject = Boolean(structure);
  const lowDpiCount = images.filter((i) => i.severity !== 'ok').length;

  return (
    <>
      <QToolbar ariaLabel={t('ribbon.tab.edit')} testId="ribbon-panel-edit">
        <QToolbarGroup label={t('edit.group.tools')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<Replace size={17} />}
            disabled={!hasProject}
            testId="ribbon-find-replace"
            onClick={() => {
              setReplacePreview(null);
              setFindOpen(true);
            }}
          >
            {t('edit.findReplace')}
          </QButton>
          <QButton
            variant="ribbon"
            icon={<Sparkles size={17} />}
            disabled={!hasProject}
            testId="ribbon-smart-typography"
            onClick={() => {
              setSmartPreview(null);
              setSmartOpen(true);
            }}
          >
            {t('edit.smartTypography')}
          </QButton>
        </QToolbarGroup>

        <QToolbarSeparator />

        <QToolbarGroup label={t('images.openGallery')} disabled={!hasProject}>
          <QButton
            variant="ribbon"
            icon={<ImageIcon size={17} />}
            disabled={!hasProject}
            testId="ribbon-open-images"
            onClick={() => setImagesModalOpen(true)}
          >
            {t('edit.openIllustrations')}
          </QButton>
          {lowDpiCount > 0 && (
            <QBadge tone="warn" testId="images-low-dpi-badge">
              {lowDpiCount} {t('images.dpiLow')}
            </QBadge>
          )}
        </QToolbarGroup>
      </QToolbar>

      {/* Find & Replace Dialog */}
      <QDialog
        open={findOpen}
        onOpenChange={setFindOpen}
        title={t('edit.findReplace')}
        wide
        testId="find-replace-dialog"
        footer={
          <>
            <QButton
              variant="secondary"
              disabled={!findStr}
              testId="btn-replace-dry-run"
              onClick={async () => {
                const res = await replaceText({
                  scopeNodeIds:
                    scopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                  find: findStr,
                  replace: replaceStr,
                  caseSensitive,
                  dryRun: true,
                  includeTitles,
                });
                setReplacePreview(res);
              }}
            >
              {t('edit.dryRun')}
            </QButton>
            <QButton
              variant="primary"
              disabled={!findStr}
              testId="btn-replace-apply"
              onClick={async () => {
                await replaceText({
                  scopeNodeIds:
                    scopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                  find: findStr,
                  replace: replaceStr,
                  caseSensitive,
                  dryRun: false,
                  includeTitles,
                });
                setFindOpen(false);
              }}
            >
              {t('edit.applyReplace')}
            </QButton>
          </>
        }
      >
        <div className={styles.formGrid}>
          <QInput
            label={t('edit.findLabel')}
            value={findStr}
            testId="input-find-text"
            onChange={setFindStr}
          />
          <QInput
            label={t('edit.replaceLabel')}
            value={replaceStr}
            testId="input-replace-text"
            onChange={setReplaceStr}
          />
        </div>
        <div className={styles.formRow}>
          <QCheckbox
            label={t('edit.caseSensitive')}
            checked={caseSensitive}
            onChange={setCaseSensitive}
          />
          <QCheckbox
            label={t('edit.includeTitles')}
            checked={includeTitles}
            onChange={setIncludeTitles}
          />
          <QCheckbox
            label={t('edit.scopeCurrentChapter')}
            checked={scopeCurrent}
            disabled={selectedNodeId === null}
            onChange={setScopeCurrent}
          />
        </div>

        {replacePreview && (
          <div>
            <div style={{ fontSize: 'var(--q-text-xs)', fontWeight: 600, marginBottom: 6 }}>
              {replacePreview.replacements === 0
                ? t('edit.noChanges')
                : tp('edit.matchesSummary', replacePreview.replacements)}
            </div>
            <div className={styles.diffList}>
              {replacePreview.samples.map((s, idx) => (
                <div key={idx} className={styles.diffItem}>
                  <span className={styles.diffBefore}>{s.before}</span>
                  <span className={styles.diffAfter}>{s.after}</span>
                </div>
              ))}
            </div>
          </div>
        )}
      </QDialog>

      {/* Smart Typography Dialog */}
      <QDialog
        open={smartOpen}
        onOpenChange={setSmartOpen}
        title={t('edit.smartTypography')}
        wide
        testId="smart-typography-dialog"
        footer={
          <>
            <QButton
              variant="secondary"
              testId="btn-smart-dry-run"
              onClick={async () => {
                const res = await applySmartTypography({
                  scopeNodeIds:
                    smartScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                  dryRun: true,
                });
                setSmartPreview(res);
              }}
            >
              {t('edit.dryRun')}
            </QButton>
            <QButton
              variant="primary"
              testId="btn-smart-apply"
              onClick={async () => {
                await applySmartTypography({
                  scopeNodeIds:
                    smartScopeCurrent && selectedNodeId !== null ? [selectedNodeId] : undefined,
                  dryRun: false,
                });
                setSmartOpen(false);
              }}
            >
              {t('edit.applySmart')}
            </QButton>
          </>
        }
      >
        <QCheckbox
          label={t('edit.scopeCurrentChapter')}
          checked={smartScopeCurrent}
          disabled={selectedNodeId === null}
          onChange={setSmartScopeCurrent}
        />
        {smartPreview && (
          <div>
            <div style={{ fontSize: 'var(--q-text-xs)', fontWeight: 600, marginBottom: 6 }}>
              {smartPreview.blocks_modified + smartPreview.titles_modified === 0
                ? t('edit.noChanges')
                : tp(
                    'edit.matchesSummary',
                    smartPreview.blocks_modified + smartPreview.titles_modified,
                  )}
            </div>
            <div className={styles.diffList}>
              {smartPreview.samples.map((s, idx) => (
                <div key={idx} className={styles.diffItem}>
                  <span className={styles.diffBefore}>{s.before}</span>
                  <span className={styles.diffAfter}>{s.after}</span>
                </div>
              ))}
            </div>
          </div>
        )}
      </QDialog>
    </>
  );
}
