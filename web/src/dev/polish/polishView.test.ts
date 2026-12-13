import { describe, expect, it } from 'vitest';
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
    expect(parsePolishView({ theme: 'sepia', accent: 7 })).toEqual({ theme: 'light', accent: 'garnet', candidate: null });
    expect(parsePolishView('dark')).toBeNull();
    expect(parsePolishView(null)).toBeNull();
  });

  it('puts a candidate on the root and removes what the app leaves unset', () => {
    expect(polishRootAttributes('focus-ring', { theme: 'dark', accent: 'indigo', candidate: 'b' })).toEqual({
      'data-theme': 'dark',
      'data-accent': 'indigo',
      'data-polish-focus-ring': 'b',
    });
    expect(polishRootAttributes('focus-ring', { theme: 'light', accent: 'garnet', candidate: 'a' })).toEqual({
      'data-theme': 'light',
      'data-accent': null,
      'data-polish-focus-ring': null,
    });
    expect(polishRootAttributes(null, { theme: 'light', accent: 'ochre', candidate: null })).toEqual({
      'data-theme': 'light',
      'data-accent': 'ochre',
    });
  });
});
