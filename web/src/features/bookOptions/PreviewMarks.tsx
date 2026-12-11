import type { AccentTargets } from '@/client/types';
import {
  glide,
  LABEL_FONT,
  PAGE_INK,
  PAGE_INK_2,
  PAPER,
  PAPER_ACCENT,
  PAPER_RULE,
} from '@/features/imposeOptions/imposePreviewStage';
import type { BookPreviewLink } from './bookOptionsModel';
import {
  inkFill,
  isPartLinked,
  type Mark,
  type MmBox,
  type PreviewPart,
  type PreviewViewModel,
} from './previewLinkParts';
import { PREVIEW_SERIF, type TypeStyle } from './previewType';
import styles from './BookOptions.module.css';

const BAR_FILL = 'var(--q-paper-shade)';
const GUIDE = PAPER_ACCENT;
const PAPER_INKS = { ink: PAGE_INK, muted: PAGE_INK_2 };
/** Ring padding around a linked part, in mm. */
const RING_PAD_MM = 1.2;

export interface StageMap {
  /** Stage units per mm. */
  s: number;
  /** Stage offset of the spread's top-left trim corner. */
  pad: number;
}

export interface PreviewMarksProps {
  model: PreviewViewModel;
  map: StageMap;
  linked: BookPreviewLink | null;
  accent: string | null;
  inkTargets: AccentTargets;
  artUrls: { heading: string | null; scene: string | null };
  /** Unique prefix for clip-path ids. */
  uid: string;
}

function typeAttrs(type: TypeStyle | undefined, sizeMm: number, s: number) {
  return {
    fontWeight: type?.weight && type.weight !== 400 ? type.weight : undefined,
    fontStyle: type?.italic ? 'italic' : undefined,
    fontVariant: type?.smallCaps ? 'small-caps' : undefined,
    letterSpacing: type?.trackEm ? sizeMm * type.trackEm * s : undefined,
  };
}

/**
 * Draws a Book Options view model: printed marks, then the linked parts' dashed rings, bands with
 * calipers, and drop-cap guides, then click targets. Linking never recolors printed ink, so a
 * highlight never reads as accent ink.
 */
