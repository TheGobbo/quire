import { useEffect, useMemo, useRef, useState } from 'react';
import { useI18n } from '@/i18n';
import tokensCss from '@/styles/tokens.css?raw';
import {
  ACCENT_PRESETS,
  type AccentPresetId,
  customAccentHex,
  DEFAULT_ACCENT,
  makeCustomAccent,
} from '@/theme/accents';
import { useTheme } from '@/theme/ThemeProvider';
import {
  BrandMark,
  QBadge,
  QBadgedIcon,
  QButton,
  QInput,
  QSectionHeading,
  QToolbar,
  QToolbarGroup,
  useHorizontalScrollEdges,
} from '@/ui';
import { Layers, Palette, TriangleAlert } from '@/ui/icons';
import styles from './KitchenSink.module.css';
import { sampleText, toolbarStyle, type KitchenCase } from './kitchenCase';

function extractCssVars(css: string, selector: string): Record<string, string> {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const re = new RegExp(`^${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`, 'm');
  const m = re.exec(css);
  if (!m) return {};
  const out: Record<string, string> = {};
  for (const decl of m[1].matchAll(/(--q-[a-z0-9-]+)\s*:\s*([^;]+);/g)) {
    out[decl[1]] = decl[2].trim();
  }
  return out;
}

/** Resolves chained `var(--q-...)` references directly from parsed tokens.css rules. */
function resolveCssVar(name: string, vars: Record<string, string>, depth = 0): string {
  if (depth > 8) return vars[name] ?? '';
  const raw = (vars[name] ?? '').trim();
  const m = /^var\(\s*(--q-[a-z0-9-]+)(?:\s*,\s*([^)]+))?\s*\)$/.exec(raw);
  if (!m) return raw;
  const resolved = resolveCssVar(m[1], vars, depth + 1);
  return resolved || (m[2]?.trim() ?? '');
}

interface ResolvedPresetTokens {
  surfaces: Record<string, string>;
  ink: string;
  fill: string;
  ok: string;
  warn: string;
  danger: string;
  guidePaper: string;
  guideBench: string;
  shiftNote: string | null;
}

function resolveAllPresetTokens(css: string, dark: boolean) {
  const selector = dark ? ":root[data-theme='dark']" : ':root';
  const root = { ...extractCssVars(css, ':root'), ...(dark ? extractCssVars(css, selector) : {}) };
  const result = {} as Record<AccentPresetId | 'custom', ResolvedPresetTokens>;
  for (const { id } of [...ACCENT_PRESETS, { id: 'custom' as const }]) {
    const vars = id === DEFAULT_ACCENT ? root : {
      ...root,
      ...extractCssVars(css, `${selector}:where([data-accent='${id}'])`),
    };
    const warnShifted = vars['--q-warn'] !== root['--q-warn'];
    result[id] = {
      surfaces: vars,
      ink: resolveCssVar('--q-accent', vars),
      fill: resolveCssVar('--q-accent-fill', vars),
      ok: resolveCssVar('--q-ok', vars),
      warn: resolveCssVar('--q-warn', vars),
      danger: resolveCssVar('--q-danger', vars),
      guidePaper: resolveCssVar('--q-guide-nonprint', vars),
      guideBench: resolveCssVar('--q-guide-nonprint-bench', vars),
      shiftNote: warnShifted ? 'warn shifted' : null,
    };
  }
  return result;
}

const SURFACE_TOKENS = [
  ['workbench', '--q-bg-workbench'],
  ['chrome', '--q-bg-chrome'],
  ['ribbon', '--q-bg-ribbon'],
  ['surface', '--q-bg-surface'],
  ['card', '--q-bg-card'],
  ['subtle', '--q-bg-surface-subtle'],
  ['warn-surface', '--q-warn-surface'],
  ['paper (constant)', '--q-paper-tint'],
] as const;

const DEFAULT_CUSTOM_SAMPLE = '#2d6a6a';

