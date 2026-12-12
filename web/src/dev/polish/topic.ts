import type { ReactNode } from 'react';

/**
 * The windows the board shows every topic in. A frame is exactly this size, so media and
 * container queries answer as they do in the app; the board scales it down to fit.
 */
export const POLISH_SCREENS = [
  { id: 'wide', label: 'Web wide', width: 1366, height: 768 },
  { id: 'tight', label: 'Web tight', width: 1024, height: 768 },
  { id: 'phone', label: 'Phone', width: 390, height: 844 },
] as const;

export type PolishScreenId = (typeof POLISH_SCREENS)[number]['id'];

/** One option for a visual decision. See `README.md` in this folder. */
export interface PolishCandidate {
  /** A lowercase letter. `a` is the app as it is now. The value of `data-polish-<topic>`. */
  id: string;
  /** What the candidate is, in a few words. */
  label: string;
  /** One line on why it might be the better choice. */
  note?: string;
}

/** The theme and accent a frame shows. */
export interface PolishRoom {
  theme: 'light' | 'dark';
  accent: string;
}

export interface PolishTopic {
  /** Kebab-case. Names the attribute `data-polish-<id>` and the file `topics/<id>.tsx`. */
  id: string;
  title: string;
  /** The owner's finding, in the owner's words. */
  finding: string;
  candidates: readonly PolishCandidate[];
  /**
   * Who owns the decision: the title of the general's thread, for example
   * `Polish · Room accent`. Groups the topic tabs and the owner's copied picks.
   */
  owner?: string;
  /** The specimen: real components that show the decision. Called once per candidate. */
  render?: (candidate: PolishCandidate) => ReactNode;
  /**
   * For a decision on a real page outside React (the landing): the URL that shows one
   * candidate. The page shows that URL in the frame instead of a specimen.
   */
  url?: (candidate: PolishCandidate, room: PolishRoom) => string;
  /**
   * `cells` (default): one frame per theme, with the candidates side by side inside it.
   * `frames`: one frame per candidate, with the attribute on that frame's `<html>` exactly
   * as the in-app switcher sets it. Use `frames` for portals, dialogs and whole-page variants.
   */
  layout?: 'cells' | 'frames';
  /** Minimum width of one candidate cell, in px. Default 300. */
  cellMinWidth?: number;
  /** The screen the board opens the topic on. Default `wide`. The owner can always switch. */
  screen?: PolishScreenId;
  /**
   * `false` keeps the topic off the in-app switcher and the board's Live app view (a
   * specimen-only decision).
   */
  inApp?: boolean;
  /**
   * Where the owner should judge the topic first. `app` opens the board on the Live app view:
   * use it when the specimen only describes a change that has to be tried in the running app.
   */
  judgeIn?: 'specimen' | 'app';
  /** The app page the Live app view opens. Default `/studio`. */
  appPath?: string;
}

const modules = import.meta.glob<{ default: PolishTopic }>('./topics/*.tsx', { eager: true });

/** Every open topic, in file-name order. A topic leaves the list when its file is deleted. */
export const POLISH_TOPICS: readonly PolishTopic[] = Object.keys(modules)
  .sort()
  .map((file) => modules[file].default);

export function polishAttribute(topicId: string): string {
  return `data-polish-${topicId}`;
}

/** What a frame shows. The board posts a new one as `{ polishView }` when the owner switches. */
export interface PolishFrameView extends PolishRoom {
  /** One candidate, with its attribute on `<html>`; `null` shows every candidate in cells. */
  candidate: string | null;
}

/** Reads a view from untrusted data (a message, a URL, a window name). */
export function parsePolishView(data: unknown): PolishFrameView | null {
  if (!data || typeof data !== 'object') return null;
  const view = data as Partial<Record<keyof PolishFrameView, unknown>>;
  return {
    theme: view.theme === 'dark' ? 'dark' : 'light',
    accent: typeof view.accent === 'string' ? view.accent : 'garnet',
    candidate: typeof view.candidate === 'string' ? view.candidate : null,
  };
}

