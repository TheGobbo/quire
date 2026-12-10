/* The hero stage on the landing pages: the typeset spread and the imposed sheet share one frame,
   mixed along a tilted seam at --wipe (percent of the stage width, 24 to 76 so neither image is
   ever hidden whole). It is an external file because the CSP in `_headers` forbids inline
   scripts. Without it the stage rests at 50%.
     idle      after 1.2 s of rest the CSS class is-idle sweeps the seam slowly; not under
               prefers-reduced-motion
     mouse     the seam follows the pointer; leaving glides it back to 50%
     touch     a horizontal drag moves the seam and it stays; a tap cycles 50, 24, 76, 50
     keyboard  ArrowRight and ArrowLeft move the seam by 8, Space cycles like a tap; the stage
               freezes while it has keyboard focus
   The polite live region announces the alt text of the image or images in view. */
/* global window, document, getComputedStyle, clearTimeout, setTimeout */
(() => {
  'use strict';
  const LO = 24;
  const HI = 76;
  const STEP = 8;
  const reduce = window.matchMedia('(prefers-reduced-motion: reduce)');

  for (const stage of document.querySelectorAll('[data-wipe]')) {
    const status = stage.querySelector('[data-wipe-status]');
    const frame = stage.querySelector('[data-wipe-frame]');
    const spreadAlt = stage.querySelector('.shot-frame img').alt;
    const sheetAlt = stage.querySelector('.sheet-frame img').alt;
    let resume = 0;
    let touch = null;
    let target = 50; // The last seam position that was set, not the animated value.

    const clamp = (v) => Math.min(HI, Math.max(LO, v));
    const current = () => parseFloat(getComputedStyle(stage).getPropertyValue('--wipe')) || 50;
    function announce(v) {
      status.textContent = v >= HI ? spreadAlt : v <= LO ? sheetAlt : `${spreadAlt} ${sheetAlt}`;
    }
    function set(v, mode) {
      target = v;
      stage.style.setProperty('--wipe', `${v}%`);
      stage.setAttribute('data-mode', mode);
    }
    function freeze() {
      clearTimeout(resume);
      const v = current();
      stage.classList.remove('is-idle');
      stage.style.setProperty('--wipe', `${v}%`);
    }
    function rest() {
      set(50, 'rest');
      if (!reduce.matches) resume = setTimeout(() => stage.classList.add('is-idle'), 1200);
    }
    // From the middle go to the sheet, from the sheet to the spread, from anywhere else back.
    function cycle() {
      freeze();
      const to = Math.abs(target - 50) < 1 ? LO : Math.abs(target - LO) < 1 ? HI : 50;
      set(to, 'pinned');
      announce(to);
    }
    function nudge(dir) {
      freeze();
      const base = stage.getAttribute('data-mode') === 'rest' ? current() : target;
      const v = Math.round(clamp(base + dir * STEP) * 10) / 10;
      set(v, 'pinned');
      announce(v);
    }

    stage.addEventListener('pointerenter', (e) => {
      if (e.pointerType === 'mouse') freeze();
    });
    stage.addEventListener('pointerdown', (e) => {
      if (e.pointerType === 'mouse') return;
      freeze();
      touch = { x: e.clientX, y: e.clientY, moved: false };
    });
    stage.addEventListener('pointermove', (e) => {
      if (e.pointerType !== 'mouse' && !e.buttons) return;
      if (touch) {
        if (Math.abs(e.clientX - touch.x) + Math.abs(e.clientY - touch.y) > 6) touch.moved = true;
        if (!touch.moved) return; // A tap, not a drag.
      }
      const r = frame.getBoundingClientRect();
      const x = (e.clientX - r.left) / r.width;
      set(Math.round(clamp(50 + (x - 0.5) * 120) * 10) / 10, 'scrub');
    });
    stage.addEventListener('pointerup', (e) => {
      if (e.pointerType === 'mouse' || !touch) return;
      const tap = !touch.moved;
      touch = null;
      if (tap) cycle();
      else {
        stage.setAttribute('data-mode', 'pinned');
        announce(target);
      }
    });
    stage.addEventListener('pointercancel', () => {
      touch = null;
    });
    stage.addEventListener('pointerleave', (e) => {
      if (e.pointerType === 'mouse' && !stage.matches(':focus-visible')) rest();
    });
    stage.addEventListener('focus', () => {
      if (stage.matches(':focus-visible')) freeze();
    });
    stage.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowRight') {
        e.preventDefault();
        nudge(1);
      } else if (e.key === 'ArrowLeft') {
        e.preventDefault();
        nudge(-1);
      } else if (e.key === ' ' || e.key === 'Spacebar') {
        e.preventDefault();
        cycle();
      }
    });
    rest();
  }
})();
