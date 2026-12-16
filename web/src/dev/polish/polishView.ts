/**
 * What a polish frame shows and how it reaches `<html>`. Kept apart from `topic.ts`, which loads
 * every open topic, so these can be used and tested without loading any.
 */

import { DEFAULT_ACCENT, isAccentPresetId } from '@/theme/accents';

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

/** The theme and accent a frame shows. */
export interface PolishRoom {
  theme: 'light' | 'dark';
  accent: string;
}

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
    accent: typeof view.accent === 'string' && isAccentPresetId(view.accent) ? view.accent : DEFAULT_ACCENT,
    candidate: typeof view.candidate === 'string' ? view.candidate : null,
  };
}

/** The `<html>` attributes that show a view of one topic. `null` means "remove". */
export function polishRootAttributes(topicId: string | null, view: PolishFrameView): Record<string, string | null> {
  return {
    'data-theme': view.theme,
    'data-accent': view.accent === DEFAULT_ACCENT ? null : view.accent,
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