export function PreviewMarks({ model, map, linked, accent, inkTargets, artUrls, uid }: PreviewMarksProps) {
  const { s, pad } = map;
  const X = (mm: number) => pad + mm * s;
  const U = (mm: number) => mm * s;

  const box = (b: MmBox) => ({ x: X(b.x), y: X(b.y), width: U(b.w), height: U(b.h) });

  const renderMark = (m: Mark, key: number, path = ''): React.ReactNode => {
    switch (m.k) {
      case 'text':
        return (
          <text
            key={key}
            x={X(m.x)}
            y={X(m.y)}
            fontFamily={PREVIEW_SERIF}
            fontSize={U(m.sizeMm)}
            fill={inkFill(m.ink, accent, inkTargets, PAPER_INKS)}
            textAnchor={m.anchor ?? 'start'}
            {...typeAttrs(m.type, m.sizeMm, s)}
          >
            {m.text}
          </text>
        );
      case 'line':
        return (
          <text
            key={key}
            x={X(m.x)}
            y={X(m.y)}
            fontFamily={PREVIEW_SERIF}
            fontSize={U(m.sizeMm)}
            fill={PAGE_INK}
            textLength={m.words.length > 1 && !m.last ? U(m.width) : undefined}
            lengthAdjust="spacing"
          >
            {m.words.map((w, i) => (
              <tspan key={i} {...(w.lead ? typeAttrs(m.leadType, m.sizeMm, s) : {})}>
                {i > 0 ? ` ${w.text}` : w.text}
              </tspan>
            ))}
          </text>
        );
      case 'bar':
        return <rect key={key} {...box(m.box)} rx={U(0.2)} fill={BAR_FILL} />;
      case 'rule':
        return (
          <line
            key={key}
            x1={X(m.x1)}
            x2={X(m.x2)}
            y1={X(m.y)}
            y2={X(m.y)}
            stroke={inkFill(m.ink, accent, inkTargets, PAPER_INKS)}
            strokeWidth={Math.max(0.6, U(m.widthMm))}
            data-testid={m.testId}
          />
        );
      case 'dotted':
        return (
          <rect
            key={key}
            {...box(m.box)}
            fill="none"
            stroke={PAGE_INK_2}
            strokeWidth={1.1}
            strokeDasharray="0.1 3"
            strokeLinecap="round"
            opacity={0.8}
          />
        );
      case 'uiLabel':
        return (
          <text
            key={key}
            x={X(m.x)}
            y={X(m.y)}
            textAnchor="middle"
            dominantBaseline="central"
            fontFamily={LABEL_FONT}
            fontSize={8}
            fontWeight={500}
            fill={PAGE_INK_2}
          >
            {m.text}
          </text>
        );
      case 'art': {
        const url = m.role === 'heading' ? artUrls.heading : artUrls.scene;
        if (!url) {
          return (
            <rect
              key={key}
              {...box(m.box)}
              fill="none"
              stroke={PAGE_INK_2}
              strokeWidth={1.1}
              strokeDasharray="0.1 3"
              strokeLinecap="round"
              opacity={m.opacity}
            />
          );
        }
        return (
          <image
            key={key}
            href={url}
            {...box(m.box)}
            opacity={m.opacity < 1 ? m.opacity : undefined}
            preserveAspectRatio={
              m.align === 'start' ? 'xMinYMid meet' : m.align === 'end' ? 'xMaxYMid meet' : 'xMidYMid meet'
            }
            data-testid={m.role === 'heading' ? 'book-preview-heading-ornament-img' : 'book-preview-ornament-img'}
          />
        );
      }
      case 'woodcut': {
        const inset = m.box.w * 0.06;
        return (
          <g key={key} data-testid="book-preview-drop-cap-woodcut">
            <rect {...box(m.box)} fill={PAGE_INK} />
            <rect
              {...box({ x: m.box.x + inset, y: m.box.y + inset, w: m.box.w - 2 * inset, h: m.box.h - 2 * inset })}
              fill="none"
              stroke={PAPER_RULE}
              strokeWidth={0.6}
            />
            <text
              x={X(m.box.x + m.box.w / 2)}
              y={X(m.box.y + m.box.h * 0.78)}
              textAnchor="middle"
              fontFamily={PREVIEW_SERIF}
              fontSize={U(m.box.h * 0.82)}
              fontWeight={700}
              fill={PAPER}
            >
              {m.letter}
            </text>
          </g>
        );
      }
      case 'group': {
        const clipId = `${uid}-clip${path}-${key}`;
        const data = Object.fromEntries(
          Object.entries(m.data ?? {}).map(([k, v]) => [`data-${k}`, v]),
        );
        const inner = (
          <g
            className={m.glideY === undefined ? undefined : styles.previewGlide}
            style={m.glideY === undefined ? undefined : glide(0, U(m.glideY))}
            data-testid={m.testId}
            {...data}
          >
            {m.children.map((child, i) => renderMark(child, i, `${path}-${key}`))}
          </g>
        );
        if (!m.clip) return <g key={key}>{inner}</g>;
        return (
          <g key={key}>
            <defs>
              <clipPath id={clipId}>
                <rect {...box(m.clip)} />
              </clipPath>
            </defs>
            <g clipPath={`url(#${clipId})`}>{inner}</g>
          </g>
        );
      }
    }
  };

  const drawn = model.marks.map((m, i) => renderMark(m, i));

  const glided = (p: PreviewPart, node: React.ReactNode, key: string) =>
    p.glideY ? (
      <g key={key} className={styles.previewGlide} style={glide(0, U(p.glideY))}>
        {node}
      </g>
    ) : (
      <g key={key}>{node}</g>
    );

  const highlights: React.ReactNode[] = [];
  model.parts.forEach((p, i) => {
    if (!isPartLinked(p, linked, inkTargets)) return;
    const b = p.box;
    if (p.kind === 'band') {
      if (b.h <= 0) return;
      const cx = X(b.x + Math.min(5, b.w / 2));
      highlights.push(
        glided(
          p,
          <>
            <rect {...box(b)} fill={GUIDE} fillOpacity={0.13} />
            <line x1={cx} x2={cx} y1={X(b.y)} y2={X(b.y + b.h)} stroke={GUIDE} strokeWidth={1} />
            <line x1={cx - 3} x2={cx + 3} y1={X(b.y)} y2={X(b.y)} stroke={GUIDE} strokeWidth={1} />
            <line
              x1={cx - 3}
              x2={cx + 3}
              y1={X(b.y + b.h)}
              y2={X(b.y + b.h)}
              stroke={GUIDE}
              strokeWidth={1}
            />
          </>,
          `h${i}`,
        ),
      );
      return;
    }
    if (p.kind === 'page') {
      highlights.push(
        glided(
          p,
          <rect
            x={X(b.x) + 1}
            y={X(b.y) + 1}
            width={Math.max(0, U(b.w) - 2)}
            height={Math.max(0, U(b.h) - 2)}
            fill="none"
            stroke={GUIDE}
            strokeWidth={1.6}
          />,
          `h${i}`,
        ),
      );
      return;
    }
    const ghost = p.kind === 'ghost';
    highlights.push(
      glided(
        p,
        <rect
          {...box({ x: b.x - RING_PAD_MM, y: b.y - RING_PAD_MM, w: b.w + 2 * RING_PAD_MM, h: b.h + 2 * RING_PAD_MM })}
          rx={U(0.8)}
          fill={GUIDE}
          fillOpacity={ghost ? 0.05 : 0.08}
          stroke={GUIDE}
          strokeWidth={1.2}
          strokeDasharray={ghost ? '0.1 2.6' : '3 2'}
          strokeLinecap="round"
        />,
        `h${i}`,
      ),
    );
  });

  const guides = model.capGuides;
  if (guides && linked === 'dropCap') {
    highlights.push(
      <g key="cap-guides" className={styles.previewGlide} style={glide(0, U(guides.glideY))}>
        {[guides.capTop, guides.baseline].map((gy) => (
          <line
            key={gy}
            x1={X(guides.x - 2)}
            x2={X(guides.x + guides.w + 2)}
            y1={X(gy)}
            y2={X(gy)}
            stroke={GUIDE}
            strokeWidth={1}
            strokeDasharray="0.1 2.4"
            strokeLinecap="round"
          />
        ))}
        <rect
          {...box({ x: guides.gapX, y: guides.capTop, w: guides.gapW, h: guides.baseline - guides.capTop })}
          fill={GUIDE}
          fillOpacity={0.18}
        />
      </g>,
    );
  }

  // Larger targets first so a small part on top of a large one keeps its own click.
  const hits = model.parts
    .map((p, i) => ({ p, i }))
    .filter(({ p }) => !p.noHit)
    .sort((a, b) => b.p.box.w * b.p.box.h - a.p.box.w * a.p.box.h)
    .map(({ p, i }) => {
      const padMm = p.kind === 'band' || p.kind === 'page' ? 0 : RING_PAD_MM;
      const r = box({
        x: p.box.x - padMm,
        y: p.box.y - padMm,
        w: p.box.w + 2 * padMm,
        h: p.box.h + 2 * padMm,
      });
      return glided(
        p,
        <rect
          data-link={p.link}
          {...r}
          height={Math.max(r.height, 4)}
          fill="transparent"
          pointerEvents="all"
        />,
        `t${i}`,
      );
    });

  return (
    <>
      <g>{drawn}</g>
      <g pointerEvents="none">{highlights}</g>
      <g>{hits}</g>
    </>
  );
}
