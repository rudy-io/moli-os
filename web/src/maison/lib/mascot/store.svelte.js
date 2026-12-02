import { MascotActions } from './animation.js';

export const outfits = ['classic', 'christmas'];
export const accents = ['amber', 'blue', 'mint', 'rose'];
export const mascot = $state({ outfit: 'classic', accent: 'amber', revision: 0, appearanceRevision: 0, loaded: false });
export const gestures = new MascotActions();

export function receiveAppearance(value) {
  if (!outfits.includes(value?.outfit) || !accents.includes(value.accent)) return;
  mascot.outfit = value.outfit;
  mascot.accent = value.accent;
  mascot.loaded = true;
  mascot.appearanceRevision++;
}

export async function saveAppearance(change) {
  const revision = mascot.appearanceRevision;
  const response = await fetch('/api/assistant/mascot', {
    method: 'PUT',
    headers: { 'content-type': 'application/json', 'x-moli-origin': 'ui' },
    body: JSON.stringify(change),
  });
  if (response.ok) {
    const value = await response.json();
    // An SSE update received during this request is the newer source of truth.
    if (mascot.appearanceRevision === revision) receiveAppearance(value);
  }
  return response;
}

export function receiveGesture(event) {
  if (!document.hidden && gestures.accept(event, performance.now(), Date.now())) mascot.revision++;
}

export function resetGesture() {
  gestures.reset();
  mascot.revision++;
}
