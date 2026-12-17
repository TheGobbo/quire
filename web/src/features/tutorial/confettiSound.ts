import { prefersReducedMotion } from './confetti';
import partyHornUrl from './party-horn.mp3';

/**
 * Bundled party-horn celebration sound played with the confetti when the tutorial reaches its
 * finish card.
 *
 * Loudness is bounded at two layers so high system volume never startles the user:
 * 1. The bundled mono MP3 is pre-mastered -10 dB below the source recording (-15.2 dBFS true
 *    peak, -27.9 LUFS mono / -24.9 LUFS dual-mono playback), which protects environments where
 *    `HTMLAudioElement.volume` is read-only (iOS Safari).
 * 2. Playback applies `CONFETTI_SOUND_GAIN` (~-3.7 dB further) via Web Audio `GainNode` (with
 *    `HTMLAudioElement.volume` fallback), landing around -19 dBFS peak / -28.6 LUFS integrated.
 */
export const CONFETTI_SOUND_URL = partyHornUrl;
// The owner turned the horn off. Set this to true to play it with the confetti again.
export const CONFETTI_SOUND_ON = false;
export const CONFETTI_SOUND_GAIN = 0.65;
/**
 * Seconds between scheduling the horn and its first sample. A source started at `currentTime`
 * loses its opening while the output stream catches up; this lead lets the whole attack play.
 */
export const CONFETTI_SOUND_LEAD_S = 0.05;
/**
 * Lead used when the context was not yet running at Finish: the output device has only just
 * opened, and many systems fade or drop its first fraction of a second.
 */
export const CONFETTI_SOUND_COLD_LEAD_S = 0.25;

type AudioWindow = Window & {
  AudioContext?: typeof AudioContext;
  webkitAudioContext?: typeof AudioContext;
};

let sharedContext: AudioContext | null = null;
let cachedBytesPromise: Promise<ArrayBuffer | null> | null = null;
let cachedBuffer: AudioBuffer | null = null;
let decodePromise: Promise<AudioBuffer | null> | null = null;
let stopActivePlayback: (() => void) | null = null;
let playbackToken = 0;
/** False once released: a resume that lands afterwards suspends the context again. */
let audioWanted = false;
let soundOn: boolean = CONFETTI_SOUND_ON;

/** Off, the horn fetches nothing, opens no audio output and needs no gesture listeners. */
export function confettiSoundOn(): boolean {
  return soundOn && typeof window !== 'undefined' && !prefersReducedMotion();
}

function suspendIfReleased(ctx: AudioContext): void {
  if (audioWanted || ctx.state !== 'running' || typeof ctx.suspend !== 'function') return;
  void Promise.resolve(ctx.suspend()).catch(() => {});
}

function getAudioContextCtor(): typeof AudioContext | null {
  if (typeof window === 'undefined') return null;
  const w = window as AudioWindow;
  return typeof w.AudioContext === 'function'
    ? w.AudioContext
    : typeof w.webkitAudioContext === 'function'
      ? w.webkitAudioContext
      : null;
}

function getSharedAudioContext(): AudioContext | null {
  if (sharedContext && sharedContext.state !== 'closed') {
    return sharedContext;
  }
  const Ctor = getAudioContextCtor();
  if (!Ctor) return null;
  try {
    sharedContext = new Ctor();
    return sharedContext;
  } catch {
    return null;
  }
}

function fetchSoundBytes(): Promise<ArrayBuffer | null> {
  if (cachedBytesPromise) return cachedBytesPromise;
  if (typeof fetch !== 'function') return Promise.resolve(null);
  try {
    const pending = fetch(CONFETTI_SOUND_URL)
      .then((res) => (res.ok ? res.arrayBuffer() : null))
      .catch(() => null)
      .then((bytes) => {
        if (!bytes) {
          cachedBytesPromise = null;
        }
        return bytes;
      });
    cachedBytesPromise = pending;
    return pending;
  } catch {
    return Promise.resolve(null);
  }
}

