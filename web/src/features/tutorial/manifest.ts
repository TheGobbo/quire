import type { PageNumberPosition, SewingMarksMode } from '@/client/types';

/**
 * Facts about the bundled tutorial book (`TUTORIAL_BOOK_URL`) that the tutorial copy and checks
 * rely on. The real-core test (`steps.test.ts`) asserts every `expected` value against the engine,
 * so a change to the sample or the engine fails that test instead of the tutorial.
 */
export interface SampleManifest {
  /** Literal planted in the first paragraph of Chapter I; step 2 asks the learner to delete it. */
  markerText: string;
  targets: {
    /** Block index, in the first chapter, of the paragraph that holds `markerText`. */
    markerBlock: number;
  };
  expected: {
    /** Page numbers value step 3 sets (the core default is `bottom_center`). */
    pageNumberPosition: PageNumberPosition;
    /** Short trailing pages after the first compile; Tighten spacing in step 4 resolves all of them. */
    shortTrailing: number;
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
  markerText: 'REMOVE ME',
  targets: { markerBlock: 0 },
  expected: {
    pageNumberPosition: 'bottom_outer',
    shortTrailing: 2,
    sewingMode: 'signature_center',
    centerfoldSheet: 4,
    totalPages: 32,
    totalSheets: 8,
    blankPages: 0,
    imageWarnings: 4,
  },
};
