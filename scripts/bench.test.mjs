import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import { compare, fastest, fastestLaunch, MAX_SLOWDOWN, MIN_DELTA, peakMemory } from './bench.mjs';

describe('bench comparison', () => {
  const slower = (before, value) => compare({ step: before }, { step: value })[0].slower;

  it('fails a timing that is past both the factor and the margin', () => {
    assert.equal(slower(1000, 1000 * MAX_SLOWDOWN + 1), true);
    assert.equal(slower(1000, 1000 * MAX_SLOWDOWN), false);
    assert.equal(slower(1000, 400), false);
  });

  it('ignores a large ratio on a step of a few milliseconds', () => {
    assert.equal(slower(5, 5 + MIN_DELTA), false);
    assert.equal(slower(5, 5 + MIN_DELTA + 1), true);
  });

  it('lists a metric the baseline does not know without failing it', () => {
    assert.deepEqual(compare({}, { fresh: 900 }), [
      { name: 'fresh', before: undefined, value: 900, slower: false },
    ]);
  });

  it('keeps the fastest sample of every metric', () => {
    const timing = { min_ms: 3, median_ms: 5, samples: 4 };
    assert.deepEqual(fastest({ core: { split: timing } }), { core: { split: 3 } });
  });

  it('keeps the fastest launch of every metric on its own', () => {
    const launches = [
      { boot: { min_ms: 9 }, switch: { min_ms: 2 } },
      { boot: { min_ms: 4 }, switch: { min_ms: 5 } },
    ];
    assert.deepEqual(fastestLaunch(launches), { boot: { min_ms: 4 }, switch: { min_ms: 2 } });
  });

  it('leaves out a step whose peak memory the platform does not report', () => {
    const core = { split: { peak_rss_mib: 120 }, save: { peak_rss_mib: null } };
    assert.deepEqual(peakMemory(core), { split: 120 });
  });
});
