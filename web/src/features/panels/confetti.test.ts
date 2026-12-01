import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  computeBurstAim,
  createConfettiParticles,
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

describe('computeBurstAim', () => {
  it('aims straight up from center and tilts inward from horizontal edges', () => {
    const center = computeBurstAim(683, 600, 1366, 768);
    expect(center.angle).toBeCloseTo(90, 5);
    expect(center.velocityScale).toBe(1);

    const right = computeBurstAim(1300, 600, 1366, 768);
    expect(right.angle).toBeGreaterThan(100);
    expect(right.angle).toBeLessThan(125);

    const left = computeBurstAim(66, 600, 1366, 768);
    expect(left.angle).toBeLessThan(80);
    expect(left.angle).toBeGreaterThan(55);

    const upperRight = computeBurstAim(1260, 220, 1366, 768);
    expect(upperRight.angle).toBeGreaterThan(115);
    expect(upperRight.velocityScale).toBeLessThan(1);
  });

  it('cascades downward into the viewport when launched near the top edge', () => {
    const topBanner = computeBurstAim(900, 32, 1024, 768);
    expect(topBanner.angle).toBeGreaterThan(235);
    expect(topBanner.angle).toBeLessThan(305);
    expect(topBanner.velocityScale).toBeLessThan(1);
    expect(topBanner.spreadScale).toBeGreaterThan(1);
  });
});

describe('confetti physics invariants', () => {
  it('creates ribbon and circle particles from the supplied palette without NaNs', () => {
    const palette = ['#b5832a', '#83291d', '#1e593e'];
    const particles = createConfettiParticles(
      {
        originX: 800,
        originY: 600,
        viewportWidth: 1366,
        viewportHeight: 768,
        colors: palette,
      },
      makeRng(7),
    );
    expect(particles.length).toBeGreaterThan(50);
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
    'finishes every particle cleanly within 2.1s at %.2fms per frame',
    (dtMs) => {
      const particles = createConfettiParticles(
        {
          originX: 600,
          originY: 500,
          viewportWidth: 1200,
          viewportHeight: 800,
          colors: ['#b5832a', '#83291d'],
        },
        makeRng(19),
      );
      let elapsed = 0;
      let alive = true;
      while (alive && elapsed < 2_500) {
        alive = stepConfettiParticles(particles, dtMs, 800);
        elapsed += dtMs;
      }
      expect(alive).toBe(false);
      expect(particles).toHaveLength(0);
      expect(elapsed).toBeLessThan(2_100);
    },
  );

  it('prunes particles that fall below the viewport immediately', () => {
    const particles = createConfettiParticles(
      {
        originX: 400,
        originY: 790,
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

  it('falls back to valid hex palettes when DOM styles are absent', () => {
    const light = resolveConfettiColors(null, { dataset: {} } as unknown as HTMLElement);
    const dark = resolveConfettiColors(null, { dataset: { theme: 'dark' } } as unknown as HTMLElement);
    expect(light.length).toBeGreaterThanOrEqual(3);
    expect(dark.length).toBeGreaterThanOrEqual(3);
    expect(light.every((c) => /^#[0-9a-f]{6}$/i.test(c))).toBe(true);
    expect(dark.every((c) => /^#[0-9a-f]{6}$/i.test(c))).toBe(true);
    expect(light).not.toEqual(dark);
  });

  it('reads resolved CSS custom properties from the document theme', () => {
    const tokenValues: Record<string, string> = {
      '--q-gilt': '#b5832a',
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
    expect(colors).toContain('#b5832a');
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
    const cancel = runConfettiCanvas(canvas, { originX: 400, originY: 400, onComplete });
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
      originX: 500,
      originY: 500,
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
    runConfettiCanvas(noCtx.canvas, { originX: 100, originY: 100, onComplete: onNoCtxDone });
    expect(onNoCtxDone).toHaveBeenCalledTimes(1);

    const { canvas } = makeFakeCanvas(true);
    const onComplete = vi.fn();
    runConfettiCanvas(canvas, {
      originX: 500,
      originY: 500,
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
});
