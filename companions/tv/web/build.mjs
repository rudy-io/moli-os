import { build } from 'esbuild';
import { mkdir, copyFile } from 'node:fs/promises';
const out = '../app/src/main/assets/tv';
await mkdir(out, {recursive:true});
await build({entryPoints:['main.js'],bundle:true,minify:true,target:'chrome110',outfile:`${out}/app.js`,loader:{'.woff2':'file'},assetNames:'[name]-[hash]'});
await copyFile('index.html', `${out}/index.html`);
await copyFile('style.css', `${out}/style.css`);
for (const [source, name] of [
  ['vendor/LICENSE-moli-os', 'LICENSE-moli-os.txt'],
  ['node_modules/three/LICENSE', 'LICENSE-three.txt'],
  ['node_modules/@fontsource-variable/figtree/LICENSE', 'LICENSE-figtree.txt'],
]) await copyFile(source, `${out}/${name}`);
