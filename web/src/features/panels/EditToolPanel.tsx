import { Quote, RefreshCw, Replace, X } from '@/ui/icons';
import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import type {
  ReplaceReport,
  ReplaceTextOptions,
  SmartRule,
  SmartTypographyOptions,
  TypographyCleanReport,
} from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioSelector, useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { modalDialogOpen, QBadge, QButton, QCheckbox, QInput } from '@/ui';
import studioStyles from '@/components/studio.module.css';
import styles from './EditToolPanel.module.css';
import {
  EditResultGroups,
  GROUP_PAGE_SIZE,
  type GroupRow,
  type LoadGroupPage,
} from './EditResultGroups';

/** Every Smart Typography rule, in the order the engine reports them. */
const SMART_RULES: readonly SmartRule[] = [
  'ellipsis',
  'dashes',
  'double_quotes',
  'single_quotes',
  'primes',
  'hebrew',
  'spaces',
];

/** What each rule does, shown as a hover tip. */
const RULE_EXAMPLES: Record<SmartRule, string> = {
  ellipsis: '... → …',
  dashes: '-- → —',
  double_quotes: '"a" → “a”',
  single_quotes: "'a' → ‘a’ · it's → it’s",
  primes: `5'11" → 5′11″`,
  hebrew: 'צה"ל → צה״ל',
  spaces: 'a␣␣b → a␣b',
};

/**
 * Side-by-side docked right panel for Smart Typography and Find & Replace.
 * Keyed by active book identity so inputs and previews reset cleanly across books.
 */
export function EditToolPanel() {
  const { rightToolPanel, structure, projectGen } = useStudioShallow((s) => ({
    rightToolPanel: s.rightToolPanel,
    structure: s.structure,
    projectGen: s.projectGen,
  }));
  if (!rightToolPanel || !structure) return null;
  return rightToolPanel === 'smart' ? (
    <SmartTypographyPanel key={projectGen} />
  ) : (
    <FindReplacePanel key={projectGen} />
  );
}

/** Shared panel state: the apply guard, open chapter groups, Escape to close. */
function usePanelShell(panel: 'smart' | 'find') {
  const store = useStudioStoreApi();
  const { setRightToolPanel, selectedNodeId } = useStudioShallow((s) => ({
    setRightToolPanel: s.setRightToolPanel,
    selectedNodeId: s.selectedNodeId,
  }));
  // An apply outlives the panel that started it. Its completion acts on the dock only while this
  // same panel is still the one shown: not after a switch to the sibling panel or another book.
  const mountedRef = useRef(false);
  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);
  const stillShown = useCallback(
    () => mountedRef.current && store.getState().rightToolPanel === panel,
    [store, panel],
  );
  // A real (non-dry-run) apply is in flight. The ref blocks a second click that lands before
  // React re-renders the disabled button; the state drives the disabled look.
  const [applying, setApplying] = useState(false);
  const applyingRef = useRef(false);
  const runApply = useCallback(async (apply: () => Promise<unknown>) => {
    if (applyingRef.current) return false;
    applyingRef.current = true;
    setApplying(true);
    try {
      const result = await apply();
      return result !== null && result !== false;
    } finally {
      applyingRef.current = false;
      setApplying(false);
    }
  }, []);

  // The chapter being edited starts open; every other group starts collapsed.
  const [openNodes, setOpenNodes] = useState<ReadonlySet<number>>(
    () => new Set(selectedNodeId !== null ? [selectedNodeId] : []),
  );
  const toggleNode = useCallback((nodeId: number) => {
    setOpenNodes((prev) => {
      const next = new Set(prev);
      if (!next.delete(nodeId)) next.add(nodeId);
      return next;
    });
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || modalDialogOpen(e)) return;
      // Yield to overlays stacked visually above the docked tool panel (mobile nav drawer,
      // or an active block editor that currently owns keyboard focus).
      if (document.querySelector('[data-testid="left-pane-drawer"]')) return;
      const target = e.target instanceof Element ? e.target : document.activeElement;
      if (target?.closest('[data-q-active-block-editor="true"]')) return;
      e.preventDefault();
      setRightToolPanel(null);
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [setRightToolPanel]);

  return { applying, runApply, stillShown, openNodes, toggleNode };
}

