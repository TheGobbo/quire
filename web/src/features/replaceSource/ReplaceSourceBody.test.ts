import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { ReplaceManuscriptStageReport } from '@/client/types';
import { createTranslator, I18nProvider, type LocaleMessages } from '@/i18n';
import deMessages from '@/i18n/locales/de.json';
import esMessages from '@/i18n/locales/es.json';
import frMessages from '@/i18n/locales/fr.json';
import ptBrMessages from '@/i18n/locales/pt-BR.json';
import {
  buildApplyReplaceArgs,
  DEFAULT_REPLACE_STAGE_OPTIONS,
  hasStructuralLosses,
  localizeReplaceImportWarnings,
  ReplaceSourceBody,
  splitReplaceImportWarnings,
} from './ReplaceSourceBody';

const CATALOGS: Record<'en' | 'pt-BR' | 'es' | 'fr' | 'de', LocaleMessages | null> = {
  en: null,
  'pt-BR': ptBrMessages as LocaleMessages,
  es: esMessages as LocaleMessages,
  fr: frMessages as LocaleMessages,
  de: deMessages as LocaleMessages,
};

function makeEmptyReport(): ReplaceManuscriptStageReport {
  return {
    stage_id: 'replace-1',
    state_version: 1,
    source_digest: 'b'.repeat(64),
    options: { ...DEFAULT_REPLACE_STAGE_OPTIONS },
    before_chapters: 2,
    after_chapters: 2,
    matched_chapters: 1,
    matched_by_position_fallback: 0,
    added_chapters: [],
    added_chapters_omitted: 0,
    removed_chapters: [],
    removed_chapters_omitted: 0,
    splits_status: 'preserved',
    replaced_image_conflicts: [],
    replaced_image_conflicts_omitted: 0,
    lost_containers: [],
    lost_containers_omitted: 0,
    lost_user_renames_or_exclusions: [],
    lost_user_renames_or_exclusions_omitted: 0,
    chrome_assets: [],
    chrome_assets_omitted: 0,
    images_preserved_overrides: 0,
    images_dropped_overrides: 0,
    chapter_overrides_migrated: 0,
    chapter_overrides_dropped: 0,
    divider_overrides_migrated: 0,
    divider_overrides_dropped: 0,
    added_pages_preserved: 0,
    added_pages_dropped: [],
    added_pages_dropped_omitted: 0,
    keep_with_next_cleared: 0,
    review_rows: [],
    review_rows_omitted: 0,
    undo_available: true,
    undo_warning: null,
    import_warnings: [],
    structured_import_warnings: [],
  };
}

