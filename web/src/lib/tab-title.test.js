import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

// The browser's tab: « Moli OS », and the assistant's name once the house
// gave it one.
let vite;
let words;
const document = Object.getOwnPropertyDescriptor(globalThis, 'document');

before(async () => {
  globalThis.document = { title: 'Moli OS', documentElement: {} };
  vite = await createServer({
    root: fileURLToPath(new URL('../../', import.meta.url)),
    server: { middlewareMode: true, watch: null, hmr: false },
    logLevel: 'error',
  });
  words = await vite.ssrLoadModule('/src/lib/i18n.svelte.js');
});

after(async () => {
  await vite?.close();
  if (document) Object.defineProperty(globalThis, 'document', document);
  else delete globalThis.document;
});

test('a named assistant follows Moli OS in the tab', () => {
  words.setAssistant('Jarvis');
  assert.equal(globalThis.document.title, 'Moli OS - Jarvis');
});

test('without a name, or named Moli, the tab stays Moli OS', () => {
  words.setAssistant('');
  assert.equal(globalThis.document.title, 'Moli OS');
  words.setAssistant('Jarvis');
  words.setAssistant('Moli');
  assert.equal(globalThis.document.title, 'Moli OS');
});
