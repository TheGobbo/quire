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
} from './ReplaceSourceBody';

const CATALOGS: Record<'en' | 'pt-BR' | 'es' | 'fr' | 'de', LocaleMessages | null> = {
  en: null,
  'pt-BR': ptBrMessages as LocaleMessages,
  es: esMessages as LocaleMessages,
  fr: frMessages as LocaleMessages,
  de: deMessages as LocaleMessages,
};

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
          detail: { kind: 'markdown_links_stripped' as const, count: 2 },
        },
        {
          code: 'general' as const,
          message: 'raw budget',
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

    for (const locale of ['en', 'pt-BR', 'es', 'fr', 'de'] as const) {
      const i18n = createTranslator(locale, CATALOGS[locale]);
      const notice = i18n.t('replaceSource.stalePreviewRefreshed');
      expect(notice).not.toContain('replaceSource.');
      expect(notice).not.toContain('—');
    }
  });
});