/** Resolves true once `ctx` is running; false when the browser keeps it suspended. */
function runningContext(ctx: AudioContext): Promise<boolean> {
  if (ctx.state === 'running') return Promise.resolve(true);
  try {
    return Promise.resolve(ctx.resume()).then(
      () => ctx.state === 'running',
      () => false,
    );
  } catch {
    return Promise.resolve(false);
  }
}

/**
 * The decoded horn, fetched and decoded once. Resolves null when the fetch fails (a later call
 * retries) and rejects when the bytes cannot be decoded.
 */
function decodedBuffer(ctx: AudioContext): Promise<AudioBuffer | null> {
  if (cachedBuffer) return Promise.resolve(cachedBuffer);
  if (decodePromise) return decodePromise;
  const pending = fetchSoundBytes().then(async (bytes) => {
    if (!bytes) return null;
    cachedBuffer = await ctx.decodeAudioData(bytes.slice(0));
    return cachedBuffer;
  });
  decodePromise = pending;
  pending.then(
    (buffer) => {
      if (!buffer && decodePromise === pending) decodePromise = null;
    },
    () => {
      if (decodePromise === pending) decodePromise = null;
    },
  );
  return pending;
}

function attachReducedMotionStop(token: number): () => void {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return () => {};
  }
  const mediaQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
  if (typeof mediaQuery?.addEventListener !== 'function') {
    return () => {};
  }
  const onChange = (e: MediaQueryListEvent) => {
    if (e.matches && token === playbackToken) {
      stopConfettiSound();
    }
  };
  mediaQuery.addEventListener('change', onChange);
  return () => {
    mediaQuery.removeEventListener?.('change', onChange);
  };
}

function startDecodedBuffer(
  ctx: AudioContext,
  buffer: AudioBuffer,
  token: number,
  lead = CONFETTI_SOUND_LEAD_S,
): void {
  if (token !== playbackToken || prefersReducedMotion()) return;
  const detachMotion = attachReducedMotionStop(token);
  let source: AudioBufferSourceNode | null = null;
  let gain: GainNode | null = null;
  let cleaned = false;

  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    detachMotion();
    try {
      source?.disconnect();
    } catch {
      // Already disconnected.
    }
    try {
      gain?.disconnect();
    } catch {
      // Already disconnected.
    }
    if (token === playbackToken) {
      stopActivePlayback = null;
      if (ctx.state === 'running' && typeof ctx.suspend === 'function') {
        void Promise.resolve(ctx.suspend()).catch(() => {});
      }
    }
  };

  try {
    source = ctx.createBufferSource();
    source.buffer = buffer;
    gain = ctx.createGain();
    gain.gain.value = CONFETTI_SOUND_GAIN;
    source.connect(gain);
    gain.connect(ctx.destination);
    source.onended = cleanup;

    stopActivePlayback = () => {
      try {
        source?.stop();
      } catch {
        // Source already stopped or not started.
      }
      cleanup();
    };
    source.start(ctx.currentTime + lead);
  } catch {
    cleanup();
  }
}

function playWithHtmlAudio(token: number): void {
  if (token !== playbackToken || prefersReducedMotion() || typeof Audio !== 'function') return;
  const detachMotion = attachReducedMotionStop(token);
  let cleaned = false;

  const cleanup = () => {
    if (cleaned) return;
    cleaned = true;
    detachMotion();
    if (token === playbackToken) {
      stopActivePlayback = null;
    }
  };

  try {
    const audio = new Audio(CONFETTI_SOUND_URL);
    audio.volume = CONFETTI_SOUND_GAIN;
    audio.preload = 'auto';
    audio.onended = cleanup;
    stopActivePlayback = () => {
      try {
        audio.pause();
        audio.currentTime = 0;
      } catch {
        // Ignore media reset errors in restricted environments.
      }
      cleanup();
    };
    const played = audio.play();
    if (played && typeof played.catch === 'function') {
      void played.catch(() => cleanup());
    }
  } catch {
    cleanup();
  }
}