function PanelHeader({ icon, title, closeLabel }: { icon: ReactNode; title: string; closeLabel: string }) {
  const setRightToolPanel = useStudioSelector((s) => s.setRightToolPanel);
  return (
    <div className={styles.rightPanelHeader}>
      <div className={studioStyles.ribbonRow}>
        {icon}
        <h2 className={styles.rightPanelTitle}>{title}</h2>
      </div>
      <QButton
        variant="ghost"
        size="xs"
        icon={<X size={14} />}
        ariaLabel={closeLabel}
        onClick={() => setRightToolPanel(null)}
      />
    </div>
  );
}

function Totals({
  scanning,
  paragraphs,
  changes,
}: {
  scanning: boolean;
  paragraphs: number | null;
  changes: number;
}) {
  const { t, tp } = useI18n();
  if (paragraphs === null) {
    return <div className={styles.rightPanelSummary}>{scanning ? t('common.loading') : null}</div>;
  }
  return (
    <div className={styles.rightPanelSummary} aria-busy={scanning} data-testid="edit-totals">
      {changes === 0 ? (
        <span>{t('edit.noChanges')}</span>
      ) : (
        <>
          <QBadge tone="accent">{tp('edit.matchesSummary', changes)}</QBadge>{' '}
          <span>{tp('edit.paragraphsCount', paragraphs)}</span>
        </>
      )}
    </div>
  );
}

interface SmartScan {
  /** The query this report answers; chapter pages are fetched with the same one. */
  query: Omit<SmartTypographyOptions, 'dryRun' | 'samples'>;
  report: TypographyCleanReport;
}

