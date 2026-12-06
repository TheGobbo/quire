export {
  BookPagesBody,
  type BookPagesBodyHandle,
  type BookPagesBodyProps,
  type BookPagesFooterState,
} from './BookPagesBody';
export { BookPagesDialog } from './BookPagesDialog';
export {
  BookPagesFooter,
  type BookPagesFooterProps,
  INITIAL_BOOK_PAGES_FOOTER_STATE,
  useBookPagesCloseGuard,
} from './BookPagesFooter';
export {
  ADDED_KIND_LABEL_KEYS,
  ADDED_KIND_TIP_KEYS,
  artworkAssignmentPatchForTarget,
  buildAddedPagePositionOptions,
  canMoveAddedPage,
  defaultPositionForTarget,
  generateAddedPageId,
  legalAnchorsInOrder,
  makeNewAddedPage,
  moveAddedPage,
  optionValueToPosition,
  pageArtworkMinZoom,
  positionToOptionValue,
  resolveDefaultBookPagesTarget,
} from './bookPagesModel';
