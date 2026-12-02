import { describe, expect, it } from 'vitest';
import { formatCheckpointLabels } from './BookshelfDialog';

describe('formatCheckpointLabels', () => {
  it('keeps minute precision for distinct timestamps and adds seconds for same-minute checkpoints', () => {
    const labels = formatCheckpointLabels([
      '20261202-091502.quire',
      '20261202-091547.quire',
      '20261202-092211.quire',
    ]);
    expect(labels).toEqual([
      '2026-12-02 09:15:02',
      '2026-12-02 09:15:47',
      '2026-12-02 09:22',
    ]);
  });

  it('disambiguates tagged same-minute checkpoints and exact same-second collisions', () => {
    const labels = formatCheckpointLabels([
      '20261202-091502-proof.quire',
      '20261202-091547-proof.quire',
      '20261202-091547-proof.quire',
    ]);
    expect(labels).toEqual([
      'proof (2026-12-02 09:15:02)',
      'proof (2026-12-02 09:15:47) (#1)',
      'proof (2026-12-02 09:15:47) (#2)',
    ]);
  });
});
