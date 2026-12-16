import { describe, expect, it } from 'vitest';
import { createTranslator, type LocaleMessages, SUPPORTED_LOCALES } from '@/i18n';
import { deleteConfirmBody, formatCheckpointLabels } from './BookshelfDialog';

const catalogs = import.meta.glob<{ default: LocaleMessages }>('../../i18n/locales/*.json', {
  eager: true,
});

const UTC = { locale: 'en-GB', timeZone: 'UTC' };

describe('formatCheckpointLabels', () => {
  it('keeps minute precision for distinct timestamps and adds seconds for same-minute checkpoints', () => {
    const labels = formatCheckpointLabels(
      ['20261202-091502.quire', '20261202-091547.quire', '20261202-092211.quire'],
      UTC,
    );
    expect(labels).toEqual(['2 Dec 2026, 09:15:02', '2 Dec 2026, 09:15:47', '2 Dec 2026, 09:22']);
  });

  it('disambiguates tagged same-minute checkpoints and exact same-second collisions', () => {
    const labels = formatCheckpointLabels(
      [
        '20261202-091502-proof.quire',
        '20261202-091547-proof.quire',
        '20261202-091547-proof.quire',
      ],
      UTC,
    );
    expect(labels).toEqual([
      'proof (2 Dec 2026, 09:15:02)',
      'proof (2 Dec 2026, 09:15:47) (#1)',
      'proof (2 Dec 2026, 09:15:47) (#2)',
    ]);
  });

  it('formats sequenced and legacy Unix-second checkpoint names cleanly', () => {
    const labels = formatCheckpointLabels(
      [
        'cp-1700000000-0002-draft-9.quire',
        'cp-1700000000-0001-auto.quire',
        'cp-1700000060-proof.quire',
        'cp-1700000120-0001-_auto.quire',
      ],
      UTC,
    );
    expect(labels).toEqual([
      'draft-9 (14 Nov 2023, 22:13)',
      '14 Nov 2023, 22:13',
      'proof (14 Nov 2023, 22:14)',
      'auto (14 Nov 2023, 22:15)',
    ]);
  });

  it('shows both name formats in the given time zone and locale, never as bare UTC', () => {
    const names = ['20261202-011502.quire', 'cp-1700000000-0001-auto.quire'];
    expect(formatCheckpointLabels(names, { locale: 'en-GB', timeZone: 'America/Sao_Paulo' })).toEqual([
      '1 Dec 2026, 22:15',
      '14 Nov 2023, 19:13',
    ]);
    expect(formatCheckpointLabels(names, { locale: 'de', timeZone: 'Asia/Tokyo' })).toEqual([
      '02.12.2026, 10:15',
      '15.11.2023, 07:13',
    ]);
  });

  it('keeps the raw name when it carries no readable time', () => {
    expect(
      formatCheckpointLabels(['manual-copy.quire', 'cp-99999999999999999999-0001-auto.quire'], UTC),
    ).toEqual(['manual-copy', 'cp-99999999999999999999-0001-auto']);
  });
});

describe('deleteConfirmBody', () => {
  it('covers every shipped locale', () => {
    expect(Object.keys(catalogs)).toHaveLength(SUPPORTED_LOCALES.length);
  });

  for (const [file, catalog] of Object.entries(catalogs)) {
    const locale = file.replace(/^.*\//, '').replace(/\.json$/, '');
    const { t } = createTranslator(locale, catalog.default);

    it(`names the book alone when it has no checkpoints, in ${locale}`, () => {
      const body = deleteConfirmBody(t, { title: 'Moby Dick', checkpoints: [] });
      expect(body).toContain('Moby Dick');
      expect(body).not.toMatch(/\d|\{/);
      expect(body).not.toBe(t('bookshelf.deleteConfirmBody', { title: 'Moby Dick', checkpoints: 0 }));
    });

    it(`counts the checkpoints when the book has some, in ${locale}`, () => {
      const body = deleteConfirmBody(t, {
        title: 'Moby Dick',
        checkpoints: ['20261202-091502.quire', '20261202-092211.quire'],
      });
      expect(body).toContain('Moby Dick');
      expect(body).toMatch(/\b2\b/);
      expect(body).not.toContain('{');
    });

    it(`describes Browser Storage removal without checkpoints or disk wording, in ${locale}`, () => {
      const checkpoints = ['20261202-091502.quire', '20261202-092211.quire'];
      const body = deleteConfirmBody(t, { title: 'Moby Dick', checkpoints }, false);
      expect(body).toContain('Moby Dick');
      expect(body).not.toMatch(/\{|\}/);
      expect(body).not.toMatch(/\b2\b/);
      expect(body).toBe(deleteConfirmBody(t, { title: 'Moby Dick', checkpoints: [] }, false));
      expect(body).not.toBe(deleteConfirmBody(t, { title: 'Moby Dick', checkpoints: [] }, true));
      expect(body).not.toBe(deleteConfirmBody(t, { title: 'Moby Dick', checkpoints }, true));
    });
  }
});