function SmartTypographyPanel() {
  const { t, tp } = useI18n();
  const {
    setRightToolPanel,
    structure,
    volumeSettings,
    selectedNodeId,
    textDrafts,
    applySmartTypography,
  } = useStudioShallow((s) => ({
    setRightToolPanel: s.setRightToolPanel,
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    selectedNodeId: s.selectedNodeId,
    textDrafts: s.textDrafts,
    applySmartTypography: s.applySmartTypography,
  }));
  const textDraftCount = Object.keys(textDrafts).length;
  const { applying, runApply, stillShown, openNodes, toggleNode } = usePanelShell('smart');

  const [scopeCurrent, setScopeCurrent] = useState(false);
  const [disabledRules, setDisabledRules] = useState<readonly SmartRule[]>([]);
  const [scan, setScan] = useState<SmartScan | null>(null);
  const [scanning, setScanning] = useState(false);
  const [rescan, setRescan] = useState(0);
  // Last known count per rule for this scope, so an unticked rule still shows what it would do.
  const [ruleCounts, setRuleCounts] = useState<{ scope: string; counts: Partial<Record<SmartRule, number>> }>({
    scope: '',
    counts: {},
  });

  // Only a chapter-scoped scan follows the selection; a whole-book scan ignores it.
  const scopeNode = scopeCurrent ? selectedNodeId : null;
  const rulesKey = disabledRules.join(',');

  useEffect(() => {
    if (!structure) return;
    let cancelled = false;
    const off = rulesKey ? (rulesKey.split(',') as SmartRule[]) : [];
    const query: SmartScan['query'] = {
      scopeNodeIds: scopeNode !== null ? [scopeNode] : undefined,
      rules: off.length > 0 ? SMART_RULES.filter((r) => !off.includes(r)) : undefined,
    };
    const scopeKey = `${scopeNode ?? 'book'}`;
    const id = window.setTimeout(() => {
      setScanning(true);
      void applySmartTypography({ ...query, dryRun: true, samples: { limit: 0 } }).then((report) => {
        if (cancelled) return;
        setScanning(false);
        if (!report) return;
        setScan({ query, report });
        setRuleCounts((prev) => {
          const counts = prev.scope === scopeKey ? { ...prev.counts } : {};
          for (const r of SMART_RULES) {
            if (!off.includes(r)) counts[r] = report.by_rule?.[r] ?? 0;
          }
          return { scope: scopeKey, counts };
        });
      });
    }, 0);
    return () => {
      cancelled = true;
      window.clearTimeout(id);
    };
  }, [structure, scopeNode, rulesKey, rescan, applySmartTypography]);

  const loadPage: LoadGroupPage = useCallback(
    (nodeId, offset) =>
      scan
        ? applySmartTypography({
            ...scan.query,
            scopeNodeIds: [nodeId],
            dryRun: true,
            samples: { node_id: nodeId, offset, limit: GROUP_PAGE_SIZE },
          })
        : Promise.resolve(null),
    [scan, applySmartTypography],
  );

  const report = scan?.report ?? null;
  const changes = report?.substitutions ?? 0;
  const rows: GroupRow[] = (report?.by_node ?? []).map((n) => ({
    nodeId: n.node_id,
    title: n.title,
    count: n.substitutions,
  }));
  const counts = ruleCounts.counts;
  const shownRules = SMART_RULES.filter(
    (r) => disabledRules.includes(r) || (counts[r] ?? 0) > 0,
  );
  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';
  // The scan runs after the options change. Until it lands, the counts on screen describe the
  // previous options, so Apply stays off: what gets applied is what the panel shows.
  const scannedRules = scan?.query.rules ?? SMART_RULES;
  const scanCurrent =
    scan !== null &&
    (scan.query.scopeNodeIds?.[0] ?? null) === scopeNode &&
    scannedRules.length === SMART_RULES.length - disabledRules.length &&
    disabledRules.every((r) => !scannedRules.includes(r));

  // A chapter apply keeps the panel open on fresh counts, so the next chapter is one click away.
  const applyTo = (scopeNodeIds: number[] | undefined, closeAfter: boolean) => {
    if (!scan || !scanCurrent) return;
    void runApply(() =>
      applySmartTypography({ scopeNodeIds, rules: scan.query.rules, dryRun: false }),
    ).then((ran) => {
      if (!ran || !stillShown()) return;
      if (closeAfter) setRightToolPanel(null);
      else setRescan((n) => n + 1);
    });
  };

  return (
    <aside
      className={styles.rightToolPanel}
      aria-label={t('edit.smartTypography')}
      data-testid="smart-typography-dialog"
    >
      <PanelHeader
        icon={<Quote size={15} aria-hidden="true" />}
        title={t('edit.smartTypography')}
        closeLabel={t('common.colonPair', { a: t('common.close'), b: t('edit.smartTypography') })}
      />

      <div className={styles.rightPanelControls}>
        <div className={studioStyles.blockCardHeader}>
          <QCheckbox
            label={t('edit.scopeCurrentChapter')}
            checked={scopeCurrent}
            disabled={selectedNodeId === null}
            testId="smart-scope-current"
            onChange={setScopeCurrent}
          />
          <QButton
            variant="ghost"
            size="xs"
            icon={<RefreshCw size={12} />}
            ariaLabel={t('edit.dryRun')}
            title={t('edit.dryRun')}
            testId="btn-smart-dry-run"
            onClick={() => setRescan((n) => n + 1)}
          />
        </div>
        {shownRules.length > 0 && (
          <div className={styles.editRuleList}>
            {shownRules.map((rule) => (
              <div key={rule} className={styles.editRuleRow}>
                <QCheckbox
                  label={t(`edit.rule.${rule}`)}
                  title={RULE_EXAMPLES[rule]}
                  checked={!disabledRules.includes(rule)}
                  testId={`smart-rule-${rule}`}
                  onChange={(on) =>
                    setDisabledRules((prev) =>
                      on ? prev.filter((r) => r !== rule) : SMART_RULES.filter((r) => r === rule || prev.includes(r)),
                    )
                  }
                />
                {counts[rule] !== undefined && (
                  <span className={styles.editRuleCount}>{counts[rule]}</span>
                )}
              </div>
            ))}
          </div>
        )}
        <Totals
          scanning={scanning}
          paragraphs={report ? report.samples_total ?? report.blocks_modified + report.titles_modified : null}
          changes={changes}
        />
        {textDraftCount > 0 && (
          <div className={studioStyles.optHint} role="note" data-testid="edit-panel-drafts-note">
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </div>
        )}
      </div>

      <div className={styles.rightPanelList}>
        <EditResultGroups
          rows={rows}
          openNodes={openNodes}
          onToggle={toggleNode}
          loadPage={loadPage}
          onApply={(nodeId) => applyTo([nodeId], false)}
          applying={applying || !scanCurrent}
          dir={bookDir}
        />
      </div>

      <div className={styles.rightPanelFooter}>
        <QButton
          variant="secondary"
          size="sm"
          onClick={() => setRightToolPanel(null)}
        >
          {t('common.close')}
        </QButton>
        <QButton
          variant="primary"
          size="sm"
          disabled={changes === 0 || applying || !scanCurrent}
          title={changes === 0 ? t('edit.noChanges') : undefined}
          testId="btn-smart-apply"
          onClick={() => applyTo(scan?.query.scopeNodeIds, scan?.query.scopeNodeIds === undefined)}
        >
          {t('edit.applySmart')}
        </QButton>
      </div>
    </aside>
  );
}

