import fr from './locales/fr.json' with {type:'json'};
import en from './locales/en.json' with {type:'json'};
const language=typeof document==='undefined'?'fr':(new URLSearchParams(globalThis.location?.search??'').get('lang')??navigator.language??'en').slice(0,2);
export const locale=()=>language==='fr'?'fr-FR':'en-GB';
export function t(key,values={}){return ((language==='fr'?fr:en)[key]??fr[key]??key).replace(/\{(\w+)\}/g,(_,name)=>String(values[name]??''));}
export function translateDocument(){
 document.documentElement.lang=language==='fr'?'fr':'en';
 const keys=new Map(Object.entries(fr).map(([key,value])=>[value,key]));
 const walk=document.createTreeWalker(document.body,NodeFilter.SHOW_TEXT);
 let node;while((node=walk.nextNode())){const key=keys.get(node.textContent.trim());if(key)node.textContent=t(key);}
 for(const el of document.querySelectorAll('[aria-label]')){const key=keys.get(el.getAttribute('aria-label'));if(key)el.setAttribute('aria-label',t(key));}
 document.title='Moli · '+t('tv.house');
}
