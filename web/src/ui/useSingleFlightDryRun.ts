import { useCallback, useEffect, useRef, useState } from 'react';

export interface SingleFlightDryRunOptions<TArg, TResult> {
  /** Async dry-run executor. Called at most once concurrently; newer calls supersede waiting ones. */
  execute: (arg: TArg) => Promise<TResult>;
  /** Optional external generation token (e.g. `projectGen`) so stale cross-project replies drop. */
  generation?: number;
  /** Optional error formatter or callback when the latest dry-run fails. */
  onError?: (err: unknown) => void;
}

export interface SingleFlightDryRunState<TArg, TResult> {
  /** Latest confirmed dry-run result, kept visible while newer requests are pending. */
  data: TResult | null;
  /** Error from the latest failed request (cleared once a newer request succeeds). */
  error: unknown;
  /** True while a dry-run request is currently in flight or queued. */
  pending: boolean;
  /** Latest `state_version` seen on a dry-run reply, if present, for Apply stale-preview guards. */
  stateVersion: number | null;
  /** Trigger or coalesce a dry-run request. At most one runs; at most one latest waits. */
  run: (arg: TArg) => void;
  /** Cancel pending/queued replies without clearing the last shown `data`. */
  cancel: () => void;
  /** Reset all state (`data`, `error`, `pending`, `stateVersion`) and ignore in-flight replies. */
  reset: () => void;
}

function readStateVersion(value: unknown): number | null {
  if (value && typeof value === 'object' && 'state_version' in value) {
    const v = (value as { state_version?: unknown }).state_version;
    if (typeof v === 'number' && Number.isFinite(v)) return v;
  }
  return null;
}

interface Snapshot<TResult> {
  gen: number | undefined;
  data: TResult | null;
  error: unknown;
  pending: boolean;
  stateVersion: number | null;
}

/**
 * Shared single-flight, stale-safe dry-run controller (`DA-10`).
 * Keeps at most one request in flight and at most one latest queued request. Stale replies from
 * superseded runs, cancelled runs, or generation transitions are ignored cleanly.
 */
export function useSingleFlightDryRun<TArg, TResult>(
  options: SingleFlightDryRunOptions<TArg, TResult>,
): SingleFlightDryRunState<TArg, TResult> {
  const execRef = useRef(options.execute);
  const onErrorRef = useRef(options.onError);
  const genRef = useRef(options.generation);

  useEffect(() => {
    execRef.current = options.execute;
    onErrorRef.current = options.onError;
    genRef.current = options.generation;
  });

  const mountedRef = useRef(true);
  const seqRef = useRef(0);
  const inFlightRef = useRef(false);
  const queuedRef = useRef<{
    hasValue: boolean;
    arg: TArg | undefined;
    gen: number | undefined;
  }>({
    hasValue: false,
    arg: undefined,
    gen: undefined,
  });

  const [snap, setSnap] = useState<Snapshot<TResult>>(() => ({
    gen: options.generation,
    data: null,
    error: null,
    pending: false,
    stateVersion: null,
  }));

  const currentSnap: Snapshot<TResult> =
    snap.gen === options.generation
      ? snap
      : { gen: options.generation, data: null, error: null, pending: false, stateVersion: null };

  useEffect(() => {
    // Invalidate any in-flight/queued calls from a previous generation.
    seqRef.current += 1;
    queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
  }, [options.generation]);

  const pumpRef = useRef<(arg: TArg, gen: number | undefined) => Promise<void>>(async () => {});

  useEffect(() => {
    pumpRef.current = async (arg: TArg, gen: number | undefined) => {
      inFlightRef.current = true;
      setSnap((prev) => ({
        ...(prev.gen === gen
          ? prev
          : { gen, data: null, error: null, stateVersion: null }),
        pending: true,
      }));
      const seq = ++seqRef.current;

      try {
        const result = await execRef.current(arg);
        if (mountedRef.current && seq === seqRef.current && gen === genRef.current) {
          const ver = readStateVersion(result);
          setSnap((prev) => ({
            gen,
            data: result,
            error: null,
            pending: prev.pending,
            stateVersion: ver ?? (prev.gen === gen ? prev.stateVersion : null),
          }));
        }
      } catch (err) {
        if (mountedRef.current && seq === seqRef.current && gen === genRef.current) {
          setSnap((prev) => ({
            ...(prev.gen === gen
              ? prev
              : { gen, data: null, stateVersion: null }),
            error: err,
            pending: prev.pending,
          }));
          onErrorRef.current?.(err);
        }
      } finally {
        inFlightRef.current = false;
        if (mountedRef.current) {
          if (queuedRef.current.hasValue && queuedRef.current.gen === genRef.current) {
            const nextArg = queuedRef.current.arg as TArg;
            const nextGen = queuedRef.current.gen;
            queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
            void pumpRef.current(nextArg, nextGen);
          } else {
            queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
            const activeGen = genRef.current;
            setSnap((prev) =>
              prev.gen === activeGen && prev.pending ? { ...prev, pending: false } : prev,
            );
          }
        }
      }
    };
  });

  const run = useCallback((arg: TArg) => {
    const gen = genRef.current;
    if (inFlightRef.current) {
      seqRef.current += 1;
      queuedRef.current = { hasValue: true, arg, gen };
      setSnap((prev) => ({
        ...(prev.gen === gen
          ? prev
          : { gen, data: null, error: null, stateVersion: null }),
        pending: true,
      }));
      return;
    }
    void pumpRef.current(arg, gen);
  }, []);

  const cancel = useCallback(() => {
    seqRef.current += 1;
    queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
    if (mountedRef.current) {
      setSnap((prev) => ({ ...prev, pending: false }));
    }
  }, []);

  const reset = useCallback(() => {
    seqRef.current += 1;
    queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
    if (mountedRef.current) {
      setSnap({
        gen: genRef.current,
        data: null,
        error: null,
        pending: false,
        stateVersion: null,
      });
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      seqRef.current += 1;
      queuedRef.current = { hasValue: false, arg: undefined, gen: undefined };
    };
  }, []);

  return {
    data: currentSnap.data,
    error: currentSnap.error,
    pending: currentSnap.pending,
    stateVersion: currentSnap.stateVersion,
    run,
    cancel,
    reset,
  };
}
