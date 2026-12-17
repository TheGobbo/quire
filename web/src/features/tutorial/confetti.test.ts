import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  CONFETTI_VOLLEY_GAP_MS,
  computeSideCannons,
  confettiCeilingMs,
  createConfettiParticles,
  DEFAULT_CONFETTI_MAX_DURATION_MS,
  resolveConfettiColors,
  runConfettiCanvas,
  stepConfettiParticles,
} from './confetti';

function makeRng(seed = 42): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state * 1664525 + 1013904223) >>> 0;
    return state / 0x100000000;
  };
}

describe('computeSideCannons', () => {
  it('places symmetric lower-left and lower-right inward cannons that scale with viewport size', () => {
    const [left, right] = computeSideCannons(1366, 768);
    expect(left.originX).toBeLessThan(60);
    expect(right.originX).toBeGreaterThan(1306);
    expect(left.originX + right.originX).toBe(1366);
    expect(left.originY).toBe(right.originY);
    expect(left.originY).toBeGreaterThan(550);
    expect(left.angle).toBeLessThan(75);
    expect(right.angle).toBe(180 - left.angle);
    expect(left.velocityScale).toBeCloseTo(1, 2);

    const [smallLeft] = computeSideCannons(800, 600);
    const [largeLeft] = computeSideCannons(1920, 1080);
    expect(smallLeft.velocityScale).toBeLessThan(left.velocityScale);
    expect(largeLeft.velocityScale).toBeGreaterThan(left.velocityScale);
  });
});

describe('confetti physics invariants', () => {
  it('creates balanced left and right ribbon/circle particles from the supplied palette without NaNs', () => {
    const palette = ['#b5832a', '#83291d', '#1e593e'];
    const particles = createConfettiParticles(
      {
        viewportWidth: 1366,
        viewportHeight: 768,
        colors: palette,
      },
      makeRng(7),
    );
    expect(particles.length).toBeGreaterThanOrEqual(96);
    expect(particles.length).toBeLessThanOrEqual(130);
    const leftSide = particles.filter((p) => p.x < 683).length;
    const rightSide = particles.filter((p) => p.x > 683).length;
    expect(leftSide).toBe(rightSide);
    expect(particles.some((p) => p.shape === 'ribbon')).toBe(true);
    expect(particles.some((p) => p.shape === 'circle')).toBe(true);
    expect(particles.every((p) => palette.includes(p.color))).toBe(true);

    const alive = stepConfettiParticles(particles, 16.67, 768);
    expect(alive).toBe(true);
    for (const p of particles) {
      expect(Number.isFinite(p.x)).toBe(true);
      expect(Number.isFinite(p.y)).toBe(true);
      expect(p.alpha).toBeGreaterThanOrEqual(0);
      expect(p.alpha).toBeLessThanOrEqual(1);
    }
  });

  it.each([1000 / 120, 1000 / 60, 1000 / 30])(
    'finishes every particle cleanly between 1.9s and 2.7s at %.2fms per frame',
    (dtMs) => {
      const particles = createConfettiParticles(
        {
          viewportWidth: 1200,
          viewportHeight: 800,
          colors: ['#b5832a', '#83291d'],
        },
        makeRng(19),
      );
      let elapsed = 0;
      let alive = true;
      while (alive && elapsed < 3_000) {
        alive = stepConfettiParticles(particles, dtMs, 800);
        elapsed += dtMs;
      }
      expect(alive).toBe(false);
      expect(particles).toHaveLength(0);
      expect(elapsed).toBeGreaterThan(1_900);
      expect(elapsed).toBeLessThan(2_700);
    },
  );

  it('prunes particles that fall below the viewport immediately', () => {
    const particles = createConfettiParticles(
      {
        viewportWidth: 800,
        viewportHeight: 800,
        colors: ['#b5832a'],
      },
      makeRng(3),
    );
    for (const p of particles) {
      p.y = 900;
      p.velocity = 0;
    }
    expect(stepConfettiParticles(particles, 16.67, 800)).toBe(false);
    expect(particles).toHaveLength(0);
  });
});

