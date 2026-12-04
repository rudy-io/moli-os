export const ACTION_MS = Object.freeze({ flip: 1400, wave: 1800, dance: 2400 });

export class MascotActions {
  seen = new Set();
  current = null;

  accept(event, monotonicNow, wallNow) {
    if (
      event?.type !== 'mascot_action' ||
      !Object.hasOwn(ACTION_MS, event.action) ||
      typeof event.id !== 'string' ||
      !/^[A-Za-z0-9_-]{1,96}$/.test(event.id) ||
      !Number.isSafeInteger(event.ts) ||
      !Number.isFinite(wallNow) ||
      !Number.isFinite(monotonicNow) ||
      Math.abs(wallNow - event.ts) > 5000 ||
      this.seen.has(event.id)
    )
      return false;

    this.seen.add(event.id);
    if (this.seen.size > 128) this.seen.delete(this.seen.values().next().value);
    this.current = { action: event.action, start: monotonicNow };
    return true;
  }

  view(monotonicNow) {
    if (this.current) {
      const { action, start } = this.current;
      const progress = Math.max(0, (monotonicNow - start) / ACTION_MS[action]);
      if (progress < 1) return { action, progress, active: true };
      this.current = null;
    }
    return { action: null, progress: 0, active: false };
  }

  reset() {
    // Keep recent identifiers across live feed gaps so redelivery cannot restart a gesture.
    this.current = null;
  }
}
