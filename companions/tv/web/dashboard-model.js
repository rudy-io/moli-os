import {t,locale,translateDocument} from './i18n.js';
import {numeric,value} from './model.js';
export function gaugeView(watts,price,gauge={}){
 const low=numeric(gauge?.lowWatts),high=numeric(gauge?.highWatts);
 const valid=low!==null&&high!==null&&low>=0&&high>low&&high<=20000;
 const w=numeric(watts),p=numeric(price);
 return {ratio:valid&&w!==null?Math.min(1,Math.max(0,(w-low)/(high-low))):null,
  low:valid?low:null,high:valid?high:null,
  hourCost:w!==null&&w>=0&&p!==null&&p>=0?Math.round(w/1000*p*1e9)/1e9:null,
  band:w===null?t('tv.unknown'):valid&&w<=low?t('tv.idle'):valid&&w>=high?t('tv.high'):t('tv.usual')};
}
export function sceneView(device,home={}){
 if(!device||device.online===false)return {name:t('tv.unavailable'),colors:[],rhythm:false};
 const id=value(device,'scene'),rhythm=value(device,'rhythm')===true;
 if(typeof id==='string'&&id!=='none'){
  const scene=(home.scenes??[]).find(s=>s.id===id);
  return {name:scene?.name||id.replaceAll('-',' '),colors:(scene?.colors??[]).filter(c=>/^#[a-f\d]{6}$/i.test(c)).slice(0,4),rhythm};
 }
 return {name:rhythm?t('tv.rhythm'):t('tv.no_scene'),colors:[],rhythm};
}
export function tvPlanFloor(floor){return {...floor,items:(floor.items??[]).filter(it=>it.kind!=='tree')};}
export function weatherView(device,now=Date.now()){
 const read=key=>{const s=device?.state?.[key];return device?.online!==false&&typeof s?.ts==='number'&&s.ts<=now+30000&&now-s.ts<=7200000?s.value:null;};
 const code=numeric(read('weather_code')),temperature=numeric(read('temperature'));
 let label=t('tv.weather_unavailable'),icon='cloud';
 if(code!==null){
  if(code===0){label=t('tv.clear');icon=read('daylight')===false?'moon':'sun';}
  else if(code<=2){label=t('tv.partly_cloudy');icon='cloud-sun';}
  else if(code===3)label=t('tv.overcast');
  else if(code<=48){label=t('tv.fog');icon='fog';}
  else if(code<=57){label=t('tv.drizzle');icon='rain';}
  else if(code<=67||code===80||code===81||code===82){label=t('tv.rain');icon='rain';}
  else if(code<=77||code===85||code===86){label=t('tv.snow');icon='snow';}
  else{label=t('tv.storm');icon='storm';}
 }
 return {label,icon,temperature};
}
