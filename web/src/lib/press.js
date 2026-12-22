// The finger is answered when it lands. Chromium gives a touch its `:active`
// only when it lifts (measured on a wall screen: 666 ms for a 600 ms press),
// so what is pressed is marked here (`data-pressed`) and styled in CSS.
const PRESSABLE = 'button, a[href], summary, [role="button"]';
const SEEN = 90; // ms: a quick tap still shows

export function pressable(target) {
  const el = target?.closest?.(PRESSABLE);
  return el && !el.disabled && el.getAttribute('aria-disabled') !== 'true' ? el : null;
}

/** Marks what is under the finger, until it lifts or starts to scroll. */
export function watchPress(root = window, later = setTimeout) {
  const held = new Map();
  const down = (e) => {
    const el = pressable(e.target);
    if (!el) return;
    held.set(e.pointerId, { el, at: e.timeStamp });
    el.setAttribute('data-pressed', '');
  };
  const free = (el) => {
    if (![...held.values()].some((h) => h.el === el)) el.removeAttribute('data-pressed');
  };
  const up = (e) => {
    const h = held.get(e.pointerId);
    if (!h) return;
    held.delete(e.pointerId);
    const left = SEEN - (e.timeStamp - h.at);
    // A scroll is no press: it goes out at once.
    if (e.type === 'pointercancel' || left <= 0) free(h.el);
    else later(() => free(h.el), left);
  };
  const on = { capture: true, passive: true };
  root.addEventListener('pointerdown', down, on);
  for (const name of ['pointerup', 'pointercancel']) root.addEventListener(name, up, on);
  return () => {
    root.removeEventListener('pointerdown', down, on);
    for (const name of ['pointerup', 'pointercancel']) root.removeEventListener(name, up, on);
  };
}
