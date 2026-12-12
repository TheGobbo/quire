/* The hero seam slider on the landing pages: the typeset spread and the imposed sheet share one
   paper box, cut along a tilted 1px seam at --wipe (percent of the paper's width, 10 to 90 so
   either drawing can fill most of the paper while a strip of the other stays in view). External
   file because the CSP in `_headers` forbids inline scripts. Without script the seam rests still
   at 50%.
     pointer   only a primary-button press on [data-wipe-handle] starts a drag (pointer capture
               covers mouse, pen, and touch); the seam keeps the grab offset and stays where left.
               Hover moves nothing and never leaves a stuck focus ring (.is-pointer).
     keyboard  ArrowRight / ArrowUp +8, ArrowLeft / ArrowDown -8, Home 10, End 90, Escape blurs.
               Key steps clear .is-pointer so the keyboard focus ring returns around the grip. */
/* global document */
(() => {
  'use strict';
  const LO = 10;
  const HI = 90;
  const STEP = 8;

  const clamp = (v) => Math.min(HI, Math.max(LO, v));
  const round = (v) => Math.round(v * 10) / 10;

  for (const stage of document.querySelectorAll('[data-wipe]')) {
    const frame = stage.querySelector('[data-wipe-frame]');
    const handle = stage.querySelector('[data-wipe-handle]');
    const spread = stage.querySelector('.shot-frame [data-paper]');
    const sheet = stage.querySelector('.sheet-frame [data-paper]');
    if (!frame || !handle || !spread || !sheet) continue;

    const spreadAlt = spread.getAttribute('alt') || spread.getAttribute('aria-label') || '';
    const sheetAlt = sheet.getAttribute('alt') || sheet.getAttribute('aria-label') || '';
    let drag = null;

    const value = () => Number(handle.getAttribute('aria-valuenow')) || 50;
    const setWipe = (v) => {
      stage.style.setProperty('--wipe', `${v}%`);
      handle.setAttribute('aria-valuenow', String(v));
      handle.setAttribute(
        'aria-valuetext',
        v >= HI ? spreadAlt : v <= LO ? sheetAlt : `${spreadAlt} ${sheetAlt}`,
      );
    };

    handle.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      handle.classList.add('is-pointer');
      handle.focus({ preventScroll: true });
      const width = frame.getBoundingClientRect().width;
      if (width <= 0) return;
      handle.setPointerCapture(e.pointerId);
      drag = { id: e.pointerId, x: e.clientX, from: value(), w: width };
      stage.classList.add('is-dragging');
    });

    handle.addEventListener('pointermove', (e) => {
      if (!drag || e.pointerId !== drag.id) return;
      setWipe(round(clamp(drag.from + ((e.clientX - drag.x) / drag.w) * 100)));
    });

    const end = (e) => {
      if (!drag || e.pointerId !== drag.id) return;
      drag = null;
      stage.classList.remove('is-dragging');
    };
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
    handle.addEventListener('lostpointercapture', end);

    handle.addEventListener('blur', () => {
      handle.classList.remove('is-pointer');
    });

    handle.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') {
        handle.blur();
        return;
      }
      const to =
        e.key === 'ArrowRight' || e.key === 'ArrowUp'
          ? value() + STEP
          : e.key === 'ArrowLeft' || e.key === 'ArrowDown'
            ? value() - STEP
            : e.key === 'Home'
              ? LO
              : e.key === 'End'
                ? HI
                : null;
      if (to === null) return;
      e.preventDefault();
      handle.classList.remove('is-pointer');
      setWipe(round(clamp(to)));
    });

    setWipe(value());
  }
})();