/** The `<html>` attributes that show a view of one topic. `null` means "remove". */
export function polishRootAttributes(topicId: string | null, view: PolishFrameView): Record<string, string | null> {
  return {
    'data-theme': view.theme,
    'data-accent': view.accent === 'garnet' ? null : view.accent,
    ...(topicId ? { [polishAttribute(topicId)]: view.candidate && view.candidate !== 'a' ? view.candidate : null } : {}),
  };
}

/**
 * Pins attributes on `<html>`. `ThemeProvider` writes the stored preference there after every
 * render, so the pin is re-applied whenever it drifts. Returns the release.
 */
export function lockPolishRoot(attributes: Record<string, string | null>): () => void {
  const root = document.documentElement;
  const apply = () => {
    for (const [name, value] of Object.entries(attributes)) {
      if (value === null) {
        if (root.hasAttribute(name)) root.removeAttribute(name);
      } else if (root.getAttribute(name) !== value) {
        root.setAttribute(name, value);
      }
    }
  };
  apply();
  const observer = new MutationObserver(apply);
  observer.observe(root, { attributes: true, attributeFilter: Object.keys(attributes) });
  return () => observer.disconnect();
}

function storageKey(topicId: string): string {
  return `quire.polish.${topicId}`;
}

/** The stored in-app pick for a topic, or `a` (the app as it is now). */
export function readPolishPick(topic: PolishTopic): string {
  try {
    const raw = window.localStorage.getItem(storageKey(topic.id));
    if (raw && topic.candidates.some((c) => c.id === raw)) return raw;
  } catch {
    // Storage may be unavailable; fall through to the current look.
  }
  return 'a';
}

/** Applies a pick to `<html>` and stores it. `a` removes the attribute. */
export function applyPolishPick(topic: PolishTopic, candidateId: string, persist = true): void {
  const root = document.documentElement;
  if (candidateId === 'a') root.removeAttribute(polishAttribute(topic.id));
  else root.setAttribute(polishAttribute(topic.id), candidateId);
  if (!persist) return;
  try {
    window.localStorage.setItem(storageKey(topic.id), candidateId);
  } catch {
    // Ignore storage errors.
  }
}

/** The owner's decision on a topic: the picked candidate and a free note. */
export interface PolishDecision {
  pick: string | null;
  note: string;
}

/** Fired on `window` when a decision changes in this document; other tabs get `storage`. */
export const POLISH_DECISION_EVENT = 'quire-polish-decision';

export function readPolishDecision(topic: PolishTopic): PolishDecision {
  try {
    const pick = window.localStorage.getItem(`quire.polishPick.${topic.id}`);
    return {
      pick: pick && topic.candidates.some((c) => c.id === pick) ? pick : null,
      note: window.localStorage.getItem(`quire.polishNote.${topic.id}`) ?? '',
    };
  } catch {
    return { pick: null, note: '' };
  }
}

export function writePolishDecision(topic: PolishTopic, decision: Partial<PolishDecision>): void {
  const entries: [string, string | null | undefined][] = [
    [`quire.polishPick.${topic.id}`, decision.pick],
    [`quire.polishNote.${topic.id}`, decision.note],
  ];
  try {
    for (const [key, value] of entries) {
      if (value === undefined) continue;
      if (value) window.localStorage.setItem(key, value);
      else window.localStorage.removeItem(key);
    }
  } catch {
    // Ignore storage errors.
  }
  window.dispatchEvent(new Event(POLISH_DECISION_EVENT));
}

/** The picks and notes as plain text, one line per decided topic, grouped by owner thread. */
export function polishDecisionsText(): string {
  const lines: string[] = [];
  for (const topic of POLISH_TOPICS) {
    const { pick, note } = readPolishDecision(topic);
    if (!pick && !note) continue;
    const candidate = topic.candidates.find((c) => c.id === pick);
    const choice = candidate ? `${candidate.id.toUpperCase()} (${candidate.label})` : 'no pick yet';
    lines.push(`[${topic.owner ?? 'Polish'}] ${topic.title}: ${choice}${note ? `. Note: ${note}` : ''}`);
  }
  return lines.length > 0 ? `Polish picks\n${lines.join('\n')}` : '';
}
