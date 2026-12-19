import { useRef, useState } from 'react';

/**
 * One run at a time for a ribbon or dialog command: a rapid double click must not nest twice,
 * toggle twice or run twice. `pending` disables the control while the command is in flight.
 */
export function useInFlight() {
  const runningRef = useRef(false);
  const [pending, setPending] = useState(false);
  const run = async (command: () => Promise<unknown>) => {
    if (runningRef.current) return;
    runningRef.current = true;
    setPending(true);
    try {
      await command();
    } finally {
      runningRef.current = false;
      setPending(false);
    }
  };
  return [pending, run] as const;
}
