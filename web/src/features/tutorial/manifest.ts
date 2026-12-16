import type { PageNumberPosition, SewingMarksMode } from '@/client/types';

/**
 * Facts about the bundled tutorial book (`TUTORIAL_BOOK_URL`) that the tutorial copy and checks
 * rely on. The real-core test (`steps.test.ts`) asserts every `expected` value against the engine,
 * so a change to the sample or the engine fails that test instead of the tutorial.
 */
export interface SampleManifest {
  /** Literal planted in the first paragraph of Chapter I; step 2 asks the learner to delete it. */
  markerText: string;
  markerParagraph: string;
  markerChapterBlocks: number;
  targets: {
    /** Block index, in the first chapter, of the paragraph that holds `markerText`. */
    markerBlock: number;
  };
  expected: {
    /** Page numbers value step 3 sets (the core default is `bottom_center`). */
    pageNumberPosition: PageNumberPosition;
    /** Short trailing pages after the first compile; Tighten spacing in step 4 resolves all of them. */
    shortTrailing: number;
    /** After the paragraph edit and Smart Typography, with the guard temporarily off. */
    widowPage: number;
    orphanPage: number;
    /** Sewing station marks mode step 5 sets (the core default is `none`). */
    sewingMode: SewingMarksMode;
    /** 1-based sheet whose back holds signature 1's centre fold, where the sewing marks print. */
    centerfoldSheet: number;
    totalPages: number;
    totalSheets: number;
    blankPages: number;
    /** Borderline-DPI illustrations, the only notes the step 6 export preflight lists. */
    imageWarnings: number;
  };
}

export const SAMPLE_MANIFEST: SampleManifest = {
  markerText: 'PIZZA',
  markerParagraph: 'When Mr. Hiram B. Otis, PIZZA the American Minister, bought Canterville Chase, every one told him he was doing a very foolish thing, as there was no doubt at all that the place was haunted. Indeed, Lord Canterville himself, who was a man of the most punctilious honour, had felt it his duty to mention the fact to Mr. Otis when they came to discuss terms.',
  markerChapterBlocks: 20,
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