describe('resolveConfettiColors', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('returns no colours, never invented literals, when the theme tokens do not resolve', () => {
    expect(resolveConfettiColors(null, { dataset: {} } as unknown as HTMLElement)).toEqual([]);
    expect(resolveConfettiColors(null, { dataset: { theme: 'dark' } } as unknown as HTMLElement)).toEqual([]);
    expect(createConfettiParticles({ viewportWidth: 1000, viewportHeight: 700, colors: [] })).toEqual([]);
  });

  it('reads resolved CSS custom properties from the document theme', () => {
    const tokenValues: Record<string, string> = {
      '--q-accent': '#284d7a',
      '--q-ok': '#1e593e',
      '--q-warn': '#7a4405',
      '--q-accent-fill': '#284d7a',
      '--q-paper-shade-deep': '#a08c70',
    };
    const root = { dataset: { theme: 'light' } } as unknown as HTMLElement;
    const probe = { style: { color: '' } } as unknown as HTMLElement;
    vi.stubGlobal('window', {
      getComputedStyle: (el: unknown) => {
        if (el === root) {
          return {
            getPropertyValue: (name: string) => tokenValues[name] ?? '',
          };
        }
        const match = /^var\((--[^)]+)\)$/.exec(probe.style.color);
        return { color: match ? (tokenValues[match[1]] ?? '') : '' };
      },
    });
    const colors = resolveConfettiColors(probe, root);
    expect(colors).toContain('#284d7a');
    expect(colors).toContain('#7a4405');
    expect(probe.style.color).toBe('');
  });
});

