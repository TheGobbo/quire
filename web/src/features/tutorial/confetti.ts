/**
 * Zero-dependency Canvas 2D confetti burst inspired by `canvas-confetti` physics.
 * Uses frame-rate-independent paper-ribbon wobble and tilt math so the burst feels crisp
 * across 60/120 Hz displays and finishes reliably within a ceiling of a few seconds.
 */

export type ConfettiShape = 'ribbon' | 'circle';

export interface ConfettiParticle {
  x: number;
  y: number;
  velocity: number;
  angle2D: number;
  decay: number;
  gravity: number;
  drift: number;
  wobble: number;
  wobbleSpeed: number;
  wobbleX: number;
  wobbleY: number;
  tiltAngle: number;
  tiltSpeed: number;
  tiltSin: number;
  tiltCos: number;
  size: number;
  scalar: number;
  ovalScalar: number;
  shape: ConfettiShape;
  color: string;
  tick: number;
  totalTicks: number;
  alpha: number;
}

export interface CannonOrigin {
  originX: number;
  originY: number;
  /** Launch center angle in degrees (90 = straight up, 0 = right, 180 = left). */
  angle: number;
  velocityScale: number;
}

export interface ConfettiBurstOptions {
  viewportWidth: number;
  viewportHeight: number;
  colors: readonly string[];
  /** Hard wall-clock ceiling so throttled tabs never leave the overlay mounted. */
  maxDurationMs?: number;
  /** Bursts fired `CONFETTI_VOLLEY_GAP_MS` apart from the same cannons. Default 1. */
  volleys?: number;
  onComplete?: () => void;
}

const FRAME_MS = 1000 / 60;
const MAX_STEP_MS = 100;
export const DEFAULT_CONFETTI_MAX_DURATION_MS = 2_850;
export const CONFETTI_VOLLEY_GAP_MS = 450;

/** The wall-clock ceiling of a run of `volleys` bursts: each later volley starts one gap later. */
export function confettiCeilingMs(volleys = 1): number {
  return DEFAULT_CONFETTI_MAX_DURATION_MS + (Math.max(1, volleys) - 1) * CONFETTI_VOLLEY_GAP_MS;
}

const LIGHT_TOKENS = [
  '--q-accent',
  '--q-ok',
  '--q-warn',
  '--q-accent-fill',
  '--q-paper-shade-deep',
] as const;

const DARK_TOKENS = [
  '--q-accent',
  '--q-ok',
  '--q-accent-fill',
  '--q-warn',
  '--q-page-edge',
] as const;

interface WaveSpec {
  count: number;
  spread: number;
  startVelocity: number;
  decay: number;
  gravity: number;
  scalar: number;
  ticks: number;
  circleRatio: number;
}

/** Layered fan waves per lower-side cannon (54 particles per side, 108 total). */
const CANNON_WAVES: readonly WaveSpec[] = [
  { count: 20, spread: 34, startVelocity: 46, decay: 0.916, gravity: 0.86, scalar: 0.98, ticks: 150, circleRatio: 0.15 },
  { count: 20, spread: 56, startVelocity: 35, decay: 0.922, gravity: 0.82, scalar: 1.06, ticks: 144, circleRatio: 0.25 },
  { count: 14, spread: 80, startVelocity: 25, decay: 0.93, gravity: 0.78, scalar: 0.88, ticks: 136, circleRatio: 0.36 },
];

