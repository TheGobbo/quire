import type { ChapterView, PageNumberPosition, SewingMarksMode } from '@/client/types';

/**
 * Facts about the bundled tutorial book (`TUTORIAL_BOOK_URL`) that the tutorial copy and checks
 * rely on. The real-core test (`steps.test.ts`) asserts every `expected` value against the engine,
 * so a change to the sample or the engine fails that test instead of the tutorial.
 */
export interface SampleManifest {
  /** Literal planted in the first paragraph of Chapter I; the `edit` step asks the learner to delete it. */
  markerText: string;
  markerParagraph: string;
  targets: {
    /** Block index, in the first chapter, of the paragraph that holds `markerText`. */
    markerBlock: number;
  };
  expected: {
    /** Page numbers value the `typeset` step sets (the core default is `bottom_center`). */
    pageNumberPosition: PageNumberPosition;
    /** Short trailing pages after the first compile; Tighten spacing in the `endings` step resolves all of them. */
    shortTrailing: number;
    /** The facing pair the `inspect` step shows: the sample opens with the guard off, so these hold after every earlier step. Other isolated lines can come before it. */
    widowPage: number;
    orphanPage: number;
    /** Sewing station marks mode the `impose` step sets (the core default is `none`). */
    sewingMode: SewingMarksMode;
    /** 1-based sheet whose back holds signature 1's centre fold, where the sewing marks print. */
    centerfoldSheet: number;
    totalPages: number;
    totalSheets: number;
    blankPages: number;
    /** Borderline-DPI illustrations, the only notes the `export` step's preflight lists. */
    imageWarnings: number;
  };
}

export const SAMPLE_MANIFEST: SampleManifest = {
  markerText: 'PIZZA',
  markerParagraph: 'When Mr. Hiram B. Otis, PIZZA the American Minister, bought Canterville Chase, every one told him he was doing a very foolish thing, as there was no doubt at all that the place was haunted. Indeed, Lord Canterville himself, who was a man of the most punctilious honour, had felt it his duty to mention the fact to Mr. Otis when they came to discuss terms.',
  targets: { markerBlock: 0 },
  expected: {
    pageNumberPosition: 'bottom_outer',
    shortTrailing: 2,
    widowPage: 26,
    orphanPage: 27,
    sewingMode: 'signature_center',
    centerfoldSheet: 4,
    totalPages: 32,
    totalSheets: 8,
    blankPages: 0,
    imageWarnings: 4,
  },
};

// Older shelf copies keep the original manuscript. Recognize only the exact planted
// paragraph so an ordinary sentence containing these words never becomes an exercise.
const legacyMarker = 'REMOVE ME';
const previousSample: SampleManifest = {
  ...SAMPLE_MANIFEST,
  markerText: legacyMarker,
  markerParagraph: SAMPLE_MANIFEST.markerParagraph.replace(SAMPLE_MANIFEST.markerText, legacyMarker),
};

function edition(text?: string): SampleManifest | null {
  if (text === previousSample.markerParagraph) return previousSample;
  return text === SAMPLE_MANIFEST.markerParagraph ? SAMPLE_MANIFEST : null;
}

export function sampleFor(chapter: ChapterView | null, draft?: string): SampleManifest | null {
  const first = chapter?.blocks.find((block) => block.index === SAMPLE_MANIFEST.targets.markerBlock);
  return edition(first?.text) ?? edition(draft);
}
