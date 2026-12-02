import { statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  CONFETTI_SOUND_GAIN,
  CONFETTI_SOUND_URL,
  playConfettiSound,
  preloadConfettiSound,
  resetConfettiSoundForTests,
  stopConfettiSound,
} from './confettiSound';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function flushMicrotasks(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

function makeFakeAudioContext() {
  const sources: Array<{
    buffer: AudioBuffer | null;
    connect: ReturnType<typeof vi.fn>;
    disconnect: ReturnType<typeof vi.fn>;
    start: ReturnType<typeof vi.fn>;
    stop: ReturnType<typeof vi.fn>;
    onended: (() => void) | null;
  }> = [];
  const gains: Array<{
    gain: { value: number };
    connect: ReturnType<typeof vi.fn>;
    disconnect: ReturnType<typeof vi.fn>;
  }> = [];
  const destination = { kind: 'destination' };
  const fakeBuffer = { duration: 2.05 } as AudioBuffer;
  const resume = vi.fn(() => Promise.resolve());
  const decodeAudioData = vi.fn(async () => fakeBuffer);

  const ctx = {
    state: 'suspended' as AudioContextState,
    destination,
    resume,
    decodeAudioData,
    createBufferSource: vi.fn(() => {
      const src = {
        buffer: null as AudioBuffer | null,
        connect: vi.fn(),
        disconnect: vi.fn(),
        start: vi.fn(),
        stop: vi.fn(),
        onended: null as (() => void) | null,
      };
      sources.push(src);
      return src;
    }),
    createGain: vi.fn(() => {
      const node = {
        gain: { value: 1 },
        connect: vi.fn(),
        disconnect: vi.fn(),
      };
      gains.push(node);
      return node;
    }),
  };

  const Ctor = vi.fn(function AudioContextMock() {
    return ctx;
  });

  return { Ctor, ctx, sources, gains, fakeBuffer, resume, decodeAudioData };
}

describe('confettiSound invariants', () => {
  afterEach(() => {
    resetConfettiSoundForTests();
    vi.unstubAllGlobals();
  });

  it('ships a compact mastered MP3 above Vite inline limit and caps runtime gain', () => {
    expect(CONFETTI_SOUND_GAIN).toBeGreaterThan(0);
    expect(CONFETTI_SOUND_GAIN).toBeLessThanOrEqual(0.75);
    expect(CONFETTI_SOUND_URL).toContain('party-horn');

    const assetPath = path.join(__dirname, 'party-horn.mp3');
    const size = statSync(assetPath).size;
    // > 4 KiB ensures Vite emits a cached `/assets/*.mp3` file instead of a CSP-blocked `data:` URI;
    // < 50 KiB ensures cover art and silent tail bloat stay stripped.
    expect(size).toBeGreaterThan(4_096);
    expect(size).toBeLessThan(50_000);
  });

  it('skips fetching and playback entirely when prefers-reduced-motion is enabled', () => {
    const fetchSpy = vi.fn();
    const audioCtor = vi.fn();
    const { Ctor } = makeFakeAudioContext();

    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('Audio', audioCtor);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({ matches: true })),
      AudioContext: Ctor,
    });

    preloadConfettiSound();
    playConfettiSound();

    expect(fetchSpy).not.toHaveBeenCalled();
    expect(Ctor).not.toHaveBeenCalled();
    expect(audioCtor).not.toHaveBeenCalled();
  });

  it('preloads bytes once without creating an AudioContext before user interaction', async () => {
    const bytes = new Uint8Array([0xff, 0xfb, 0x90, 0x00]).buffer;
    const fetchSpy = vi.fn(async () => ({
      ok: true,
      arrayBuffer: async () => bytes,
    }));
    const { Ctor } = makeFakeAudioContext();

    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({ matches: false })),
      AudioContext: Ctor,
    });

    preloadConfettiSound();
    preloadConfettiSound();
    await flushMicrotasks();

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledWith(CONFETTI_SOUND_URL);
    expect(Ctor).not.toHaveBeenCalled();
  });

  it('plays via Web Audio GainNode, caches decoded buffer, prevents overlapping horns, and stops on reduced-motion change', async () => {
    const bytes = new Uint8Array([1, 2, 3, 4]).buffer;
    const fetchSpy = vi.fn(async () => ({
      ok: true,
      arrayBuffer: async () => bytes,
    }));
    const { Ctor, ctx, sources, gains, fakeBuffer, resume, decodeAudioData } = makeFakeAudioContext();
    let motionListener: ((e: MediaQueryListEvent) => void) | null = null;
    const mqRemove = vi.fn();

    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({
        matches: false,
        addEventListener: (_type: string, cb: (e: MediaQueryListEvent) => void) => {
          motionListener = cb;
        },
        removeEventListener: mqRemove,
      })),
      AudioContext: Ctor,
    });

    playConfettiSound();
    // AudioContext must be constructed and resumed synchronously inside the user gesture.
    expect(Ctor).toHaveBeenCalledTimes(1);
    expect(resume).toHaveBeenCalledTimes(1);
    await flushMicrotasks();

    expect(decodeAudioData).toHaveBeenCalledTimes(1);
    expect(sources).toHaveLength(1);
    expect(sources[0].buffer).toBe(fakeBuffer);
    expect(gains[0].gain.value).toBe(CONFETTI_SOUND_GAIN);
    expect(sources[0].connect).toHaveBeenCalledWith(gains[0]);
    expect(gains[0].connect).toHaveBeenCalledWith(ctx.destination);
    expect(sources[0].start).toHaveBeenCalledWith(0);

    // Re-triggering stops the prior horn instead of stacking volume, and reuses the cached buffer.
    playConfettiSound();
    expect(sources[0].stop).toHaveBeenCalledTimes(1);
    expect(sources).toHaveLength(2);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(decodeAudioData).toHaveBeenCalledTimes(1);
    expect(sources[1].start).toHaveBeenCalledWith(0);

    // Enabling reduced motion mid-horn stops playback and detaches the listener.
    expect(motionListener).not.toBeNull();
    motionListener!({ matches: true } as MediaQueryListEvent);
    expect(sources[1].stop).toHaveBeenCalledTimes(1);
    expect(mqRemove).toHaveBeenCalled();
  });

  it('aborts in-flight decode cleanly if stopped before audio finishes loading', async () => {
    let resolveFetch!: (res: { ok: boolean; arrayBuffer: () => Promise<ArrayBuffer> }) => void;
    const fetchSpy = vi.fn(
      () =>
        new Promise<{ ok: boolean; arrayBuffer: () => Promise<ArrayBuffer> }>((resolve) => {
          resolveFetch = resolve;
        }),
    );
    const { Ctor, sources, decodeAudioData } = makeFakeAudioContext();

    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({ matches: false })),
      AudioContext: Ctor,
    });

    playConfettiSound();
    stopConfettiSound();
    resolveFetch({
      ok: true,
      arrayBuffer: async () => new Uint8Array([1, 2, 3, 4]).buffer,
    });
    await flushMicrotasks();

    expect(decodeAudioData).not.toHaveBeenCalled();
    expect(sources).toHaveLength(0);
  });

  it('falls back to HTMLAudioElement at speaker-safe volume and swallows autoplay rejections', async () => {
    const instances: Array<{
      src: string;
      volume: number;
      preload: string;
      currentTime: number;
      play: ReturnType<typeof vi.fn>;
      pause: ReturnType<typeof vi.fn>;
      onended: (() => void) | null;
    }> = [];
    const AudioMock = vi.fn(function HtmlAudioMock(src: string) {
      const inst = {
        src,
        volume: 1,
        preload: '',
        currentTime: 0,
        play: vi.fn(() => Promise.reject(new Error('NotAllowedError'))),
        pause: vi.fn(),
        onended: null as (() => void) | null,
      };
      instances.push(inst);
      return inst;
    });

    vi.stubGlobal('Audio', AudioMock);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({ matches: false })),
    });

    playConfettiSound();
    await flushMicrotasks();

    expect(instances).toHaveLength(1);
    expect(instances[0].src).toBe(CONFETTI_SOUND_URL);
    expect(instances[0].volume).toBe(CONFETTI_SOUND_GAIN);
    expect(instances[0].play).toHaveBeenCalledTimes(1);
  });

  it('retries cleanly after a transient fetch failure', async () => {
    let attempts = 0;
    const fetchSpy = vi.fn(async () => {
      attempts += 1;
      if (attempts === 1) {
        return { ok: false, arrayBuffer: async () => new ArrayBuffer(0) };
      }
      return { ok: true, arrayBuffer: async () => new Uint8Array([7, 8]).buffer };
    });
    const { Ctor, sources } = makeFakeAudioContext();

    vi.stubGlobal('fetch', fetchSpy);
    vi.stubGlobal('window', {
      matchMedia: vi.fn(() => ({ matches: false })),
      AudioContext: Ctor,
    });

    playConfettiSound();
    await flushMicrotasks();
    expect(sources).toHaveLength(0);

    playConfettiSound();
    await flushMicrotasks();
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(sources).toHaveLength(1);
  });
});
