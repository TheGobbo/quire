import { humanizeError } from '@/client/humanizeError';
import { isPatternFault, QuireError, type FindChapterBreaksArgs } from '@/client/types';
import { editChapterId, editScopeIds } from '@/features/editReview/editReviewModel';
import {
  chapterBreakRuleKind,
  checkedSplitPoints,
  proofingToolOf,
  ruleAwaitsText,
  splitCandidateKey,
} from './helpers';
import type { SliceSet, SplitToolState, StoreGet, StudioActions, StudioDeps } from './types';

export type SplitToolSliceActions = Pick<
  StudioActions,
  | 'openSplitChapters'
  | 'setSplitRule'
  | 'setSplitMaxChars'
  | 'setSplitIncludeHeadings'
  | 'scanChapterBreaks'
  | 'checkSplitCandidates'
  | 'setSplitActiveCandidate'
>;

/**
 * Split Chapters review state: the scan of chapter break candidates and the dry run of the split
 * the checked ones make. Each reply is checked against its request sequence and the project
 * generation, so a slow reply never overwrites a newer scan, plan or book.
 */
export function createSplitToolSlice(
  set: SliceSet,
  get: StoreGet,
  deps: StudioDeps,
): SplitToolSliceActions {
  let scanSeq = 0;
  let dryRunSeq = 0;
  /** Arguments of the report on screen; a scan with other arguments clears it first. */
  let reportArgs: string | null = null;

  const patch = (next: Partial<SplitToolState>) =>
    set((s) => ({ splitTool: { ...s.splitTool, ...next } }));
  const message = (err: unknown) => humanizeError(err, deps.i18n.t).message;
  const reviewing = (gen: number) =>
    get().projectGen === gen && proofingToolOf(get()) === 'chapters';

  const planSplit = async () => {
    const seq = ++dryRunSeq;
    const { client, projectGen, splitTool } = get();
    const report = splitTool.scanReport;
    const points = report ? checkedSplitPoints(report, splitTool.excludedKeys) : [];
    if (!client || !report || points.length === 0) {
      patch({ dryRunReport: null, dryRunPending: false, dryRunError: null });
      return;
    }
    patch({ dryRunPending: true, dryRunError: null });
    const current = () =>
      seq === dryRunSeq && reviewing(projectGen) && get().splitTool.scanReport === report;
    try {
      const plan = await client.splitAt(points, report.state_version, true);
      if (!current()) return;
      patch({ dryRunReport: plan, dryRunPending: false });
    } catch (err) {
      if (!current()) return;
      patch({ dryRunReport: null, dryRunPending: false, dryRunError: message(err) });
      // The book changed after the scan: the candidates themselves need reading again.
      if (err instanceof QuireError && err.code === 'stale_preview') {
        void get().scanChapterBreaks({ force: true });
      }
    }
  };

  const changeRule = (next: Partial<SplitToolState>) => {
    patch({ ...next, excludedKeys: [], activeCandidateKey: null });
    void get().scanChapterBreaks();
  };

  return {
    openSplitChapters: () => {
      const s = get();
      if (!s.structure || !s.capabilities.can_typeset) return;
      s.setProofingTool('chapters');
      if (proofingToolOf(get()) !== 'chapters') return;
      if (get().splitTool.maxChars === null) {
        patch({ maxChars: s.structure.bounds.chapter_split.max_chars.default });
      }
      void get().scanChapterBreaks();
    },

    setSplitRule: (rule) =>
      changeRule({
        rule,
        rulesByKind: { ...get().splitTool.rulesByKind, [chapterBreakRuleKind(rule)]: rule },
      }),

    setSplitMaxChars: (maxChars) => changeRule({ maxChars }),

    setSplitIncludeHeadings: (includeHeadings) => changeRule({ includeHeadings }),

    scanChapterBreaks: async (opts) => {
      const s = get();
      const { client, structure, splitTool, projectGen } = s;
      if (!client || !structure || proofingToolOf(s) !== 'chapters') return;
      const book = structure.volumes.find((v) => v.volume_id === s.activeVolumeId)?.node_ids;
      const scope = editScopeIds(s.editTool.scope, book, editChapterId(s));
      if (scope === null || ruleAwaitsText(splitTool.rule)) {
        scanSeq += 1;
        dryRunSeq += 1;
        reportArgs = null;
        patch({
          scanKey: null,
          scanPending: false,
          scanError: null,
          scanReport: null,
          dryRunReport: null,
          dryRunPending: false,
          dryRunError: null,
        });
        return;
      }
      const args: FindChapterBreaksArgs = {
        rule: splitTool.rule,
        max_chars: splitTool.maxChars ?? structure.bounds.chapter_split.max_chars.default,
        include_headings: splitTool.includeHeadings,
        ...(scope ? { scope_node_ids: scope } : {}),
      };
      const argsKey = JSON.stringify(args);
      const key = `${argsKey}@${structure.state_version}`;
      if (!opts?.force && key === splitTool.scanKey) return;
      const seq = ++scanSeq;
      // A rescan of the same rule keeps its list on screen; another rule's list would mislead.
      const sameArgs = argsKey === reportArgs && splitTool.scanReport !== null;
      if (!sameArgs) {
        dryRunSeq += 1;
        reportArgs = null;
      }
      patch({
        scanKey: key,
        scanPending: true,
        // Keep the previous explanation in place until the new expression has an answer.
        scanError: chapterBreakRuleKind(splitTool.rule) === 'regex' && splitTool.scanError?.pattern
          ? splitTool.scanError : null,
        ...(sameArgs
          ? {}
          : { scanReport: null, dryRunReport: null, dryRunPending: false, dryRunError: null }),
      });
      try {
        const report = await client.findChapterBreaks(args);
        if (seq !== scanSeq || !reviewing(projectGen)) return;
        const present = new Set(report.candidates.map(splitCandidateKey));
        const { excludedKeys, activeCandidateKey } = get().splitTool;
        reportArgs = argsKey;
        patch({
          scanReport: report,
          scanPending: false,
          scanError: null,
          excludedKeys: excludedKeys.filter((k) => present.has(k)),
          activeCandidateKey:
            activeCandidateKey !== null && present.has(activeCandidateKey) ? activeCandidateKey : null,
        });
        await planSplit();
      } catch (err) {
        if (seq !== scanSeq || !reviewing(projectGen)) return;
        dryRunSeq += 1;
        reportArgs = null;
        patch({
          scanPending: false,
          scanError: { message: message(err), pattern: isPatternFault(err) },
          scanReport: null,
          dryRunReport: null,
          dryRunPending: false,
          dryRunError: null,
        });
      }
    },

    checkSplitCandidates: (keys, checked) => {
      const excluded = new Set(get().splitTool.excludedKeys);
      for (const key of keys) {
        if (checked) excluded.delete(key);
        else excluded.add(key);
      }
      patch({ excludedKeys: [...excluded] });
      void planSplit();
    },

    setSplitActiveCandidate: (key) => patch({ activeCandidateKey: key }),
  };
}