export function TokenMatrixSection({ replay }: { replay?: KitchenCase }) {
  const { t } = useI18n();
  const { resolved, accent, setAccent } = useTheme();
  const dark = resolved === 'dark';

  const tableWrapRef = useRef<HTMLDivElement | null>(null);
  const tableEdges = useHorizontalScrollEdges(tableWrapRef);
  const customReadoutRef = useRef<HTMLSpanElement | null>(null);
  const customInkRef = useRef<HTMLSpanElement | null>(null);
  const customFillRef = useRef<HTMLSpanElement | null>(null);

  const presetTokens = useMemo(() => resolveAllPresetTokens(tokensCss, dark), [dark]);
  const activePreset = ACCENT_PRESETS.find((p) => p.id === accent);
  const customHex = customAccentHex(accent);
  const isCustomActive = customHex !== null;
  const resolvedSurfaces = presetTokens[activePreset?.id ?? 'custom'].surfaces;
  const activeLabel = activePreset ? t(activePreset.labelKey) : t('settings.accentCustom');

  // Read live browser-clamped OKLCH custom accent colors after ThemeProvider commits data-accent.
  useEffect(() => {
    const el = customReadoutRef.current;
    if (!el) return;
    if (!isCustomActive) {
      el.textContent = 'OKLCH-clamped on select';
      return;
    }
    const frame = window.requestAnimationFrame(() => {
      const inkEl = customInkRef.current;
      const fillEl = customFillRef.current;
      const ink = inkEl ? getComputedStyle(inkEl).color : getComputedStyle(document.documentElement).getPropertyValue('--q-accent').trim();
      const fill = fillEl ? getComputedStyle(fillEl).backgroundColor : getComputedStyle(document.documentElement).getPropertyValue('--q-accent-fill').trim();
      el.textContent = `ink ${ink} · fill ${fill}`;
    });
    return () => window.cancelAnimationFrame(frame);
  }, [isCustomActive, customHex, dark]);

  return (
    <section id="tokens" className={styles.card} data-testid="ks-tokens-section">
      <div className={styles.sectionHeaderRow}>
        <div className={styles.sectionHeaderGrow}>
          <QSectionHeading ruled as="h2" icon={<Palette size={15} aria-hidden="true" />}>
            Live Token &amp; Palette Matrix
          </QSectionHeading>
        </div>
        <div className={styles.chipRow}>
          <span
            className={styles.chipRow}
            data-testid="ks-brand-mark"
            data-q-tip="Quire mark: tile in --q-accent-fill, unboxed glyph in --q-accent."
          >
            <BrandMark variant="tile" size={24} />
            <BrandMark variant="glyph" size={18} />
          </span>
          <span className={styles.paperPill} data-q-tip="Simulated paper stays cream in both Light and Dark themes.">
            Paper {resolvedSurfaces['--q-paper-tint'] || 'var(--q-paper-tint)'}
          </span>
          <QBadge tone="accent" testId="ks-active-palette-badge">
            {activeLabel} · {dark ? t('settings.themeDark') : t('settings.themeLight')}
          </QBadge>
        </div>
      </div>

      <div
        ref={tableWrapRef}
        className={styles.tableWrap}
        data-scroll-start={tableEdges.canScrollStart ? '' : undefined}
        data-scroll-end={tableEdges.canScrollEnd ? '' : undefined}
      >
        <table className={styles.matrixTable} aria-label="Bookcloth accent and status token matrix">
          <thead>
            <tr>
              <th>Preset (click to activate)</th>
              <th>Accent Ink / Fill</th>
              <th>Status (ok / warn / danger)</th>
              <th>Non-printing guides (paper / bench)</th>
            </tr>
          </thead>
          <tbody>
            {ACCENT_PRESETS.map((preset) => {
              const isSelected = accent === preset.id;
              const tok = presetTokens[preset.id];
              return (
                <tr
                  key={preset.id}
                  className={`${styles.matrixRow} ${isSelected ? styles.matrixRowActive : ''}`}
                  data-testid={`ks-preset-row-${preset.id}`}
                  onClick={() => setAccent(preset.id)}
                >
                  <td>
                    <button
                      type="button"
                      className={styles.presetButton}
                      aria-pressed={isSelected}
                      onClick={(e) => {
                        e.stopPropagation();
                        setAccent(preset.id);
                      }}
                    >
                      <span className={styles.tokDot} style={{ background: tok.fill }} />
                      <span>{t(preset.labelKey)}</span>
                      {tok.shiftNote && <span className={styles.presetNote}>({tok.shiftNote})</span>}
                    </button>
                  </td>
                  <td>
                    <div className={styles.chipRow}>
                      <span className={styles.tokPill} style={{ color: tok.ink }}>
                        <span className={styles.tokDot} style={{ background: tok.ink }} />
                        {tok.ink}
                      </span>
                      <span className={styles.tokFillPill} style={{ background: tok.fill }}>
                        {tok.fill === tok.ink ? 'fill' : tok.fill}
                      </span>
                    </div>
                  </td>
                  <td>
                    <div className={styles.chipRow}>
                      <span className={styles.tokPill} style={{ color: tok.ok }}>
                        <span className={styles.tokDot} style={{ background: tok.ok }} />
                        ok
                      </span>
                      <span className={styles.tokPill} style={{ color: tok.warn }}>
                        <span className={styles.tokDot} style={{ background: tok.warn }} />
                        warn
                      </span>
                      <span className={styles.tokPill} style={{ color: tok.danger }}>
                        <span className={styles.tokDot} style={{ background: tok.danger }} />
                        danger
                      </span>
                    </div>
                  </td>
                  <td>
                    <div className={styles.chipRow}>
                      <span
                        className={`${styles.guideChip} ${styles.guideChipPaper}`}
                        data-q-tip={`On cream paper: --q-guide-nonprint (${tok.guidePaper})`}
                      >
                        <svg width="38" height="8" viewBox="0 0 38 8" aria-hidden="true">
                          <line
                            x1="2"
                            y1="4"
                            x2="36"
                            y2="4"
                            stroke={tok.guidePaper}
                            strokeWidth="1.5"
                            strokeDasharray="5 3"
                          />
                        </svg>
                      </span>
                      <span
                        className={`${styles.guideChip} ${styles.guideChipBench}`}
                        data-q-tip={`On workbench: --q-guide-nonprint-bench (${tok.guideBench})`}
                      >
                        <svg width="38" height="8" viewBox="0 0 38 8" aria-hidden="true">
                          <line
                            x1="2"
                            y1="4"
                            x2="36"
                            y2="4"
                            stroke={tok.guideBench}
                            strokeWidth="1.5"
                            strokeDasharray="5 3"
                          />
                        </svg>
                      </span>
                    </div>
                  </td>
                </tr>
              );
            })}

            {/* Live Custom OKLCH-clamped row */}
            <tr
              className={`${styles.matrixRow} ${isCustomActive ? styles.matrixRowActive : ''}`}
              data-testid="ks-preset-row-custom"
              onClick={() => setAccent(makeCustomAccent(customHex ?? DEFAULT_CUSTOM_SAMPLE))}
            >
              <td>
                <button
                  type="button"
                  className={styles.presetButton}
                  aria-pressed={isCustomActive}
                  onClick={(e) => {
                    e.stopPropagation();
                    setAccent(makeCustomAccent(customHex ?? DEFAULT_CUSTOM_SAMPLE));
                  }}
                >
                  <span
                    className={styles.tokDot}
                    style={{ background: isCustomActive ? 'var(--q-accent-fill)' : DEFAULT_CUSTOM_SAMPLE }}
                  />
                  <span>{t('settings.accentCustom')}</span>
                  <span className={styles.presetNote}>
                    ({customHex ?? DEFAULT_CUSTOM_SAMPLE})
                  </span>
                </button>
              </td>
              <td>
                <div className={styles.chipRow}>
                  {isCustomActive ? (
                    <>
                      <span ref={customInkRef} className={styles.tokPill} style={{ color: 'var(--q-accent)' }}>
                        <span className={styles.tokDot} style={{ background: 'var(--q-accent)' }} />
                        ink
                      </span>
                      <span ref={customFillRef} className={styles.tokFillPill} style={{ background: 'var(--q-accent-fill)' }}>
                        fill
                      </span>
                    </>
                  ) : null}
                  <span ref={customReadoutRef} className={styles.presetNote} data-testid="ks-custom-accent-readout">
                    OKLCH-clamped on select
                  </span>
                </div>
              </td>
              <td>
                <div className={styles.chipRow}>
                  <span className={styles.tokPill} style={{ color: presetTokens.custom.ok }}>
                    <span className={styles.tokDot} style={{ background: presetTokens.custom.ok }} />
                    ok
                  </span>
                  <span className={styles.tokPill} style={{ color: presetTokens.custom.warn }}>
                    <span className={styles.tokDot} style={{ background: presetTokens.custom.warn }} />
                    warn
                  </span>
                  <span className={styles.tokPill} style={{ color: presetTokens.custom.danger }}>
                    <span className={styles.tokDot} style={{ background: presetTokens.custom.danger }} />
                    danger
                  </span>
                </div>
              </td>
              <td>
                <div className={styles.chipRow}>
                  <span
                    className={`${styles.guideChip} ${styles.guideChipPaper}`}
                    data-q-tip="Live --q-guide-nonprint on cream paper"
                  >
                    <svg width="38" height="8" viewBox="0 0 38 8" aria-hidden="true">
                      <line
                        x1="2"
                        y1="4"
                        x2="36"
                        y2="4"
                        stroke={isCustomActive ? 'var(--q-guide-nonprint)' : 'var(--q-paper-ink-muted)'}
                        strokeWidth="1.5"
                        strokeDasharray="5 3"
                      />
                    </svg>
                  </span>
                  <span
                    className={`${styles.guideChip} ${styles.guideChipBench}`}
                    data-q-tip="Live --q-guide-nonprint-bench on workbench"
                  >
                    <svg width="38" height="8" viewBox="0 0 38 8" aria-hidden="true">
                      <line
                        x1="2"
                        y1="4"
                        x2="36"
                        y2="4"
                        stroke={isCustomActive ? 'var(--q-guide-nonprint-bench)' : 'var(--q-ink-muted)'}
                        strokeWidth="1.5"
                        strokeDasharray="5 3"
                      />
                    </svg>
                  </span>
                </div>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      {/* Live surfaces & resolved CSS custom properties from tokens.css */}
      <div className={styles.surfaceGrid}>
        {SURFACE_TOKENS.map(([label, cssVar]) => (
          <div
            key={cssVar}
            className={`${styles.surfaceChip} ${cssVar === '--q-paper-tint' ? styles.surfaceChipPaper : ''}`}
            style={{ background: `var(${cssVar})` }}
          >
            <span className={styles.surfaceName}>{label}</span>
            <span className={styles.surfaceMeta}>{resolvedSurfaces[cssVar] || cssVar}</span>
          </div>
        ))}
      </div>

      <ButtonSpecimens replay={replay} />
    </section>
  );
}