describe('runConfettiCanvas', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  function makeFakeCanvas(withCtx = true) {
    const ctx = {
      setTransform: vi.fn(),
      clearRect: vi.fn(),
      save: vi.fn(),
      restore: vi.fn(),
      beginPath: vi.fn(),
      moveTo: vi.fn(),
      lineTo: vi.fn(),
      closePath: vi.fn(),
      ellipse: vi.fn(),
      fill: vi.fn(),
      globalAlpha: 1,
      fillStyle: '',
    };
    const canvas = {
      width: 0,
      height: 0,
      style: { color: '' },
      getContext: vi.fn(() => (withCtx ? ctx : null)),
    } as unknown as HTMLCanvasElement;
    return { canvas, ctx };
  }

  it('skips scheduling frames when prefers-reduced-motion is enabled', () => {
    const raf = vi.fn();
    vi.stubGlobal('window', {
      innerWidth: 1200,
      innerHeight: 800,
      devicePixelRatio: 2,
      matchMedia: vi.fn(() => ({ matches: true })),
      requestAnimationFrame: raf,
      cancelAnimationFrame: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    const { canvas } = makeFakeCanvas(true);
    const onComplete = vi.fn();
    const cancel = runConfettiCanvas(canvas, { onComplete });
    expect(raf).not.toHaveBeenCalled();
    expect(onComplete).toHaveBeenCalledTimes(1);
    cancel();
  });

  it('cancels the active animation frame, detaches listeners, and clears canvas on unmount', () => {
    const scheduled = new Map<number, FrameRequestCallback>();
    let nextId = 1;
    const cancelRaf = vi.fn((id: number) => scheduled.delete(id));
    const addListener = vi.fn();
    const removeListener = vi.fn();
    const mqAdd = vi.fn();
    const mqRemove = vi.fn();

    vi.stubGlobal('window', {
      innerWidth: 1000,
      innerHeight: 700,
      devicePixelRatio: 2,
      matchMedia: vi.fn(() => ({
        matches: false,
        addEventListener: mqAdd,
        removeEventListener: mqRemove,
      })),
      requestAnimationFrame: vi.fn((cb: FrameRequestCallback) => {
        const id = nextId++;
        scheduled.set(id, cb);
        return id;
      }),
      cancelAnimationFrame: cancelRaf,
      addEventListener: addListener,
      removeEventListener: removeListener,
    });

    const { canvas, ctx } = makeFakeCanvas(true);
    const onComplete = vi.fn();
    const cancel = runConfettiCanvas(canvas, {
      colors: ['#b5832a', '#83291d'],
      onComplete,
    });

    expect(canvas.width).toBe(2000);
    expect(canvas.height).toBe(1400);
    expect(scheduled.size).toBe(1);

    // Run one frame to confirm drawing works.
    const first = [...scheduled.values()][0];
    scheduled.clear();
    first(100);
    expect(ctx.fill).toHaveBeenCalled();
    expect(scheduled.size).toBe(1);

    // Cancel mid-flight: must cancel the queued frame, detach listeners, and never call onComplete.
    cancel();
    expect(cancelRaf).toHaveBeenCalledTimes(1);
    expect(removeListener).toHaveBeenCalledWith('resize', expect.any(Function));
    expect(mqRemove).toHaveBeenCalledWith('change', expect.any(Function));
    expect(ctx.clearRect).toHaveBeenCalled();
    expect(onComplete).not.toHaveBeenCalled();
  });

  it('completes cleanly when maxDurationMs is reached or 2D context is unavailable', () => {
    const callbacks: FrameRequestCallback[] = [];
    vi.stubGlobal('window', {
      innerWidth: 1000,
      innerHeight: 700,
      devicePixelRatio: 1,
      matchMedia: vi.fn(() => ({ matches: false })),
      requestAnimationFrame: vi.fn((cb: FrameRequestCallback) => {
        callbacks.push(cb);
        return callbacks.length;
      }),
      cancelAnimationFrame: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });

    const noCtx = makeFakeCanvas(false);
    const onNoCtxDone = vi.fn();
    runConfettiCanvas(noCtx.canvas, { onComplete: onNoCtxDone });
    expect(onNoCtxDone).toHaveBeenCalledTimes(1);

    // No palette: no frame is scheduled and the burst completes at once.
    const noPalette = makeFakeCanvas(true);
    const onNoPaletteDone = vi.fn();
    runConfettiCanvas(noPalette.canvas, { colors: [], onComplete: onNoPaletteDone });
    expect(onNoPaletteDone).toHaveBeenCalledTimes(1);
    expect(callbacks).toHaveLength(0);

    const { canvas } = makeFakeCanvas(true);
    const onComplete = vi.fn();
    runConfettiCanvas(canvas, {
      colors: ['#b5832a'],
      maxDurationMs: 500,
      onComplete,
    });
    expect(callbacks).toHaveLength(1);
    callbacks[0](1_000);
    expect(onComplete).not.toHaveBeenCalled();
    callbacks[1](1_600);
    expect(onComplete).toHaveBeenCalledTimes(1);
  });

  it('fires each later volley one gap after the last, in the same loop, and extends the ceiling by that gap', () => {
    const callbacks: FrameRequestCallback[] = [];
    vi.stubGlobal('window', {
      innerWidth: 1000,
      innerHeight: 700,
      devicePixelRatio: 1,
      matchMedia: vi.fn(() => ({ matches: false })),
      requestAnimationFrame: vi.fn((cb: FrameRequestCallback) => {
        callbacks.push(cb);
        return callbacks.length;
      }),
      cancelAnimationFrame: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    });
    expect(confettiCeilingMs(1)).toBe(DEFAULT_CONFETTI_MAX_DURATION_MS);
    expect(confettiCeilingMs(2)).toBe(DEFAULT_CONFETTI_MAX_DURATION_MS + CONFETTI_VOLLEY_GAP_MS);

    const { canvas, ctx } = makeFakeCanvas(true);
    runConfettiCanvas(canvas, { colors: ['#b5832a', '#83291d', '#284d7a'], volleys: 2 });
    callbacks[0](1_000);
    const oneVolley = ctx.fill.mock.calls.length;
    expect(oneVolley).toBeGreaterThan(0);
    ctx.fill.mockClear();
    callbacks[1](1_000 + CONFETTI_VOLLEY_GAP_MS - 1);
    expect(ctx.fill.mock.calls.length).toBeLessThanOrEqual(oneVolley);
    ctx.fill.mockClear();
    callbacks[2](1_000 + CONFETTI_VOLLEY_GAP_MS);
    expect(ctx.fill.mock.calls.length).toBeGreaterThan(oneVolley);
  });
});
