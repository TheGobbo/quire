import { describe, expect, it } from 'vitest';
import type { AddedPage, ContractBounds, VolumeSettingsView } from '@/client/types';
import { DEFAULT_PAGE_FRAMING } from '@/features/panels/artworkFraming';
import { createTranslator } from '@/i18n';
import type { PageDesignTarget } from '@/state/store/types';
import {
  verifyOptionsBounds,
  verifyOptionsHelp,
  verifyOptionsStructure,
} from '@/ui/options/definitionContract';
import {
  type BookPagesFormValues,
  buildBookPagesSections,
} from './bookPages.options';

const { t } = createTranslator('en', null);

const SAMPLE_BOUNDS = {
  layout: {},
  imposition: {},
  image: { max_asset_bytes: 10_000_000 },
  page_artwork: {
    zoom: { min: 0.25, default: 1, max: 3 },
    cover_zoom_min: 1,
    offset_x: { min: -1, default: 0, max: 1 },
    offset_y: { min: -1, default: 0, max: 1 },
  },
  page_design: { max_added_pages: 50, max_added_text_bytes: 65_536 },
  split_target_pages: { min: 24, default: 256, max: 1200 },
} as unknown as ContractBounds;

const SAMPLE_ADDED_PAGE: AddedPage = {
  id: 'dedication-1',
  kind: 'dedication',
  position: { slot: 'after_title' },
  starts_on: 'recto',
  name: 'Dedication',
  heading: null,
  text: 'For the reader.',
  source: null,
  asset_id: null,
  framing: { ...DEFAULT_PAGE_FRAMING },
  list_in_contents: false,
  enabled: true,
};

const SAMPLE_SETTINGS = {
  title: 'The Canterville Ghost',
  subtitle: null,
  author_line: 'Oscar Wilde',
  toc: { enabled: true },
  end_page_lines: { default_title: 'The End', default_subtitle: null },
} as unknown as VolumeSettingsView;

function makeSections(target: PageDesignTarget, hasArtwork = false) {
  const activeAddedPage = target.kind === 'added_page' ? SAMPLE_ADDED_PAGE : null;
  const values: BookPagesFormValues = {
    targetKind: target.kind,
    hasArtwork,
    fit: 'contain',
    rotation: DEFAULT_PAGE_FRAMING.rotation,
    zoom: 1,
    offset_x: 0,
    offset_y: 0,
    addedKind: activeAddedPage?.kind ?? 'dedication',
    addedPosition: 'after_title',
    addedStartsOn: activeAddedPage?.starts_on ?? 'recto',
    addedListInContents: activeAddedPage?.list_in_contents ?? false,
  };
  const sections = buildBookPagesSections({
    activeTarget: target,
    activeAddedPage,
    volumeSettings: SAMPLE_SETTINGS,
    bookPages: [],
    addedPages: [SAMPLE_ADDED_PAGE],
    images: [],
    savedPageAssets: [],
    bounds: SAMPLE_BOUNDS,
    textDrafts: {
      title: 'The Canterville Ghost',
      subtitle: '',
      author: 'Oscar Wilde',
      dividerTitle: 'Part I',
      endTitle: '',
      endSubtitle: '',
      addedName: 'Dedication',
      addedText: 'For the reader.',
      addedSource: '',
    },
    textError: null,
    onRegisterInput: () => {},
    currentAssetId: hasArtwork ? 'title-art.png' : null,
    currentFraming: { ...DEFAULT_PAGE_FRAMING },
    artworkDiagnostic: null,
    frameBoundHit: null,
    canPanX: true,
    canPanY: true,
    uploading: false,
    t,
    onTextChange: () => {},
    onCommitText: async () => true,
    onAssignArtwork: () => {},
    onTriggerUpload: () => {},
    onChangeFramingImmediate: () => {},
    onChangeFramingDebounced: () => {},
    onResetFraming: () => {},
    onUpdateAddedPage: () => {},
    onMoveAddedPage: () => {},
    onRequestRemoveAddedPage: () => {},
  });
  return { sections, values };
}

describe('Book Pages options definition contracts', () => {
  it('passes structure and ContractBounds.page_artwork invariants across every target kind', () => {
    const targets: PageDesignTarget[] = [
      { kind: 'title_page' },
      { kind: 'divider_page', nodeId: 1, title: 'Part I' },
      { kind: 'end_page' },
      { kind: 'added_page', id: 'dedication-1' },
    ];
    for (const target of targets) {
      const { sections, values } = makeSections(target, true);
      expect(verifyOptionsStructure(sections, values)).toEqual([]);
      expect(verifyOptionsHelp(sections, values, [
        'addedKind', 'addedPosition', 'addedListInContents',
      ])).toEqual([]);
      const boundsCheck = verifyOptionsBounds(sections, SAMPLE_BOUNDS.page_artwork);
      expect(boundsCheck.violations).toEqual([]);
      expect(boundsCheck.boundKeys).toEqual(['zoom', 'offset_x', 'offset_y']);
    }
  });

  it('uses the book title as fallback text for an untitled Half-Title page without showing an empty-page note', () => {
    const halfTitle: AddedPage = {
      ...SAMPLE_ADDED_PAGE,
      id: 'half-title-1',
      kind: 'half_title',
      name: 'Half-title',
      text: null,
    };
    const sections = buildBookPagesSections({
      activeTarget: { kind: 'added_page', id: halfTitle.id },
      activeAddedPage: halfTitle,
      volumeSettings: SAMPLE_SETTINGS,
      bookPages: [],
      addedPages: [halfTitle],
      images: [],
      savedPageAssets: [],
      bounds: SAMPLE_BOUNDS,
      textDrafts: {
        title: 'The Canterville Ghost',
        subtitle: '',
        author: 'Oscar Wilde',
        dividerTitle: 'Part I',
        endTitle: '',
        endSubtitle: '',
        addedName: 'Half-title',
        addedText: '',
        addedSource: '',
      },
      textError: null,
      onRegisterInput: () => {},
      currentAssetId: null,
      currentFraming: { ...DEFAULT_PAGE_FRAMING },
      artworkDiagnostic: null,
      frameBoundHit: null,
      canPanX: true,
      canPanY: true,
      uploading: false,
      t,
      onTextChange: () => {},
      onCommitText: async () => true,
      onAssignArtwork: () => {},
      onTriggerUpload: () => {},
      onChangeFramingImmediate: () => {},
      onChangeFramingDebounced: () => {},
      onResetFraming: () => {},
      onUpdateAddedPage: () => {},
      onMoveAddedPage: () => {},
      onRequestRemoveAddedPage: () => {},
    });
    const textSec = sections.find((s) => s.id === 'text')!;
    const afterEl = textSec.after?.({} as BookPagesFormValues) as { props?: { children?: string } } | null;
    expect(afterEl?.props?.children).toBe('\u00a0');
    const addedTextField = textSec.items.find((f) => 'id' in f && f.id === 'addedText');
    expect(addedTextField && 'render' in addedTextField).toBe(true);
    if (addedTextField && 'render' in addedTextField && addedTextField.render) {
      const rendered = addedTextField.render({
        values: {} as BookPagesFormValues,
        disabled: false,
        onChange: () => {},
        linkAttrs: () => ({}),
      }) as { props?: { placeholder?: string } };
      expect(rendered.props?.placeholder).toBe('The Canterville Ghost');
    }
  });
});
