import { describe, expect, it } from 'vitest';
import { ACCENT_PRESETS, DEFAULT_ACCENT } from '@/theme/accents';
import { parsePolishView, POLISH_SCREENS, polishRootAttributes } from './polishView';

describe('polish board views', () => {
  it('offers the same three screens to every topic', () => {
    expect(POLISH_SCREENS.map((screen) => `${screen.id} ${screen.width}x${screen.height}`)).toEqual([
      'wide 1366x768',
      'tight 1024x768',
      'phone 390x844',
    ]);
  });

  it('reads a view from untrusted data and falls back to the app defaults', () => {
    expect(parsePolishView({ theme: 'dark', accent: 'indigo', candidate: 'b' })).toEqual({
      theme: 'dark',
      accent: 'indigo',
      candidate: 'b',
    });
    for (const accent of [7, null, 'unknown']) {
      expect(parsePolishView({ theme: 'sepia', accent })).toEqual({ theme: 'light', accent: DEFAULT_ACCENT, candidate: null });
    }
    expect(parsePolishView('dark')).toBeNull();
    expect(parsePolishView(null)).toBeNull();
  });

  it('puts a candidate on the root and removes what the app leaves unset', () => {
    expect(polishRootAttributes('focus-ring', { theme: 'dark', accent: 'indigo', candidate: 'b' })).toEqual({
      'data-theme': 'dark',
      'data-accent': 'indigo',
      'data-polish-focus-ring': 'b',
    });
    expect(polishRootAttributes('focus-ring', { theme: 'light', accent: DEFAULT_ACCENT, candidate: 'a' })).toEqual({
      'data-theme': 'light',
      'data-accent': null,
      'data-polish-focus-ring': null,
    });
    for (const { id } of ACCENT_PRESETS) {
      expect(polishRootAttributes(null, { theme: 'light', accent: id, candidate: null })).toEqual({
        'data-theme': 'light',
        'data-accent': id === DEFAULT_ACCENT ? null : id,
      });
    }
  });
});
