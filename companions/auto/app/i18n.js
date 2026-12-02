import fr from '../../../locales/fr/auto.json';
import en from '../../../locales/en/auto.json';
let language='fr';
export function locale(lang){language=lang==='en'?'en':'fr';document.documentElement.lang=language;}
export const t=key=>(language==='en'?en:fr)[key]??key;
export const lang=()=>language;