export function prefersReducedMotion(): boolean {
  return (
    typeof window !== 'undefined' &&
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

/**
 * Computes symmetric lower-left and lower-right inward cannon origins so the celebration burst
 * always frames the workspace cleanly wherever the guide sits.
 */
export function computeSideCannons(
  viewportWidth: number,
  viewportHeight: number,
): readonly [CannonOrigin, CannonOrigin] {
  const safeW = Math.max(1, viewportWidth);
  const safeH = Math.max(1, viewportHeight);
  const insetX = Math.round(safeW * 0.02);
  const originY = Math.round(safeH * 0.82);
  const velocityScale = Math.min(
    1.22,
    Math.max(0.76, Math.hypot(safeW, safeH) / Math.hypot(1366, 768)),
  );
  return [
    { originX: insetX, originY, angle: 58, velocityScale },
    { originX: safeW - insetX, originY, angle: 122, velocityScale },
  ];
}

/**
 * Resolves the active Studio theme's confetti palette via CSS custom properties, including
 * bookcloth accent presets, OKLCH custom accents, and Local Native `theme.css` overrides. Returns
 * no colours when fewer than three tokens resolve; the burst then does not run.
 */
export function resolveConfettiColors(
  probeEl?: HTMLElement | null,
  rootEl?: HTMLElement | null,
): string[] {
  const root = rootEl ?? (typeof document !== 'undefined' ? document.documentElement : null);
  if (!root || typeof window === 'undefined' || typeof window.getComputedStyle !== 'function') {
    return [];
  }

  const isDark = root.dataset.theme === 'dark';
  const tokens = isDark ? DARK_TOKENS : LIGHT_TOKENS;
  const target = probeEl ?? root;
  const previousColor = probeEl ? probeEl.style.color : '';
  const resolved: string[] = [];

  try {
    const rootStyle = window.getComputedStyle(root);
    for (const token of tokens) {
      let value = rootStyle.getPropertyValue(token).trim();
      // Canvas 2D fillStyle cannot expand `var(...)` or relative CSS color syntax on older engines;
      // resolving through a live element's computed `color` turns every token into a concrete color.
      if (probeEl && value) {
        probeEl.style.color = `var(${token})`;
        const computed = window.getComputedStyle(target).color.trim();
        if (computed) value = computed;
      }
      if (value && !value.includes('var(')) {
        resolved.push(value);
      }
    }
  } finally {
    if (probeEl) {
      probeEl.style.color = previousColor;
    }
  }

  return resolved.length >= 3 ? resolved : [];
}

export function createConfettiParticles(
  options: Pick<ConfettiBurstOptions, 'viewportWidth' | 'viewportHeight' | 'colors'>,
  rng: () => number = Math.random,
): ConfettiParticle[] {
  const palette = options.colors;
  if (palette.length === 0) return [];
  const cannons = computeSideCannons(options.viewportWidth, options.viewportHeight);
  const particles: ConfettiParticle[] = [];

  let colorIdx = 0;
  for (const cannon of cannons) {
    const radAngle = cannon.angle * (Math.PI / 180);
    for (const wave of CANNON_WAVES) {
      const radSpread = wave.spread * (Math.PI / 180);
      const startVelocity = wave.startVelocity * cannon.velocityScale;

      for (let i = 0; i < wave.count; i += 1) {
        const wobble = rng() * 10;
        const tiltAngle = rng() * Math.PI * 2;
        const scalar = wave.scalar * (0.85 + rng() * 0.3);
        const angle2D = -radAngle + (0.5 * radSpread - rng() * radSpread);
        const velocity = startVelocity * (0.62 + rng() * 0.68);
        const color = palette[colorIdx % palette.length];
        colorIdx += 1;

        particles.push({
          x: cannon.originX,
          y: cannon.originY,
          velocity,
          angle2D,
          decay: wave.decay,
          gravity: wave.gravity * (0.85 + rng() * 0.3),
          drift: (rng() - 0.5) * 0.35,
          wobble,
          wobbleSpeed: Math.min(0.11, rng() * 0.08 + 0.05),
          wobbleX: cannon.originX + 10 * scalar * Math.cos(wobble),
          wobbleY: cannon.originY + 10 * scalar * Math.sin(wobble),
          tiltAngle,
          tiltSpeed: 0.08 + rng() * 0.06,
          tiltSin: Math.sin(tiltAngle),
          tiltCos: Math.cos(tiltAngle),
          size: 2.2 + rng() * 1.4,
          scalar,
          ovalScalar: 0.58,
          shape: rng() < wave.circleRatio ? 'circle' : 'ribbon',
          color,
          tick: 0,
          totalTicks: wave.ticks * (0.85 + rng() * 0.15),
          alpha: 1,
        });
      }
    }
  }

  return particles;
}

/**
 * Advances every particle in place by `dtMs` milliseconds and prunes expired or off-screen ones.
 * Returns `true` while at least one particle remains alive.
 */
export function stepConfettiParticles(
  particles: ConfettiParticle[],
  dtMs: number,
  viewportHeight: number,
): boolean {
  const clampedMs = Math.min(Math.max(dtMs, 0), MAX_STEP_MS);
  const step = clampedMs / FRAME_MS;
  const cullBottom = viewportHeight + 48;

  let write = 0;
  for (let i = 0; i < particles.length; i += 1) {
    const p = particles[i];
    p.x += Math.cos(p.angle2D) * p.velocity * step + p.drift * step;
    p.y += Math.sin(p.angle2D) * p.velocity * step + p.gravity * step;
    p.velocity *= p.decay ** step;
    p.wobble += p.wobbleSpeed * step;
    p.tiltAngle += p.tiltSpeed * step;
    p.tick += step;

    p.wobbleX = p.x + 10 * p.scalar * Math.cos(p.wobble);
    p.wobbleY = p.y + 10 * p.scalar * Math.sin(p.wobble);
    p.tiltSin = Math.sin(p.tiltAngle);
    p.tiltCos = Math.cos(p.tiltAngle);

    const progress = p.tick / p.totalTicks;
    p.alpha = progress <= 0.42 ? 1 : Math.max(0, 1 - (progress - 0.42) / 0.58);

    if (p.tick < p.totalTicks && p.alpha > 0.004 && p.y <= cullBottom) {
      particles[write] = p;
      write += 1;
    }
  }
  particles.length = write;
  return write > 0;
}

function drawConfettiParticle(ctx: CanvasRenderingContext2D, p: ConfettiParticle): void {
  const x1 = p.x + p.size * p.tiltCos;
  const y1 = p.y + p.size * p.tiltSin;
  const x2 = p.wobbleX + p.size * p.tiltCos;
  const y2 = p.wobbleY + p.size * p.tiltSin;

  ctx.globalAlpha = p.alpha;
  ctx.fillStyle = p.color;
  ctx.beginPath();

  if (p.shape === 'circle') {
    const rx = Math.max(0.5, Math.abs(x2 - x1) * p.ovalScalar);
    const ry = Math.max(0.5, Math.abs(y2 - y1) * p.ovalScalar);
    ctx.ellipse(p.x, p.y, rx, ry, (Math.PI / 10) * p.wobble, 0, Math.PI * 2);
  } else {
    ctx.moveTo(p.x, p.y);
    ctx.lineTo(p.wobbleX, y1);
    ctx.lineTo(x2, y2);
    ctx.lineTo(x1, p.wobbleY);
    ctx.closePath();
  }

  ctx.fill();
}

/**
 * Runs `volleys` confetti bursts on `canvas` in one animation loop and returns a `cancel` function
 * that stops the loop, detaches listeners, and clears the canvas cleanly.
 */
export function runConfettiCanvas(
  canvas: HTMLCanvasElement,
  options: Omit<ConfettiBurstOptions, 'viewportWidth' | 'viewportHeight' | 'colors'> & {
    colors?: readonly string[];
  } = {},
): () => void {
  const volleys = Math.max(1, options.volleys ?? 1);
  const maxDurationMs = options.maxDurationMs ?? confettiCeilingMs(volleys);
  const finishNow = () => {
    options.onComplete?.();
  };

  if (prefersReducedMotion()) {
    finishNow();
    return () => {};
  }

  const ctx = canvas.getContext('2d');
  if (!ctx) {
    finishNow();
    return () => {};
  }

  let viewportWidth = Math.max(1, window.innerWidth);
  let viewportHeight = Math.max(1, window.innerHeight);

  const syncCanvasSize = () => {
    viewportWidth = Math.max(1, window.innerWidth);
    viewportHeight = Math.max(1, window.innerHeight);
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    canvas.width = Math.round(viewportWidth * dpr);
    canvas.height = Math.round(viewportHeight * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  };
  const colors = options.colors ?? resolveConfettiColors(canvas);
  // Theme tokens that do not resolve leave no palette: skip the burst rather than invent colours.
  if (colors.length === 0) {
    finishNow();
    return () => {};
  }
  syncCanvasSize();

  const particles: ConfettiParticle[] = [];
  let fired = 0;

  let rafId = 0;
  let stopped = false;
  let startTime: number | null = null;
  let lastTime: number | null = null;

  const mediaQuery =
    typeof window.matchMedia === 'function'
      ? window.matchMedia('(prefers-reduced-motion: reduce)')
      : null;

  const cleanup = () => {
    if (stopped) return;
    stopped = true;
    if (rafId !== 0) {
      window.cancelAnimationFrame(rafId);
      rafId = 0;
    }
    window.removeEventListener('resize', syncCanvasSize);
    mediaQuery?.removeEventListener?.('change', onMotionChange);
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, canvas.width, canvas.height);
  };

  const onMotionChange = (e: MediaQueryListEvent) => {
    if (e.matches) {
      cleanup();
      finishNow();
    }
  };

  window.addEventListener('resize', syncCanvasSize);
  mediaQuery?.addEventListener?.('change', onMotionChange);

  const frame = (now: number) => {
    if (stopped) return;
    if (startTime === null) startTime = now;
    const dtMs = lastTime === null ? FRAME_MS : Math.max(0, now - lastTime);
    lastTime = now;

    ctx.clearRect(0, 0, viewportWidth, viewportHeight);
    const elapsed = now - startTime;
    while (fired < volleys && elapsed >= fired * CONFETTI_VOLLEY_GAP_MS) {
      particles.push(...createConfettiParticles({ viewportWidth, viewportHeight, colors }));
      fired += 1;
    }
    const flying = stepConfettiParticles(particles, dtMs, viewportHeight);
    const alive = elapsed < maxDurationMs && (flying || fired < volleys);

    if (alive) {
      ctx.save();
      for (let i = 0; i < particles.length; i += 1) {
        drawConfettiParticle(ctx, particles[i]);
      }
      ctx.restore();
      rafId = window.requestAnimationFrame(frame);
    } else {
      cleanup();
      finishNow();
    }
  };

  rafId = window.requestAnimationFrame(frame);
  return cleanup;
}
