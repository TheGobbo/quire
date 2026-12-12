export { BookOptionsDialog } from './BookOptionsDialog';
export { buildBookOptionsSections, MATCH_BODY } from './bookOptions.options';
export {
  BOOK_OPTIONS_ENUM_DEFAULTS,
  BOOK_PREVIEW_LINKS,
  type BookOptionsFormValues,
  type BookPreviewLink,
  type BookPreviewTab,
  buildBookOptionsResetPatch,
  cutText,
  hasBookContainers,
  highestTocLevel,
  isBookOptionsAtDefaults,
  viewForBookLink,
} from './bookOptionsModel';
export {
  buildBookScaleSpecs,
  computeBookPreviewNotes,
  renderBookOptionsPreview,
  resolveBookOffView,
  resolveBookPreviewTexts,
} from './BookOptionsPreview';
