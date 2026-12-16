import { describe, expect, it } from 'vitest';
import type { ImageDiagnostic } from '@/client/types';
import { imagePreviewLayout } from '@/features/panels/artworkFraming';
import { createTranslator } from '@/i18n';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import { isOptionsGroup, resolveOffState, walkSectionFields } from '@/ui';
import {
  verifyOptionsBounds,
  verifyOptionsEnumSets,
  verifyOptionsFields,
  verifyOptionsParts,
  verifyOptionsHelp,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import { buildIllustrationsSections } from './illustrations.options';
import {
  IMAGE_PREVIEW_LINKS,
  type ImagePreviewLink,
  type ImageSpecValues,
  imageReadoutFlags,
  sectionForImageLink,
} from './illustrationsModel';
import type { IllustrationCaptions } from './useIllustrationCaptions';

const { t, formatNumber } = createTranslator('en', null);

const SAMPLE_IMAGE: ImageDiagnostic = {
  role: 'illustration',
  asset_id: 'fig-1.png',
  mime: 'image/png',
  size_bytes: 120_000,
  width_px: 1200,
  height_px: 900,
  placement: 'inline',
  grayscale: false,
  contrast: 1,
  brightness: 0,
  width_percent: 85,
  cap_to_natural_size: true,
  rotation: 'deg0',
  alignment: 'center',
  plate_fit: 'margins',
  zoom: 1,
  offset_x: 0,
  offset_y: 0,
  effective_dpi: 240,
  effective_width_percent: 85,
  severity: 'ok',
} as ImageDiagnostic;

const NO_CAPTIONS: IllustrationCaptions = {
  drafts: {},
  errors: {},
  activeOccurrenceKey: null,
  inactivePlacements: new Map(),
  setActiveOccurrenceKey: () => {},
  registerInput: () => {},
  focusCaption: () => {},
  stageCaption: '',
  editDraft: () => {},
  hasDrafts: () => false,
  commitCaption: async () => true,
  resetCaption: async () => {},
};

function makeSections(
  placement: ImageSpecValues['placement'],
  item: ImageDiagnostic = SAMPLE_IMAGE,
) {
  const values: ImageSpecValues = {
    placement,
    widthPercent: 85,
    capToNaturalSize: true,
    grayscale: false,
    contrast: 1,
    brightness: 0,
    rotation: 'deg0',
    alignment: 'center',
    plateFit: 'margins',
    zoom: 1,
    offsetX: 0,
    offsetY: 0,
  };
  const sections = buildIllustrationsSections({
    item,
    values,
    imageBounds: TEST_CONTRACT_BOUNDS.image,
    layout: imagePreviewLayout(null),
    flags: imageReadoutFlags({ ...item, placement }),
    cropHitMax: false,
    captions: NO_CAPTIONS,
    t,
    formatNumber,
    onFollowView: () => {},
    onCommit: () => {},
    onStepCommit: () => {},
    onDraft: () => {},
    onCropHitMaxChange: () => {},
    widthTrack: null,
    resolution: null,
    dpiBadge: null,
  });
  return { sections, values };
}

function offFieldIds(sections: ReturnType<typeof makeSections>['sections'], values: ImageSpecValues) {
  const off: string[] = [];
  walkSectionFields(sections, ({ field }) => {
    if (resolveOffState(field.off?.(values)).disabled) off.push(field.id);
  });
  return off;
}

/** The reason each group states once when its controls are off, by group id. */
function groupNotes(sections: ReturnType<typeof makeSections>['sections'], values: ImageSpecValues) {
  const notes: Record<string, string | null> = {};
  for (const section of sections) {
    for (const item of section.items) {
      if (isOptionsGroup(item)) notes[item.id] = resolveOffState(item.off?.(values)).note?.text ?? null;
    }
  }
  return notes;
}

describe('Illustrations options definition contracts', () => {
  it('passes structure and ContractBounds.image invariants for every placement', () => {
    for (const placement of ['inline', 'full_page_plate', 'hidden'] as const) {
      const { sections, values } = makeSections(placement);
      expect(sections.map((s) => s.id)).toEqual(['page', 'image']);
      expect(verifyOptionsStructure(sections, values)).toEqual([]);
      expect(verifyOptionsHelp(sections, values, ['alignment'])).toEqual([]);
      const boundsCheck = verifyOptionsBounds(sections, TEST_CONTRACT_BOUNDS.image);
      expect(boundsCheck.violations).toEqual([]);
      expect(boundsCheck.boundKeys).toEqual(['contrast', 'brightness']);
    }
  });

  it('offers exactly the core placement, plate fit, and alignment values', () => {
    const { sections, values } = makeSections('inline');
    expect(
      verifyOptionsEnumSets(sections, values, {
        placement: ['inline', 'full_page_plate', 'hidden'],
        plateFit: ['margins', 'contain', 'cover'],
        alignment: ['left', 'center', 'right'],
      }),
    ).toEqual([]);
  });

  it('links every field to a stage part that a click on the stage routes back to its section', () => {
    const { sections, values } = makeSections('inline');
    const links = Object.keys(IMAGE_PREVIEW_LINKS) as ImagePreviewLink[];
    const parts = verifyOptionsParts(sections, values, links);
    expect(parts.violations).toEqual([]);
    expect(
      verifyOptionsFields(sections, (field, sectionId) => {
        const part = field.part as ImagePreviewLink | undefined;
        if (!part) return `field ${field.id} has no preview part`;
        const owner = sectionForImageLink(part);
        return owner === sectionId
          ? null
          : `part ${part} of field ${field.id} routes to ${owner}, not ${sectionId}`;
      }),
    ).toEqual([]);
  });

  it('turns off every control but Placement for a hidden image and says why once per group', () => {
    const inline = makeSections('inline');
    expect(offFieldIds(inline.sections, inline.values)).toEqual([]);
    expect(groupNotes(inline.sections, inline.values)).toEqual({ crop: null, tone: null });

    const hidden = makeSections('hidden');
    expect(offFieldIds(hidden.sections, hidden.values)).toEqual([
      'alignment',
      'caption',
      'rotation',
      'crop',
      'grayscale',
      'contrast',
      'brightness',
    ]);
    expect(groupNotes(hidden.sections, hidden.values)).toEqual({
      crop: t('images.hiddenLabel'),
      tone: t('images.hiddenLabel'),
    });
  });

  it('turns off only Tone for vector artwork', () => {
    const svg = { ...SAMPLE_IMAGE, mime: 'image/svg+xml' } as ImageDiagnostic;
    const { sections, values } = makeSections('inline', svg);
    expect(offFieldIds(sections, values)).toEqual(['grayscale', 'contrast', 'brightness']);
  });

  it('interpolates the live effective DPI into the smallest-crop note instead of leaking {dpi}', () => {
    const zoomedValues: ImageSpecValues = {
      placement: 'inline',
      widthPercent: 85,
      capToNaturalSize: true,
      grayscale: false,
      contrast: 1,
      brightness: 0,
      rotation: 'deg0',
      alignment: 'center',
      plateFit: 'margins',
      zoom: TEST_CONTRACT_BOUNDS.image.zoom.max,
      offsetX: 0,
      offsetY: 0,
    };
    const sections = buildIllustrationsSections({
      item: SAMPLE_IMAGE,
      values: zoomedValues,
      imageBounds: TEST_CONTRACT_BOUNDS.image,
      layout: imagePreviewLayout(null),
      flags: imageReadoutFlags(SAMPLE_IMAGE),
      cropHitMax: true,
      effectiveDpi: 187.6,
      captions: NO_CAPTIONS,
      t,
      formatNumber,
      onFollowView: () => {},
      onCommit: () => {},
      onStepCommit: () => {},
      onDraft: () => {},
      onCropHitMaxChange: () => {},
      widthTrack: null,
      resolution: null,
      dpiBadge: null,
    });
    let cropNote: string | null = null;
    walkSectionFields(sections, ({ field }) => {
      if (field.id === 'crop') {
        const res = field.note?.(zoomedValues);
        const first = Array.isArray(res) ? res[0] : (res as { text: string } | null | undefined);
        cropNote = first?.text ?? null;
      }
    });
    expect(cropNote).toBe('Minimum crop size (187 DPI)');
    expect(cropNote).not.toContain('{dpi}');
  });
});
