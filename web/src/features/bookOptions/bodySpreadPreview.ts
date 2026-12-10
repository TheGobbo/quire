import type { Mark, PreviewPart, PreviewViewModel } from './previewLinkParts';
import { runningPage, type SpreadContext } from './previewPage';

export interface SceneArt {
  /** Width over height of the scene-break ornament; `null` until it loads (drawn 4:1). */
  aspect: number | null;
}

/** Widest share of the measure a scene-break ornament may take. */
const SCENE_ART_MAX_SHARE = 0.8;

/**
 * Body Spread view: two running pages with running heads and folios, and a scene break on the
 * recto. Body prose is drawn as bars; the running heads are real type.
 */
export function layoutBodyView(ctx: SpreadContext, sceneArt: SceneArt): PreviewViewModel {
  const l = ctx.layout;
  const ta = ctx.recto;
  const mid = ta.y + ta.h * 0.5;

  const hasArt = Boolean(l.scene_break_asset);
  const glyph = l.scene_break_glyph.trim();
  const artH = hasArt ? (l.scene_break_height_mm ?? ctx.bounds.scene_break_height_mm.default) : 0;
  const aspect = sceneArt.aspect && sceneArt.aspect > 0 ? sceneArt.aspect : 4;
  const artW = Math.min(artH * aspect, ta.w * SCENE_ART_MAX_SHARE);
  const zoneH = hasArt ? Math.min(ta.h * 0.6, artW / aspect) : ctx.bodyMm;
  // Lines whose baseline falls in the zone give way to the break.
  const zoneTop = mid - zoneH / 2 - ctx.leadingMm / 2;
  const zoneBottom = mid + zoneH / 2 + ctx.leadingMm / 2;
  const skip = (b: number) => b > zoneTop && b < zoneBottom;

  const verso = runningPage(ctx, ctx.verso, true, 12);
  const recto = runningPage(ctx, ta, false, 13, { skip });

  const sceneMarks: Mark[] = [];
  const parts: PreviewPart[] = [...verso.parts, ...recto.parts];
  if (hasArt) {
    const box = { x: ta.x + (ta.w - artW) / 2, y: mid - zoneH / 2, w: artW, h: zoneH };
    sceneMarks.push({ k: 'art', role: 'scene', box, opacity: 1, align: 'center' });
    parts.push({ link: 'sceneBreak', kind: 'ring', box });
  } else if (glyph) {
    const w = ctx.measure(glyph, ctx.bodyMm);
    const baseline = mid + ctx.bodyMm * 0.33;
    sceneMarks.push({
      k: 'text',
      x: ta.x + ta.w / 2,
      y: baseline,
      text: glyph,
      sizeMm: ctx.bodyMm,
      ink: { accent: 'rules' },
      anchor: 'middle',
    });
    parts.push({
      link: 'sceneBreak',
      kind: 'ring',
      box: { x: ta.x + (ta.w - w) / 2, y: baseline - ctx.bodyMm * 0.75, w, h: ctx.bodyMm },
      accent: 'rules',
    });
  } else {
    parts.push({ link: 'sceneBreak', kind: 'ghost', box: { x: ta.x, y: mid - zoneH / 2, w: ta.w, h: zoneH } });
  }

  return {
    marks: [
      ...verso.marks,
      ...recto.marks,
      { k: 'group', testId: 'book-preview-scene-break', children: sceneMarks },
    ],
    parts,
    capGuides: null,
    notes: [...new Set([...verso.notes, ...recto.notes])],
  };
}