/**
 * Fetches the sound bytes ahead of time (without creating an `AudioContext` before a user
 * gesture) so Finish-click playback starts in sync with the confetti burst.
 */
export function preloadConfettiSound(): void {
  if (!confettiSoundOn()) return;
  if (cachedBuffer) return;
  void fetchSoundBytes();
}

/**
 * Opens the shared `AudioContext` and decodes the horn ahead of Finish: an output opened at the
 * Finish click itself drops the opening of the sound. Call on the last tutorial step once the page
 * has had a user gesture, and again from each later gesture there, since some browsers start
 * audio only inside one.
 */
export function primeConfettiSound(): void {
  if (!confettiSoundOn()) return;
  // Invalidate any stale pending resume from an earlier run so priming never fires an old horn.
  playbackToken += 1;
  audioWanted = true;
  const ctx = getSharedAudioContext();
  if (!ctx) {
    void fetchSoundBytes();
    return;
  }
  void runningContext(ctx).then(() => suspendIfReleased(ctx));
  decodedBuffer(ctx).catch(() => {});
}

/**
 * Suspends the audio output that priming opened, so leaving the last step or closing the
 * tutorial never leaves an output running for the rest of the session. A horn already playing
 * ends on its own and suspends the output then; a resume still in flight suspends it when it
 * lands, and a horn still loading never starts.
 */
export function releaseConfettiSound(): void {
  audioWanted = false;
  if (stopActivePlayback) return;
  playbackToken += 1;
  if (sharedContext) suspendIfReleased(sharedContext);
}

/** Stops any currently playing celebration horn and cancels any in-flight decode. */
export function stopConfettiSound(): void {
  playbackToken += 1;
  const stop = stopActivePlayback;
  stopActivePlayback = null;
  stop?.();
}

/**
 * Plays the celebration horn once at speaker-safe volume. It may run outside a gesture (the
 * finish card's burst starts it from an effect): `primeConfettiSound` has already resumed the
 * context and decoded the horn in the learner's gestures on the last step, and a context that
 * still cannot run falls back to the media element, which the page's earlier gestures allow.
 */
export function playConfettiSound(): void {
  if (!confettiSoundOn()) return;
  audioWanted = true;
  stopConfettiSound();
  const token = playbackToken;

  const ctx = getSharedAudioContext();
  if (!ctx) {
    playWithHtmlAudio(token);
    return;
  }

  if (ctx.state === 'running' && cachedBuffer) {
    startDecodedBuffer(ctx, cachedBuffer, token);
    return;
  }

  // Resumed here, inside the gesture; scheduled only once the context runs, so a context that
  // is still starting never swallows the opening of the horn. A context that cannot run falls
  // back to the media element.
  const lead = ctx.state === 'running' ? CONFETTI_SOUND_LEAD_S : CONFETTI_SOUND_COLD_LEAD_S;
  const running = runningContext(ctx);
  void Promise.all([running, decodedBuffer(ctx)]).then(
    ([isRunning, buffer]) => {
      if (isRunning && buffer) startDecodedBuffer(ctx, buffer, token, lead);
      else if (!isRunning) playWithHtmlAudio(token);
      suspendIfReleased(ctx);
    },
    () => {
      if (token === playbackToken && !prefersReducedMotion()) playWithHtmlAudio(token);
    },
  );
}

/** Resets cached audio state between unit tests; `on` stands in for `CONFETTI_SOUND_ON`. */
export function resetConfettiSoundForTests(on = true): void {
  soundOn = on;
  stopConfettiSound();
  audioWanted = false;
  sharedContext = null;
  cachedBytesPromise = null;
  cachedBuffer = null;
  decodePromise = null;
}
