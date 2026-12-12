import { useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { useTopLayer } from '@/ui';
import styles from './polish.module.css';
import { applyPolishPick, POLISH_TOPICS, readPolishPick } from './topic';

const OPEN_KEY = 'quire.polish.panelOpen';
const switchable = POLISH_TOPICS.filter((topic) => topic.inApp !== false && topic.candidates.length > 1);

function readOpen(): boolean {
  try {
    return window.localStorage.getItem(OPEN_KEY) === '1';
  } catch {
    return false;
  }
}

function PolishPanel() {
  const ref = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(readOpen);
  const [picks, setPicks] = useState(() =>
    Object.fromEntries(switchable.map((topic) => [topic.id, readPolishPick(topic)])),
  );
  // Above dialogs, tips and toasts, so a pick can change while any of them is open.
  useTopLayer(ref, true, 5);

  const toggle = () => {
    setOpen((prev) => {
      try {
        window.localStorage.setItem(OPEN_KEY, prev ? '0' : '1');
      } catch {
        // Ignore storage errors.
      }
      return !prev;
    });
  };

  return (
    <div ref={ref} className={styles.panel}>
      <button type="button" className={styles.panelToggle} aria-expanded={open} onClick={toggle}>
        Polish
      </button>
      {open
        ? switchable.map((topic) => (
            <div key={topic.id} className={styles.panelRow}>
              <a className={styles.panelTopic} href={`/polish?topic=${topic.id}`} target="quire-polish">
                {topic.title}
              </a>
              {topic.candidates.map((candidate) => (
                <button
                  key={candidate.id}
                  type="button"
                  className={styles.panelPick}
                  aria-pressed={picks[topic.id] === candidate.id}
                  title={candidate.label}
                  onClick={() => {
                    applyPolishPick(topic, candidate.id);
                    setPicks((prev) => ({ ...prev, [topic.id]: candidate.id }));
                  }}
                >
                  {candidate.id.toUpperCase()}
                </button>
              ))}
            </div>
          ))
        : null}
    </div>
  );
}

/**
 * The in-app variant switcher. `main.tsx` calls it in development only, so no production
 * bundle carries a candidate. Stored picks reach `<html>` before the panel mounts.
 */
export function mountPolishPanel(): void {
  if (switchable.length === 0) return;
  for (const topic of switchable) applyPolishPick(topic, readPolishPick(topic), false);
  const host = document.createElement('div');
  document.body.appendChild(host);
  createRoot(host).render(<PolishPanel />);
}
