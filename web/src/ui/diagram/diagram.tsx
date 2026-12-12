import type { CSSProperties, ReactNode } from 'react';
import {
  DIAGRAM_BAR,
  DIAGRAM_PITCH,
  type DiagramScale,
  fitWordInBox,
  roundCoord,
} from './scale';
import styles from './diagram.module.css';

type CssVars = CSSProperties & Record<`--${string}`, string | number | undefined>;

function boxVars(l: number, t: number, w: number, h: number, extra?: CssVars): CssVars {
  return {
    '--x-l': roundCoord(l),
    '--x-t': roundCoord(t),
    '--x-w': roundCoord(w),
    '--x-h': roundCoord(h),
    ...extra,
  };
}

export interface DiagramBookProps {
  scale: DiagramScale;
  w: number;
  h: number;
  /** Book's own chosen accent ink color (CSS hex/color string), wired to `--x-ink`. */
  bookInk?: string | null;
  className?: string;
  testId?: string;
  ariaLabel?: string;
  children?: ReactNode;
}

/** Root container for a schematic diagram. Sizes itself from `scale.pz` and reserves `--x-e`. */
export function DiagramBook({
  scale,
  w,
  h,
  bookInk,
  className,
  testId,
  ariaLabel,
  children,
}: DiagramBookProps) {
  const e = scale.edge;
  const totalW = Number((w + 2 * e).toFixed(3));
  const totalH = Number((h + 2 * e).toFixed(3));
  const style: CssVars = {
    '--pz': `${scale.pz}px`,
    '--x-w': totalW,
    '--x-h': totalH,
    '--x-e': Number(e.toFixed(3)),
    ...(bookInk ? { '--x-ink': bookInk } : {}),
  };
  return (
    <div
      className={className ? `${styles.dg} ${className}` : styles.dg}
      style={style}
      data-testid={testId}
      aria-label={ariaLabel}
    >
      <div className={styles.dgIn}>{children}</div>
    </div>
  );
}

export interface DiagramPaperProps {
  l: number;
  t: number;
  w: number;
  h: number;
  className?: string;
  testId?: string;
  children?: ReactNode;
}

/** Flat cream book paper resting on the lit bench. */
export function DiagramPaper({ l, t, w, h, className, testId, children }: DiagramPaperProps) {
  return (
    <div
      className={className ? `${styles.dgPage} ${className}` : styles.dgPage}
      style={boxVars(l, t, w, h)}
      data-testid={testId}
    >
      {children}
    </div>
  );
}

export interface DiagramGhostProps {
  l: number;
  t: number;
  w: number;
  h: number;
  testId?: string;
  children?: ReactNode;
}

/** Dashed outline placeholder for a skipped or disabled page slot. */
export function DiagramGhost({ l, t, w, h, testId, children }: DiagramGhostProps) {
  return (
    <div className={styles.dgGhost} style={boxVars(l, t, w, h)} data-testid={testId}>
      {children}
    </div>
  );
}

export function DiagramSpine({ l, t, h }: { l: number; t: number; h: number }) {
  const style: CssVars = {
    '--x-l': roundCoord(l),
    '--x-t': roundCoord(t),
    '--x-h': roundCoord(h),
  };
  return <i className={styles.dgSpine} style={style} aria-hidden="true" />;
}

export type DiagramBoxVariant = 'plain' | 'block' | 'art' | 'image' | 'crop' | 'outline' | 'outlineDotted';

export interface DiagramBoxProps {
  l: number;
  t: number;
  w: number;
  h: number;
  variant?: DiagramBoxVariant;
  accent?: boolean;
  inked?: boolean;
  opacity?: number;
  zIndex?: number;
  className?: string;
  testId?: string;
  dataAttrs?: Record<`data-${string}`, string | undefined>;
  children?: ReactNode;
}

