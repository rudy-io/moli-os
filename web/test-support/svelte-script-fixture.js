import { fileURLToPath } from 'node:url';
import { parse } from 'svelte/compiler';
import { build } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// Since 5.61 a compiled component imports this module, which reads `window` at once.
// These bundles run without a DOM: it is empty, like the one Svelte gives a server.
const INIT = 'svelte/internal/init-operations';
export const withoutDom = () => ({
  name: 'svelte-without-dom', enforce: 'pre',
  resolveId(id) { if (id === INIT) return '\0' + INIT; },
  load(id) { if (id === '\0' + INIT) return ''; },
});

// Exercise production handlers/runes without a DOM; only the test bundle gains
// inspection exports. Browser tests still validate the rendered controls.
export async function scriptFixture(componentPath, exports) {
  const entry = 'virtual:svelte-handler-fixture';
  const result = await build({
    configFile:false, root:fileURLToPath(new URL('../',import.meta.url)), logLevel:'silent',
    plugins:[withoutDom(),{
      name:'svelte-handler-fixture',enforce:'pre',
      resolveId(id) {if(id===entry)return '\0'+id;},
      load(id) {
        if(id!=='\0'+entry)return;
        return `
          import Component from '${componentPath}';
          import { home } from '/src/maison/lib/home.svelte.js';
          import { flushSync } from 'svelte';
          import { effect_root, proxy } from 'svelte/internal/client';
          export { home, flushSync };
          export function mount(input) {
            const props=proxy(input); let component;
            const dispose=effect_root(()=>{component=Component(null,props);});
            flushSync(); return {component,dispose,props};
          }
        `;
      },
      transform(source,id) {
        if(!id.endsWith(componentPath))return;
        const {content}=parse(source,{modern:true}).instance;
        return `<script>${source.slice(content.start,content.end)}\n${exports}\n</script>`;
      },
    },svelte()],
    build:{write:false,minify:false,lib:{entry,formats:['es']},rolldownOptions:{input:entry}},
  });
  const chunk=(Array.isArray(result)?result[0]:result).output.find((entry)=>entry.type==='chunk'&&entry.isEntry);
  return import(`data:text/javascript;base64,${Buffer.from(chunk.code).toString('base64')}`);
}