function ButtonSpecimens({ replay }: { replay?: KitchenCase }) {
  const { t, tp } = useI18n();
  const [saving, setSaving] = useState(false);
  const [edited, setCaption] = useState<string>();
  const label = t('impose.signaturesMap');
  const initial = replay?.text === 'expanded'
    ? `⟦${label.replace(/[aeiou]/gi, '$&\u0301$&')}⟧`
    : replay?.text ? sampleText[replay.text] : '';
  const caption = edited ?? initial;
  const [active, setActive] = useState<'signatures' | 'warnings' | null>(null);

  return (
    <>
      <div className={styles.liveRow}>
        <QButton
          variant="primary"
          testId="ks-save"
          busy={saving}
          reserveBusyWidth
          onClick={() => setSaving(true)}
        >
          {t('common.save')}
        </QButton>
        <QButton variant="secondary" testId="ks-cancel" onClick={() => setSaving(false)}>
          {t('common.cancel')}
        </QButton>
        <QButton variant="ghost" onClick={() => setCaption('')}>
          {t('common.reset')}
        </QButton>
        <QButton variant="danger" size="sm">
          {t('common.delete')}
        </QButton>
        <QButton variant="secondary" size="sm" disabled>
          Disabled
        </QButton>
        <QButton variant="secondary" size="sm" busy>
          {t('common.loading')}
        </QButton>
        <QBadge tone="neutral">Neutral</QBadge>
        <QBadge tone="accent">Accent</QBadge>
        <QBadge tone="ok">OK</QBadge>
        <QBadge tone="warn">Warn</QBadge>
        <QBadge tone="danger">Danger</QBadge>
      </div>
      <div id="commands" className={styles.ribbonSpecimen}>
        <QInput
          label={t('edit.captionItem')}
          placeholder={label}
          value={caption}
          onChange={setCaption}
          testId="ks-command-label"
        />
        <div
          className={styles.ribbonWrap}
          dir={replay?.dir}
          style={toolbarStyle(replay?.width)}
        >
          <QToolbar
            ariaLabel={t('impose.section.signatures')}
            testId="ks-commands"
            scrollLeftLabel={t('ribbon.scrollLeft')}
            scrollRightLabel={t('ribbon.scrollRight')}
          >
            <QToolbarGroup label={t('impose.section.signatures')}>
              <QButton
                variant="ribbon"
                icon={<QBadgedIcon icon={<Layers size={20} />} count={120} tone="accent" />}
                testId="ks-signatures"
                pressed={active === 'signatures'}
                onClick={() => setActive(active === 'signatures' ? null : 'signatures')}
              >
                {caption.trim() || label}
              </QButton>
              <QButton
                variant="ribbon"
                icon={<QBadgedIcon icon={<TriangleAlert size={20} />} count={3} tone="warn" />}
                title={tp('status.warnings', 3)}
                testId="ks-warnings"
                pressed={active === 'warnings'}
                onClick={() => setActive(active === 'warnings' ? null : 'warnings')}
              >
                {t('inspector.tab.warnings')}
              </QButton>
            </QToolbarGroup>
          </QToolbar>
        </div>
      </div>
    </>
  );
}
