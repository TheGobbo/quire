import type { ReactNode } from 'react';
import type { AccentPresetId } from '@/theme/accents';

/** One option for a visual decision. See `README.md` in this folder. */
export interface PolishCandidate {
  /** A lowercase letter. `a` is the app as it is now. The value of `data-polish-<topic>`. */
  id: string;
  /** What the candidate is, in a few words. */
  label: string;
  /** One line on why it might be the better choice. */
  note?: string;
}

export interface PolishTopic {
  /** Kebab-case. Names the attribute `data-polish-<id>` and the file `topics/<id>.tsx`. */
  id: string;
  title: string;
  /** The owner's finding, in the owner's words. */
  finding: string;
  candidates: readonly PolishCandidate[];
  /** The specimen: real components that show the decision. Called once per candidate. */
  render: (candidate: PolishCandidate) => ReactNode;
  /** Accents to show, one pair of Light and Dark frames each. Default: Garnet only. */
  accents?: readonly AccentPresetId[];
  /**
   * `cells` (default): one frame per theme and accent, with the candidates side by side inside
   * it. `frames`: one frame per candidate, with the attribute on that frame's `<html>` exactly
   * as the in-app switcher sets it. Use `frames` for portals, dialogs and whole-page variants.
   */
  layout?: 'cells' | 'frames';
  /** Minimum width of one candidate cell, in px. Default 300. */
  cellMinWidth?: number;
  /** Fixed frame height in px, for specimens with no height of their own (`frames` layout). */
  frameHeight?: number;
  /** `false` keeps the topic off the in-app switcher (a specimen-only decision). */
  inApp?: boolean;
}

const modules = import.meta.glob<{ default: PolishTopic }>('./topics/*.tsx', { eager: true });

/** Every open topic, in file-name order. A topic leaves the list when its file is deleted. */
export const POLISH_TOPICS: readonly PolishTopic[] = Object.keys(modules)
  .sort()
  .map((file) => modules[file].default);

export function polishAttribute(topicId: string): string {
  return `data-polish-${topicId}`;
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
