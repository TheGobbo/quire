import { useMemo } from 'react';
import type { InspectorNudgeMeta, InspectorNudgeState } from '@/state/store/types';
import { type StudioStore, useStudioShallow } from '@/state/studioStore';

/** The inspector and the tutorial must agree on whether Check still describes this book. */
export function useNudgePreview(enabled = true) {
  const inputs = useStudioShallow((s) => {
    if (!enabled || !s.diagnostics) return null;
    const bounds = s.volumeSettings?.bounds ?? s.structure?.bounds;
    if (!bounds) return null;
    return {
      projectGen: s.projectGen,
      volumeId: s.activeVolumeId,
      settings: s.volumeSettings,
      diagnostics: s.diagnostics,
      maxLeading: s.inspectorNudgeMaxLeading ?? bounds.nudge.max_leading_delta_pt.default,
      maxTracking: s.inspectorNudgeMaxTracking ?? bounds.nudge.max_tracking_em.default,
      cached: s.inspectorNudgeState,
    };
  });

  // A limit edit or Check response should never rescan the chapters.
  const layout = inputs?.settings?.layout;
  const toc = inputs?.settings?.toc;
  const trailing = inputs?.diagnostics.short_trailing_pages;
  const overrides = layout?.chapter_overrides;
  const layoutSig = useMemo(
    () => layout ? JSON.stringify([{ ...layout, chapter_overrides: undefined }, toc]) : '',
    [layout, toc],
  );
  const trailingSig = useMemo(
    () => trailing?.map((s) => `${s.node_id}@${s.page}:${s.trailing_lines}`).join(',') ?? '',
    [trailing],
  );
  const overrideSig = useMemo(
    () => Object.entries(overrides ?? {})
      .map(([id, ov]) => `${id}:${ov.leading_delta_pt}:${ov.tracking_em}:${ov.drop_cap_asset ?? ''}`)
      .sort()
      .join(','),
    [overrides],
  );

  return useMemo(() => {
    if (!inputs) return null;
    const { projectGen, volumeId, settings, diagnostics, maxLeading, maxTracking, cached } = inputs;
    const meta: InspectorNudgeMeta = {
      projectGen,
      volumeId,
      layoutSig,
      trailingSig,
      overrideSig,
      totalPages: diagnostics.total_pages,
      shortCount: diagnostics.short_trailing_pages.length,
      totalSheets: diagnostics.signature_plan.total_sheets,
      maxLeading,
      maxTracking,
    };
    return { meta, report: currentReport(cached, meta, settings) };
  }, [inputs, layoutSig, trailingSig, overrideSig]);
}

function currentReport(
  cached: InspectorNudgeState | null,
  now: InspectorNudgeMeta,
  settings: StudioStore['volumeSettings'],
) {
  if (!cached) return null;
  const { report, meta } = cached;
  if (
    meta.projectGen !== now.projectGen ||
    meta.volumeId !== now.volumeId ||
    report.volume_id !== now.volumeId ||
    (meta.layoutSig !== '' && meta.layoutSig !== now.layoutSig)
  ) return null;

  if (report.dry_run) {
    if (
      now.totalPages !== report.before_pages ||
      now.shortCount !== report.before_short_trailing ||
      now.totalSheets !== report.before_sheets ||
      meta.trailingSig !== now.trailingSig ||
      meta.overrideSig !== now.overrideSig ||
      Math.abs(meta.maxLeading - now.maxLeading) > 1e-6 ||
      Math.abs(meta.maxTracking - now.maxTracking) > 1e-6
    ) return null;
  } else {
    // After Apply, compare the resulting pages and overrides to the saved book.
    if (
      now.totalPages !== report.after_pages ||
      now.shortCount !== report.after_short_trailing ||
      now.totalSheets !== report.after_sheets
    ) return null;
    for (const act of report.actions) {
      if (!act.resolved) continue;
      const saved = settings?.layout.chapter_overrides?.[String(act.node_id)];
      if (
        !saved ||
        Math.abs(saved.leading_delta_pt - act.leading_delta_pt) > 1e-4 ||
        Math.abs(saved.tracking_em - act.tracking_em) > 1e-5
      ) return null;
    }
  }
  return report;
}