interface FindScan {
  query: Omit<ReplaceTextOptions, 'dryRun' | 'samples'>;
  report: ReplaceReport;
}

function FindReplacePanel() {
  const { t, tp } = useI18n();
  const {
    setRightToolPanel,
    structure,
    volumeSettings,
    selectedNodeId,
    textDrafts,
    replaceText,
  } = useStudioShallow((s) => ({
    setRightToolPanel: s.setRightToolPanel,
    structure: s.structure,
    volumeSettings: s.volumeSettings,
    selectedNodeId: s.selectedNodeId,
    textDrafts: s.textDrafts,
    replaceText: s.replaceText,
  }));
  const textDraftCount = Object.keys(textDrafts).length;
  const { applying, runApply, stillShown, openNodes, toggleNode } = usePanelShell('find');

  const [findStr, setFindStr] = useState('');
  const [replaceStr, setReplaceStr] = useState('');
  const [caseSensitive, setCaseSensitive] = useState(true);
  const [wholeWord, setWholeWord] = useState(false);
  const [includeTitles, setIncludeTitles] = useState(false);
  const [scopeCurrent, setScopeCurrent] = useState(false);
  const [scan, setScan] = useState<FindScan | null>(null);
  const [scanning, setScanning] = useState(false);
  const [rescan, setRescan] = useState(0);

  const scopeNode = scopeCurrent ? selectedNodeId : null;

  // Debounced dry run as the query or options change.
  useEffect(() => {
    if (!structure) return;
    let cancelled = false;
    if (!findStr) {
      const clearId = window.setTimeout(() => setScan(null), 0);
      return () => window.clearTimeout(clearId);
    }
    const query: FindScan['query'] = {
      scopeNodeIds: scopeNode !== null ? [scopeNode] : undefined,
      find: findStr,
      replace: replaceStr,
      caseSensitive,
      wholeWord,
      includeTitles,
    };
    const id = window.setTimeout(() => {
      setScanning(true);
      void replaceText({ ...query, dryRun: true, samples: { limit: 0 } }).then((report) => {
        if (cancelled) return;
        setScanning(false);
        if (report) setScan({ query, report });
      });
    }, 180);
    return () => {
      cancelled = true;
      window.clearTimeout(id);
    };
  }, [structure, findStr, replaceStr, caseSensitive, wholeWord, includeTitles, scopeNode, rescan, replaceText]);

  const loadPage: LoadGroupPage = useCallback(
    (nodeId, offset) =>
      scan
        ? replaceText({
            ...scan.query,
            scopeNodeIds: [nodeId],
            dryRun: true,
            samples: { node_id: nodeId, offset, limit: GROUP_PAGE_SIZE },
          })
        : Promise.resolve(null),
    [scan, replaceText],
  );

  const report = scan?.report ?? null;
  const changes = report?.replacements ?? 0;
  const rows: GroupRow[] = (report?.by_node ?? []).map((n) => ({ nodeId: n.node_id, title: n.title, count: n.count }));
  const bookDir = volumeSettings?.layout.text_direction ?? 'ltr';

  // The dry run trails the fields by its debounce. Until it lands, the counts on screen describe
  // the previous query, so Replace stays off: what gets replaced is what the panel shows.
  const scanCurrent =
    scan !== null &&
    scan.query.find === findStr &&
    scan.query.replace === replaceStr &&
    scan.query.caseSensitive === caseSensitive &&
    scan.query.wholeWord === wholeWord &&
    scan.query.includeTitles === includeTitles &&
    (scan.query.scopeNodeIds?.[0] ?? null) === scopeNode;

  const applyTo = (scopeNodeIds: number[] | undefined, closeAfter: boolean) => {
    if (!scan || !scanCurrent) return;
    void runApply(() => replaceText({ ...scan.query, scopeNodeIds, dryRun: false })).then((ran) => {
      if (!ran || !stillShown()) return;
      if (closeAfter) setRightToolPanel(null);
      else setRescan((n) => n + 1);
    });
  };

  return (
    <aside
      className={styles.rightToolPanel}
      aria-label={t('edit.findReplace')}
      data-testid="find-replace-dialog"
    >
      <PanelHeader
        icon={<Replace size={15} aria-hidden="true" />}
        title={t('edit.findReplace')}
        closeLabel={t('common.colonPair', { a: t('common.close'), b: t('edit.findReplace') })}
      />

      <div className={styles.rightPanelControls}>
        <div className={styles.findInputsRow}>
          <QInput label={t('edit.findLabel')} value={findStr} testId="input-find-text" onChange={setFindStr} />
          <QInput
            label={t('edit.replaceLabel')}
            value={replaceStr}
            testId="input-replace-text"
            onChange={setReplaceStr}
          />
        </div>
        <div className={studioStyles.formRow}>
          <QCheckbox label={t('edit.caseSensitive')} checked={caseSensitive} onChange={setCaseSensitive} />
          <QCheckbox
            label={t('edit.wholeWord')}
            checked={wholeWord}
            testId="find-whole-word"
            onChange={setWholeWord}
          />
          <QCheckbox label={t('edit.includeTitles')} checked={includeTitles} onChange={setIncludeTitles} />
          <QCheckbox
            label={t('edit.scopeCurrentChapter')}
            checked={scopeCurrent}
            disabled={selectedNodeId === null}
            onChange={setScopeCurrent}
          />
        </div>
        <div className={studioStyles.blockCardHeader}>
          <Totals scanning={scanning} paragraphs={report ? report.samples_total ?? 0 : null} changes={changes} />
          <QButton
            variant="ghost"
            size="xs"
            disabled={!findStr}
            icon={<RefreshCw size={12} />}
            ariaLabel={t('edit.dryRun')}
            title={t('edit.dryRun')}
            testId="btn-replace-dry-run"
            onClick={() => setRescan((n) => n + 1)}
          />
        </div>
        {textDraftCount > 0 && (
          <div className={studioStyles.optHint} role="note" data-testid="edit-panel-drafts-note">
            {tp('edit.unsavedDraftsExcluded', textDraftCount)}
          </div>
        )}
      </div>

      <div className={styles.rightPanelList}>
        {scan && (
          <EditResultGroups
            rows={rows}
            openNodes={openNodes}
            onToggle={toggleNode}
            loadPage={loadPage}
            onApply={(nodeId) => applyTo([nodeId], false)}
            applying={applying || !scanCurrent}
            dir={bookDir}
          />
        )}
      </div>

      <div className={styles.rightPanelFooter}>
        <QButton variant="secondary" size="sm" onClick={() => setRightToolPanel(null)}>
          {t('common.close')}
        </QButton>
        <QButton
          variant="primary"
          size="sm"
          disabled={!findStr || changes === 0 || applying || !scanCurrent}
          title={findStr && changes === 0 ? t('edit.noChanges') : undefined}
          testId="btn-replace-apply"
          onClick={() => applyTo(scan?.query.scopeNodeIds, scan?.query.scopeNodeIds === undefined)}
        >
          {t('edit.applyReplace')}
        </QButton>
      </div>
    </aside>
  );
}
