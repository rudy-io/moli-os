import test from 'node:test';
import assert from 'node:assert/strict';

test('a delayed preference PUT cannot replace a newer appearance received over SSE', async (t) => {
  // The rune tracks properties in Svelte; plain objects suffice to exercise request ordering.
  globalThis.$state = (value) => value;
  const { saveAppearance, receiveAppearance, mascot } = await import('./store.svelte.js');
  delete globalThis.$state;
  const classic = { outfit: 'classic', accent: 'amber' };
  const blue = { ...classic, accent: 'blue' };
  const rose = { ...classic, accent: 'rose' };
  receiveAppearance(classic);

  let finish;
  t.mock.method(globalThis, 'fetch', () => new Promise((resolve) => { finish = resolve; }));
  const saving = saveAppearance({ accent: 'blue' });
  receiveAppearance(blue);
  receiveAppearance(rose);
  finish(Response.json(blue));
  await saving;
  assert.equal(mascot.accent, 'rose');

  const savingWithoutLiveFeed = saveAppearance({ accent: 'blue' });
  finish(Response.json(blue));
  await savingWithoutLiveFeed;
  assert.equal(mascot.accent, 'blue');
});