export function DiagramBox({
  l,
  t,
  w,
  h,
  variant = 'plain',
  accent = false,
  inked = false,
  opacity,
  zIndex,
  className,
  testId,
  dataAttrs,
  children,
}: DiagramBoxProps) {
  const variantClass =
    variant === 'block'
      ? styles.dgBlock
      : variant === 'art'
        ? styles.dgArt
        : variant === 'image'
          ? styles.dgImage
          : variant === 'crop'
            ? styles.dgCrop
            : variant === 'outline'
              ? styles.dgOutline
              : variant === 'outlineDotted'
                ? styles.dgOutlineDotted
                : '';
  const cls = [
    styles.dgBox,
    variantClass,
    variant === 'art' && accent ? styles.dgArtAccent : '',
    variant === 'art' && inked ? styles.dgArtInked : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');
  const style: CssVars = boxVars(l, t, w, h, {
    ...(opacity !== undefined ? { opacity } : {}),
    ...(zIndex !== undefined ? { zIndex } : {}),
  });
  return (
    <div className={cls} style={style} data-testid={testId} {...dataAttrs}>
      {children}
    </div>
  );
}

export type DiagramBarTone = 'rule' | 'ink' | 'strong' | 'accent' | 'shade' | 'inked';

export interface DiagramBarProps {
  l: number;
  t: number;
  w: number;
  h: number;
  tone?: DiagramBarTone;
  className?: string;
}

export function DiagramBar({ l, t, w, h, tone = 'rule', className }: DiagramBarProps) {
  const toneClass =
    tone === 'ink'
      ? styles.dgBarInk
      : tone === 'strong'
        ? styles.dgBarStrong
        : tone === 'accent'
          ? styles.dgBarAccent
          : tone === 'shade'
            ? styles.dgBarShade
            : tone === 'inked'
              ? styles.dgBarInked
              : '';
  const cls = [styles.dgBar, toneClass, className ?? ''].filter(Boolean).join(' ');
  return <div className={cls} style={boxVars(l, t, w, h)} aria-hidden="true" />;
}

export interface DiagramBarsProps {
  l: number;
  t: number;
  w: number;
  lines: number;
  paras?: readonly number[];
  indent?: number;
  noIndentFirst?: boolean;
  rtl?: boolean;
  skip?: { readonly lines: number; readonly width: number };
  first?: { readonly width: number; readonly tone?: DiagramBarTone; readonly bar?: number };
  pitch?: number;
  bar?: number;
  tone?: DiagramBarTone;
}

/** Body prose rendered as even horizontal bars with paragraph indents and short final lines. */
export function DiagramBars({
  l,
  t,
  w,
  lines,
  paras,
  indent = 6,
  noIndentFirst = false,
  rtl = false,
  skip,
  first,
  pitch = DIAGRAM_PITCH,
  bar = DIAGRAM_BAR,
  tone = 'rule',
}: DiagramBarsProps) {
  const paraList = paras ?? [lines];
  const nodes: ReactNode[] = [];
  let lineIdx = 0;

  paraList.forEach((count, pi) => {
    for (let j = 0; j < count && lineIdx < lines; j += 1, lineIdx += 1) {
      let x = l;
      let bw = w;
      const isFirst = j === 0;
      const isLast = j === count - 1;

      if (skip && lineIdx < skip.lines) {
        if (!rtl) x += skip.width;
        bw -= skip.width;
      } else if (isFirst && !(pi === 0 && noIndentFirst)) {
        if (!rtl) x += indent;
        bw -= indent;
      }

      if (isLast && count > 1) {
        const cut = bw * (0.3 + 0.13 * ((pi * 3 + count) % 4));
        if (rtl) x += cut;
        bw -= cut;
      }

      if (bw <= 0.5) continue;
      const y = t + lineIdx * pitch + (pitch - bar) / 2;

      if (lineIdx === 0 && first) {
        const fw = Math.min(bw, first.width);
        const fBar = first.bar ?? bar;
        const fx = rtl ? x + bw - fw : x;
        nodes.push(
          <DiagramBar
            key={`f-${lineIdx}`}
            l={fx}
            t={y + (bar - fBar) / 2}
            w={fw}
            h={fBar}
            tone={first.tone ?? 'ink'}
          />,
        );
        const restW = bw - fw - 1.5;
        if (restW > 2) {
          const rx = rtl ? x : x + fw + 1.5;
          nodes.push(
            <DiagramBar key={`r-${lineIdx}`} l={rx} t={y} w={restW} h={bar} tone={tone} />,
          );
        }
      } else {
        nodes.push(
          <DiagramBar key={`b-${lineIdx}`} l={x} t={y} w={bw} h={bar} tone={tone} />,
        );
      }
    }
  });

  return <>{nodes}</>;
}

export interface DiagramRuleProps {
  l: number;
  t: number;
  w: number;
  tone?: 'default' | 'accent' | 'inked' | 'dots';
  testId?: string;
}

export function DiagramRule({ l, t, w, tone = 'default', testId }: DiagramRuleProps) {
  const toneClass =
    tone === 'accent'
      ? styles.dgRuleAccent
      : tone === 'inked'
        ? styles.dgRuleInked
        : tone === 'dots'
          ? styles.dgRuleDots
          : '';
  const style: CssVars = {
    '--x-l': roundCoord(l),
    '--x-t': roundCoord(t),
    '--x-w': roundCoord(w),
  };
  return (
    <i
      className={toneClass ? `${styles.dgRule} ${toneClass}` : styles.dgRule}
      style={style}
      data-testid={testId}
      aria-hidden="true"
    />
  );
}

export interface DiagramWordProps {
  text: string;
  l: number;
  t: number;
  w: number;
  h: number;
  size?: 'sm' | 'title' | 'display' | 'cap';
  align?: 'center' | 'start' | 'end';
  caps?: 'as_written' | 'uppercase' | 'small_caps';
  italic?: boolean;
  accent?: boolean;
  inked?: boolean;
  quiet?: boolean;
  wrap?: boolean;
  clip?: boolean;
  fsPx?: number;
  lhPx?: number;
  trackEm?: number;
  lines?: number;
  fontFamily?: string;
  fontWeight?: number;
  testId?: string;
  dataAttrs?: Record<`data-${string}`, string | undefined>;
}

export function DiagramWord({
  text,
  l,
  t,
  w,
  h,
  size = 'sm',
  align = 'center',
  caps = 'as_written',
  italic = false,
  accent = false,
  inked = false,
  quiet = false,
  wrap = false,
  clip = false,
  fsPx,
  lhPx,
  trackEm,
  lines,
  fontFamily,
  fontWeight,
  testId,
  dataAttrs,
}: DiagramWordProps) {
  const sized = fsPx !== undefined && lhPx !== undefined;
  const cls = [
    styles.dgWord,
    size === 'title' ? styles.dgWordTitle : '',
    size === 'display' ? styles.dgWordDisplay : '',
    size === 'cap' ? styles.dgWordCap : '',
    align === 'start' ? styles.dgWordStart : align === 'end' ? styles.dgWordEnd : '',
    caps === 'uppercase'
      ? styles.dgWordUpper
      : caps === 'small_caps'
        ? styles.dgWordSmallCaps
        : '',
    italic ? styles.dgWordItalic : '',
    accent ? styles.dgWordAccent : '',
    inked ? styles.dgWordInked : '',
    quiet ? styles.dgWordQuiet : '',
    sized ? styles.dgWordSized : '',
    wrap ? styles.dgWordWrap : '',
    clip ? styles.dgWordClip : '',
  ]
    .filter(Boolean)
    .join(' ');
  const style: CssVars = boxVars(l, t, w, h, {
    ...(sized ? { '--x-fs': fsPx, '--x-lh': lhPx } : {}),
    ...(trackEm ? { '--x-track': trackEm } : {}),
    ...(lines ? { '--x-lines': lines } : {}),
    ...(fontFamily ? { fontFamily } : {}),
    ...(fontWeight !== undefined ? { fontWeight } : {}),
  });
  return (
    <div className={cls} style={style} data-testid={testId} {...dataAttrs}>
      <span>{text}</span>
    </div>
  );
}

export interface DiagramWordOrBarsProps {
  scale: DiagramScale;
  text: string;
  l: number;
  t: number;
  w: number;
  h: number;
  maxPx?: number;
  maxLines?: number;
  align?: 'center' | 'start' | 'end';
  caps?: 'as_written' | 'uppercase' | 'small_caps';
  italic?: boolean;
  trackEm?: number;
  inked?: boolean;
  quiet?: boolean;
  fontFamily?: string;
  barTone?: DiagramBarTone;
  testId?: string;
}

/** Draws readable `>= 11px` book words when they fit, or clean horizontal bars otherwise. */
export function DiagramWordOrBars({
  scale,
  text,
  l,
  t,
  w,
  h,
  maxPx = 12,
  maxLines = 1,
  align = 'center',
  caps = 'as_written',
  italic = false,
  trackEm = 0,
  inked = false,
  quiet = false,
  fontFamily,
  barTone = 'ink',
  testId,
}: DiagramWordOrBarsProps) {
  const fit = fitWordInBox(scale, text, w, h, {
    maxPx,
    maxLines,
    caps,
    track: trackEm,
  });
  if (fit) {
    return (
      <DiagramWord
        text={text}
        l={l}
        t={t}
        w={w}
        h={h}
        align={align}
        caps={caps}
        italic={italic}
        inked={inked}
        quiet={quiet}
        wrap={maxLines > 1}
        clip={maxLines === 1}
        fsPx={fit.px}
        lhPx={fit.lhPx}
        trackEm={trackEm}
        lines={fit.lines}
        fontFamily={fontFamily}
        testId={testId}
      />
    );
  }
  const barCount = Math.max(1, Math.min(maxLines, Math.floor(h / 5)));
  const bars: ReactNode[] = [];
  for (let i = 0; i < barCount; i += 1) {
    const bw = w * (i === barCount - 1 && barCount > 1 ? 0.5 : 0.8);
    const bx = align === 'start' ? l : align === 'end' ? l + w - bw : l + (w - bw) / 2;
    bars.push(
      <DiagramBar
        key={i}
        l={bx}
        t={t + h / 2 - barCount * 2.5 + i * 5 + 1}
        w={bw}
        h={3}
        tone={barTone}
      />,
    );
  }
  return (
    <div style={{ display: 'contents' }} data-testid={testId}>
      {bars}
    </div>
  );
}

export interface DiagramTagProps {
  text: string;
  l: number;
  t: number;
  w: number;
  h: number;
  align?: 'center' | 'start' | 'end';
  onPaperLabel?: boolean;
  bench?: boolean;
  guide?: boolean;
  strong?: boolean;
  testId?: string;
}

export function DiagramTag({
  text,
  l,
  t,
  w,
  h,
  align = 'center',
  onPaperLabel = false,
  bench = false,
  guide = false,
  strong = false,
  testId,
}: DiagramTagProps) {
  const cls = [
    styles.dgTag,
    align === 'start' ? styles.dgTagStart : align === 'end' ? styles.dgTagEnd : '',
    onPaperLabel ? styles.dgTagPaper : '',
    bench ? styles.dgTagBench : '',
    guide ? styles.dgTagGuide : '',
    strong ? styles.dgTagStrong : '',
  ]
    .filter(Boolean)
    .join(' ');
  return (
    <div className={cls} style={boxVars(l, t, w, h)} data-testid={testId}>
      <span>{text}</span>
    </div>
  );
}

export interface DiagramPartProps {
  /** Preview link key(s) matching the form definition (`part`). */
  part: string;
  l: number;
  t: number;
  w: number;
  h: number;
  linked?: boolean;
  dim?: 'v' | 'h';
  dimValue?: string;
  dimPlacement?: 'start' | 'end' | 'out' | 'in' | 'under';
  dimAnchor?: 'start' | 'end';
  alwaysShowDim?: boolean;
  onClick?: () => void;
  testId?: string;
  dataAttrs?: Record<`data-${string}`, string | undefined>;
  children?: ReactNode;
}

/**
 * Interactive named region on a schematic diagram. Shows a highlight outline and its true-value
 * dimension line only while `linked` (`Linked part` dimension mode).
 */
export function DiagramPart({
  part,
  l,
  t,
  w,
  h,
  linked = false,
  dim,
  dimValue,
  dimPlacement,
  dimAnchor,
  alwaysShowDim = false,
  onClick,
  testId,
  dataAttrs,
  children,
}: DiagramPartProps) {
  const z = Math.max(1, 400 - Math.round(Math.sqrt(Math.max(0, w * h))));
  const primaryPart = part.split(' ')[0];
  const dimClass = dim
    ? [
        styles.dgDim,
        dim === 'v' ? styles.dgDimV : styles.dgDimH,
        alwaysShowDim ? styles.dgDimAlways : '',
        dimPlacement === 'end'
          ? styles.dgDimEnd
          : dimPlacement === 'out'
            ? styles.dgDimOut
            : dimPlacement === 'in'
              ? styles.dgDimIn
              : dimPlacement === 'under'
                ? styles.dgDimUnder
                : '',
        dimAnchor === 'start'
          ? styles.dgDimFromStart
          : dimAnchor === 'end'
            ? styles.dgDimFromEnd
            : '',
      ]
        .filter(Boolean)
        .join(' ')
    : '';

  return (
    <div
      className={`${styles.dgBox} ${styles.dgPart} ${onClick ? styles.dgPartClickable : ''}`}
      style={boxVars(l, t, w, h, { '--x-z': z })}
      data-part={part}
      data-link={primaryPart}
      data-linked={linked ? '' : undefined}
      data-testid={testId}
      onClick={onClick}
      {...dataAttrs}
    >
      {children}
      {dim && dimValue && (
        <i className={dimClass} data-dim={primaryPart} aria-hidden="true">
          <b>{dimValue}</b>
        </i>
      )}
    </div>
  );
}

export interface DiagramFleuronProps {
  imgSrc?: string | null;
  imgTestId?: string;
  align?: 'center' | 'start' | 'end';
}

/** Vector fleuron placeholder or uploaded artwork preview image. */
export function DiagramFleuron({ imgSrc, imgTestId, align = 'center' }: DiagramFleuronProps) {
  if (imgSrc) {
    const objectPosition =
      align === 'start' ? 'left center' : align === 'end' ? 'right center' : 'center';
    return (
      <img
        src={imgSrc}
        alt=""
        className={styles.dgOrnamentImg}
        style={{ objectPosition }}
        data-testid={imgTestId}
      />
    );
  }
  return (
    <svg
      viewBox="0 0 60 20"
      preserveAspectRatio="xMidYMid meet"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.4}
      strokeLinecap="round"
      vectorEffect="non-scaling-stroke"
    >
      <path d="M30 3c3 3 3 11 0 14c-3-3-3-11 0-14z" fill="currentColor" />
      <path d="M24 10C18 4 10 4 4 10M24 10C18 16 10 16 4 10M36 10C42 4 50 4 56 10M36 10C42 16 50 16 56 10" />
    </svg>
  );
}

export interface DiagramGuideLine {
  readonly x1: number;
  readonly y1: number;
  readonly x2: number;
  readonly y2: number;
  readonly kind?: 'fold' | 'margin';
}

export function DiagramGuides({ lines }: { lines: readonly DiagramGuideLine[] }) {
  return (
    <svg className={styles.dgGuides} aria-hidden="true">
      {lines.map((g, idx) => (
        <line
          key={idx}
          className={g.kind === 'margin' ? styles.dgGuideMargin : styles.dgGuideFold}
          x1={`${g.x1}%`}
          y1={`${g.y1}%`}
          x2={`${g.x2}%`}
          y2={`${g.y2}%`}
        />
      ))}
    </svg>
  );
}