describe('ReplaceSourceBody helpers', () => {
  it('uses safe craft defaults and builds strict apply args without divergent policy flags', () => {
    expect(DEFAULT_REPLACE_STAGE_OPTIONS).toEqual({
      preserve_nudges: false,
      image_conflict_policy: 'preserve_quire_replaced',
      chrome_asset_policy: 'promote_to_custom',
      structure_policy: 'auto',
    });

    const args = buildApplyReplaceArgs({
      stage_id: 'replace-7',
      state_version: 12,
      source_digest: 'abcdef0123456789',
    });
    expect(args).toEqual({
      stage_id: 'replace-7',
      expected_state_version: 12,
      source_digest: 'abcdef0123456789',
    });
    expect(Object.keys(args).sort()).toEqual([
      'expected_state_version',
      'source_digest',
      'stage_id',
    ]);
  });

  it('detects structural losses cleanly across containers, renames/exclusions, and dropped added pages', () => {
    expect(
      hasStructuralLosses({
        lost_containers: [],
        lost_user_renames_or_exclusions: [],
        added_pages_dropped: [],
      }),
    ).toBe(false);
    expect(
      hasStructuralLosses({
        lost_containers: ['Part II'],
        lost_user_renames_or_exclusions: [],
        added_pages_dropped: [],
      }),
    ).toBe(true);
    expect(
      hasStructuralLosses({
        lost_containers: [],
        lost_user_renames_or_exclusions: ['Prologue'],
        added_pages_dropped: [],
      }),
    ).toBe(true);
    expect(
      hasStructuralLosses({
        lost_containers: [],
        lost_user_renames_or_exclusions: [],
        added_pages_dropped: ['Interlude Note'],
      }),
    ).toBe(true);
  });

  it('localizes structured import warnings across all 5 locales without leaking keys or em-dashes', () => {
    const report = {
      import_warnings: ['raw fallback'],
      structured_import_warnings: [
        {
          code: 'general' as const,
          message: 'raw links',
          informational: false,
          detail: { kind: 'markdown_links_stripped' as const, count: 2 },
        },
        {
          code: 'general' as const,
          message: 'raw budget',
          informational: false,
          detail: { kind: 'undo_budget_exceeded' as const },
        },
      ],
    };

    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      const i18n = createTranslator(locale, CATALOGS[locale]);
      const lines = localizeReplaceImportWarnings(report, i18n);
      expect(lines).toHaveLength(2);
      for (const line of lines) {
        expect(line).not.toContain('warn.');
        expect(line).not.toContain('—');
      }
    }
  });

  it('renders omitted conflict/chrome counts and stale-preview refresh notice across all 5 locales (W4F-10, W4F-14)', () => {
    const report: ReplaceManuscriptStageReport = {
      stage_id: 'replace-9',
      state_version: 4,
      source_digest: 'c'.repeat(64),
      options: { ...DEFAULT_REPLACE_STAGE_OPTIONS },
      before_chapters: 3,
      after_chapters: 4,
      matched_chapters: 3,
      matched_by_position_fallback: 0,
      added_chapters: ['Epilogue'],
      added_chapters_omitted: 0,
      removed_chapters: [],
      removed_chapters_omitted: 0,
      splits_status: 'preserved',
      replaced_image_conflicts: [
        {
          asset_id: 'img/p1.png',
          incoming_asset_id: 'img/p1.png',
          resolution: 'preserve_quire_replaced',
        },
      ],
      replaced_image_conflicts_omitted: 4,
      lost_containers: [],
      lost_containers_omitted: 0,
      lost_user_renames_or_exclusions: [],
      lost_user_renames_or_exclusions_omitted: 0,
      chrome_assets: [
        {
          original_asset_id: 'chrome/fleur.svg',
          target_asset_id: 'promoted/chrome/fleur.svg',
          action: 'promoted_to_custom',
        },
      ],
      chrome_assets_omitted: 2,
      images_preserved_overrides: 1,
      images_dropped_overrides: 0,
      chapter_overrides_migrated: 0,
      chapter_overrides_dropped: 0,
      divider_overrides_migrated: 0,
      divider_overrides_dropped: 0,
      added_pages_preserved: 0,
      added_pages_dropped: [],
      added_pages_dropped_omitted: 0,
      keep_with_next_cleared: 0,
      review_rows: [],
      review_rows_omitted: 0,
      undo_available: true,
      undo_warning: null,
      import_warnings: [],
      structured_import_warnings: [],
    };

    const html = renderToStaticMarkup(
      createElement(I18nProvider, {
        initialLocale: 'en',
        children: createElement(ReplaceSourceBody, {
          selectedFileName: 'v2.md',
          selectedFileBytes: 1200,
          textDraftCount: 0,
          options: DEFAULT_REPLACE_STAGE_OPTIONS,
          onOptionsChange: () => {},
          onSelectFile: () => {},
          report,
          staging: false,
          staleRefreshedNotice: true,
        }),
      }),
    );
    expect(html).toContain('data-testid="replace-preview-image-conflicts-omitted"');
    expect(html).toContain('+4 more');
    expect(html).toContain('data-testid="replace-preview-chrome-assets-omitted"');
    expect(html).toContain('+2 more');
    expect(html).toContain('data-testid="replace-source-stale-notice"');
    expect(html).not.toContain('replace-preview-review');

    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      const i18n = createTranslator(locale, CATALOGS[locale]);
      const notice = i18n.t('replaceSource.stalePreviewRefreshed');
      expect(notice).not.toContain('replaceSource.');
      expect(notice).not.toContain('—');
    }
  });

  it('renders review rows with decisions and omitted count across all 5 locales without leaking keys or em-dashes', () => {
    const report: ReplaceManuscriptStageReport = {
      ...makeEmptyReport(),
      matched_chapters: 2,
      matched_by_position_fallback: 1,
      review_rows: [
        {
          row_id: 'chapter:2->1',
          kind: 'chapter_override',
          old_label: 'Chapter Two',
          candidate_new_label: 'The Second Act',
          old_context: 'Second prose.',
          candidate_new_context: 'Rewritten opening lines.',
          evidence: 'positional_only',
          decision: 'keep',
        },
        {
          row_id: 'figure:img/a.png#3:1->1',
          kind: 'figure_caption_override',
          old_label: 'Figure 1',
          candidate_new_label: 'Figure 1',
          old_context: null,
          candidate_new_context: null,
          evidence: 'ambiguous_candidate',
          decision: 'drop',
        },
        {
          row_id: 'chapter:3->2',
          kind: 'chapter_override',
          old_label: 'The Harbor',
          candidate_new_label: 'The Harbor',
          old_context: 'The keeper walks the western shore.',
          candidate_new_context: 'A lantern maker counts gulls at dusk.',
          evidence: 'title_only',
          decision: 'drop',
        },
      ],
      review_rows_omitted: 3,
    };

    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      const messages = CATALOGS[locale];
      const html = renderToStaticMarkup(
        createElement(I18nProvider, {
          initialLocale: locale,
          initialMessages: messages,
          children: createElement(ReplaceSourceBody, {
            selectedFileName: 'v2.md',
            selectedFileBytes: 1200,
            textDraftCount: 0,
            options: DEFAULT_REPLACE_STAGE_OPTIONS,
            onOptionsChange: () => {},
            onSelectFile: () => {},
            report,
            staging: false,
          }),
        }),
      );
      const i18n = createTranslator(locale, messages);
      expect(html).toContain('data-testid="replace-preview-review"');
      expect(html).toContain('data-testid="replace-review-row-0"');
      expect(html).toContain('data-row-id="chapter:2-&gt;1"');
      expect(html).toContain('data-testid="replace-review-row-1"');
      expect(html).toContain('data-testid="replace-review-keep-0"');
      expect(html).toContain('data-testid="replace-review-drop-1"');
      expect(html).toContain('data-testid="replace-review-drop-2"');
      expect(html).toContain('Chapter Two → The Second Act');
      expect(html).toContain('data-testid="replace-preview-review-omitted"');
      expect(html).toContain('data-testid="replace-preview-positional"');
      expect(html).toContain(i18n.tp('replaceSource.reviewTitle', 6, { count: '6' }));
      for (const key of [
        'replaceSource.reviewHint',
        'replaceSource.reviewKind.chapter',
        'replaceSource.reviewKind.figure',
        'replaceSource.reviewEvidence.positional',
        'replaceSource.reviewEvidence.ambiguous',
        'replaceSource.reviewEvidence.titleOnly',
        'replaceSource.reviewDrop',
        'replaceSource.reviewKeep',
      ] as const) {
        const text = i18n.t(key);
        expect(html).toContain(text.replace(/'/g, '&#x27;'));
        if (messages) expect(messages[key], `${locale} ${key}`).toBe(text);
      }
      expect(html).not.toContain('replaceSource.');
      expect(html).not.toContain('—');
    }
  });

  it('shows the structure policy picker with Auto by default and the chosen policy otherwise', () => {
    const render = (structure_policy: typeof DEFAULT_REPLACE_STAGE_OPTIONS.structure_policy) =>
      renderToStaticMarkup(
        createElement(I18nProvider, {
          initialLocale: 'en',
          children: createElement(ReplaceSourceBody, {
            selectedFileName: null,
            selectedFileBytes: null,
            textDraftCount: 0,
            options: { ...DEFAULT_REPLACE_STAGE_OPTIONS, structure_policy },
            onOptionsChange: () => {},
            onSelectFile: () => {},
            report: null,
            staging: false,
          }),
        }),
      );
    const i18n = createTranslator('en', null);
    const auto = render(DEFAULT_REPLACE_STAGE_OPTIONS.structure_policy);
    expect(auto).toContain('data-testid="replace-opt-structure-policy"');
    expect(auto).toContain(i18n.t('import.structurePolicyLabel'));
    expect(auto).toContain(`data-q-tip="${i18n.t('import.structurePolicyTip')}"`);
    expect(auto).toContain(`>${i18n.t('import.structurePolicyAuto')}<`);
    expect(render('h2_chapters')).toContain(
      `>${i18n.t('import.structurePolicy.h2_chapters')}<`,
    );
  });

  it('separates informational import notes into a calm info card distinct from amber warnings', () => {
    const report: ReplaceManuscriptStageReport = {
      ...makeEmptyReport(),
      structured_import_warnings: [
        {
          code: 'general',
          message: 'raw info note',
          informational: true,
          detail: { kind: 'markdown_links_stripped', count: 1 },
        },
      ],
    };
    const i18n = createTranslator('en', null);
    expect(splitReplaceImportWarnings(report, i18n)).toEqual({
      warnings: [],
      notes: [expect.any(String)],
    });
    const html = renderToStaticMarkup(
      createElement(I18nProvider, {
        initialLocale: 'en',
        children: createElement(ReplaceSourceBody, {
          selectedFileName: 'v2.md',
          selectedFileBytes: 1200,
          textDraftCount: 0,
          options: DEFAULT_REPLACE_STAGE_OPTIONS,
          onOptionsChange: () => {},
          onSelectFile: () => {},
          report,
          staging: false,
        }),
      }),
    );
    expect(html).toContain('data-testid="replace-preview-import-notes"');
    expect(html).not.toContain('data-testid="replace-preview-import-warnings"');
  });
});

