import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { existsSync, rmSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// The dashboard's words live in locales/ at the repository's root: without
// them every text would show its key, so the build refuses to go on.
if (!existsSync(new URL('../locales/fr', import.meta.url))) {
  throw new Error('locales/fr is missing: the dashboard has no words (copy locales/ next to web/)');
}

// `MOLI_URL=http://192.168.1.x:8790 npm run dev` to develop against a live hub.
const target = process.env.MOLI_URL ?? 'http://127.0.0.1:8790';

// `node --test` runs each test file in its own process. Sharing
// node_modules/.vite, they would rewrite the bundles another one is reading
// (ERR_OUTDATED_OPTIMIZED_DEP) or wait for ever: each has its own cache,
// gone with it.
const testCache = process.env.NODE_TEST_CONTEXT && fileURLToPath(new URL(`node_modules/.vite-test/${process.pid}`, import.meta.url));
if (testCache) process.once('exit', () => rmSync(testCache, { recursive: true, force: true }));

// Svelte 5.62 deprecates `class:` and `{@const}`, which still work: some 500
// lines that would bury the warnings worth reading. Every other code is shown.
const quiet = new Set(['class_directive_deprecated', 'const_tag_deprecated']);

export default defineConfig({
  ...(testCache && { cacheDir: testCache }),
  plugins: [svelte({ onwarn: (warning, show) => quiet.has(warning.code) || show(warning) })],
  build: { target: 'es2022', cssCodeSplit: false, reportCompressedSize: true },
  // The catalogues (locales/, at the repository's root) are shared with the server.
  server: { proxy: { '/api': { target, changeOrigin: true }, '/mcp': target }, fs: { allow: ['..'] } },
});
