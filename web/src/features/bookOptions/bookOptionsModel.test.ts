import { describe, expect, it } from 'vitest';
import { TEST_CONTRACT_BOUNDS } from '@/state/store/testFixtures';
import {
  BOOK_OPTIONS_ENUM_DEFAULTS,
  BOOK_PREVIEW_LINKS,
  buildBookOptionsResetPatch,
  linkForBookOptionsSelector,
  viewForBookLink,
} from './bookOptionsModel';

describe('bookOptionsModel', () => {
  it('resets chapter heading font and ornament hooks from ContractBounds and enum defaults', () => {
    const patch = buildBookOptionsResetPatch(TEST_CONTRACT_BOUNDS.layout, false);
    expect(patch.chapter_heading_font).toBeNull();
    expect(patch.code_font_family).toBeNull();
    expect(patch.chapter_heading_ornament_asset).toBeNull();
    expect(patch.chapter_heading_ornament_position).toBe(
      BOOK_OPTIONS_ENUM_DEFAULTS.chapter_heading_ornament_position,
    );
    expect(patch.chapter_heading_ornament_height_mm).toBe(
      TEST_CONTRACT_BOUNDS.layout.chapter_heading_ornament_height_mm.default,
    );
  });

  it('routes chapter heading font and ornament links and selectors to the Chapter preview view', () => {
    expect(BOOK_PREVIEW_LINKS).toContain('chapterHeadingOrnament');
    expect(viewForBookLink('chapterHeadingOrnament', 'body', false)).toBe('chapter');
    expect(linkForBookOptionsSelector('[data-testid="select-heading-font"]')).toBe(
      'chapterHeading',
    );
    expect(linkForBookOptionsSelector('[data-testid="select-heading-ornament"]')).toBe(
      'chapterHeadingOrnament',
    );
    expect(linkForBookOptionsSelector('[data-testid="select-heading-ornament-position"]')).toBe(
      'chapterHeadingOrnament',
    );
    expect(linkForBookOptionsSelector('[data-testid="input-heading-ornament-height"]')).toBe(
      'chapterHeadingOrnament',
    );
  });
});
