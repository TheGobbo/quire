import { useState } from 'react';
import type { PhysicalSplitSpec, StructureReport } from '@/client/types';
import { collectLeafIds } from '@/state/structureTree';
import { useI18n } from '@/i18n';
import { useStudio } from '@/state/studioStore';
import { QButton, QCheckbox, QDialog, QInput, QNumberInput } from '@/ui';
import styles from '@/components/studio.module.css';

const DEFAULT_TARGET_PAGES = 260;

/**
 * Physical split dialogs, opened from the Structure ribbon or from canvas guidance
 * (oversize volumes). Mounted once at the Studio root and driven by `studioStore`.
 */
export function SplitDialogs() {
  const { structure, autoSplitRequest, explicitSplitsOpen } = useStudio();
  if (!structure) return null;
  return (
    <>
      {autoSplitRequest && (
        <AutoSplitDialog structure={structure} suggestedPages={autoSplitRequest.targetPages} />
      )}
      {explicitSplitsOpen && <ExplicitSplitsDialog structure={structure} />}
    </>
  );
}

function AutoSplitDialog({
  structure,
  suggestedPages,
}: {
  structure: StructureReport;
  suggestedPages?: number;
}) {
  const { t } = useI18n();
  const { autoSplitVolumes, closeAutoSplit } = useStudio();
  const [targetPages, setTargetPages] = useState(
    Math.min(1200, Math.max(24, Math.round(suggestedPages ?? DEFAULT_TARGET_PAGES))),
  );
  const [titlePrefix, setTitlePrefix] = useState(structure.title);
  const [subtitlePattern, setSubtitlePattern] = useState('Book {n}');
  const [respectContainers, setRespectContainers] = useState(false);

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) closeAutoSplit();
      }}
      title={t('structure.autoSplitTitle')}
      description={t('structure.autoSplitHint')}
      testId="auto-split-dialog"
      footer={
        <>
          <QButton variant="secondary" onClick={closeAutoSplit}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            testId="confirm-auto-split"
            onClick={async () => {
              closeAutoSplit();
              await autoSplitVolumes({
                targetPages,
                titlePrefix: titlePrefix.trim() || undefined,
                subtitlePattern: subtitlePattern.trim() || undefined,
                respectContainers,
              });
            }}
          >
            {t('common.apply')}
          </QButton>
        </>
      }
    >
      <div className={styles.formGrid}>
        <QNumberInput
          label={t('structure.targetPages')}
          value={targetPages}
          min={24}
          max={1200}
          step={16}
          unit="pp"
          testId="auto-split-target-pages"
          onChange={setTargetPages}
        />
        <QInput
          label={t('structure.subtitlePattern')}
          value={subtitlePattern}
          placeholder="Book {n}"
          testId="auto-split-subtitle-pattern"
          onChange={setSubtitlePattern}
        />
      </div>
      <QInput
        label={t('structure.titlePrefix')}
        value={titlePrefix}
        testId="auto-split-title-prefix"
        onChange={setTitlePrefix}
      />
      <QCheckbox
        label={t('structure.respectContainers')}
        checked={respectContainers}
        testId="auto-split-respect-containers"
        onChange={setRespectContainers}
      />
    </QDialog>
  );
}

interface DraftSplit {
  title: string;
  subtitle: string;
  author_line: string;
  nodeIdsText: string;
}

function draftsFromStructure(structure: StructureReport): DraftSplit[] {
  const allLeaves = collectLeafIds(structure.tree);
  return structure.volumes.map((v) => {
    const startIdx = v.first_node ? allLeaves.indexOf(v.first_node) : 0;
    const endIdx = v.last_node ? allLeaves.indexOf(v.last_node) : allLeaves.length - 1;
    const ids = startIdx >= 0 && endIdx >= startIdx ? allLeaves.slice(startIdx, endIdx + 1) : [];
    return {
      title: v.title,
      subtitle: v.subtitle ?? '',
      author_line: structure.authors[0] ?? '',
      nodeIdsText: ids.join(', '),
    };
  });
}

function ExplicitSplitsDialog({ structure }: { structure: StructureReport }) {
  const { t } = useI18n();
  const { setPhysicalSplits, setExplicitSplitsOpen } = useStudio();
  const [draftSplits, setDraftSplits] = useState<DraftSplit[]>(() =>
    draftsFromStructure(structure),
  );
  const close = () => setExplicitSplitsOpen(false);

  return (
    <QDialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
      title={t('structure.explicitTitle')}
      wide
      testId="explicit-splits-dialog"
      footer={
        <>
          <QButton
            variant="secondary"
            onClick={() =>
              setDraftSplits((prev) => [
                ...prev,
                {
                  title: structure.title || 'Untitled',
                  subtitle: `Book ${prev.length + 1}`,
                  author_line: structure.authors[0] ?? '',
                  nodeIdsText: '',
                },
              ])
            }
          >
            {t('structure.addVolume')}
          </QButton>
          <QButton variant="secondary" onClick={close}>
            {t('common.cancel')}
          </QButton>
          <QButton
            variant="primary"
            testId="confirm-explicit-splits"
            onClick={async () => {
              const specs: PhysicalSplitSpec[] = draftSplits
                .map((s) => ({
                  title: s.title.trim() || structure.title || 'Untitled',
                  subtitle: s.subtitle.trim() || undefined,
                  author_line: s.author_line.trim() || undefined,
                  node_ids: s.nodeIdsText
                    .split(/[,\s]+/)
                    .map((n) => Number(n.trim()))
                    .filter((n) => Number.isInteger(n) && n > 0),
                }))
                .filter((s) => s.node_ids.length > 0);
              if (specs.length > 0) {
                close();
                await setPhysicalSplits(specs);
              }
            }}
          >
            {t('common.apply')}
          </QButton>
        </>
      }
    >
      {draftSplits.map((split, idx) => (
        <div key={idx} className={styles.blockCard}>
          <div className={styles.formGrid}>
            <QInput
              label={`${t('structure.volumeTitle')} #${idx + 1}`}
              value={split.title}
              onChange={(v) =>
                setDraftSplits((prev) => prev.map((x, i) => (i === idx ? { ...x, title: v } : x)))
              }
            />
            <QInput
              label={t('structure.volumeSubtitle')}
              value={split.subtitle}
              onChange={(v) =>
                setDraftSplits((prev) =>
                  prev.map((x, i) => (i === idx ? { ...x, subtitle: v } : x)),
                )
              }
            />
          </div>
          <QInput
            label={t('structure.volumeNodes')}
            value={split.nodeIdsText}
            onChange={(v) =>
              setDraftSplits((prev) =>
                prev.map((x, i) => (i === idx ? { ...x, nodeIdsText: v } : x)),
              )
            }
          />
        </div>
      ))}
    </QDialog>
  );
}
