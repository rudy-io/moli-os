import {WindMap,viewAround,loadLand} from './vendor/windmap.js';
import {t} from './i18n.js';
const NS='http://www.w3.org/2000/svg';
const MAP_MAX_AGE=40*60_000;
export function startSky({get,host}){
 let map=null,view=null,closed=false,mapTimer,planeTimer,planeExpiryTimer,expiryTimer,mapAt=null,lastPlanes=0,planes=[];
 const land=host.querySelector('.sky-land'),air=host.querySelector('.sky-air'),layer=host.querySelector('.sky-planes'),pin=host.querySelector('.sky-home');
 const abort=new AbortController(),still=matchMedia('(prefers-reduced-motion: reduce)').matches;
 const painter=new WindMap(land,air,null,{still,quiet:true});
 const status=document.createElement('span');status.textContent=t('tv.weather_wait');
 status.style.cssText='position:absolute;left:50%;top:45%;transform:translate(-50%,-50%);font-size:12px;color:#c4cbd0';host.append(status);
 const credit=document.createElement('span');credit.textContent='adsb.lol · ODbL 1.0';
 credit.style.cssText='position:absolute;right:5px;bottom:2px;font-size:10px;color:#c4cbd0';host.append(credit);
 function freshness(){
  if(closed)return;
  // The API has no source fetch timestamp. Bound only the last successful TV receipt.
  const age=mapAt===null?Infinity:Date.now()-mapAt,fresh=map!==null&&age>=0&&age<MAP_MAX_AGE;
  land.hidden=!fresh;air.hidden=!fresh;status.hidden=fresh;host.dataset.ready=fresh?'true':map?'stale':'false';
  if(fresh&&!document.hidden)painter.start();else painter.stop();
 }
 function redraw(){if(!map||closed)return;view=viewAround(map,host.clientWidth,host.clientHeight,.51,.5);painter.resize(host.clientWidth,host.clientHeight,view);const first=map.weather?.hours?.[0];if(first)painter.setHour(Math.max(0,(Date.now()-(Date.parse(`${first}:00Z`)-(map.weather.utc_offset_seconds??0)*1000))/3600000));
  const [hx,hy]=map.house??[.5,.5];pin.style.transform=`translate(${(hx-view.x0)/(view.x1-view.x0)*host.clientWidth}px,${(hy-view.y0)/(view.y1-view.y0)*host.clientHeight}px)`;pin.hidden=false;drawPlanes();}
 const icons=new Map();
 function drawPlanes(){
  if(!view||closed)return;const visible=Date.now()-lastPlanes<210000?planes:[],keep=new Set();
  for(const p of visible.slice(0,150)){
   if(typeof p.id!=='string'||!Number.isFinite(p.x)||!Number.isFinite(p.y))continue;
   const x=(p.x-view.x0)/(view.x1-view.x0)*host.clientWidth,y=(p.y-view.y0)/(view.y1-view.y0)*host.clientHeight;
   if(x<0||x>host.clientWidth||y<0||y>host.clientHeight)continue;
   keep.add(p.id);let el=icons.get(p.id);if(!el){el=document.createElement('span');el.className='sky-plane';const svg=document.createElementNS(NS,'svg'),path=document.createElementNS(NS,'path');svg.setAttribute('viewBox','0 0 24 24');path.setAttribute('d','M11 2h2l1 7 8 5v2l-8-2v5l3 2v1l-5-1-5 1v-1l3-2v-5l-8 2v-2l8-5z');svg.append(path);el.append(svg);layer.append(el);icons.set(p.id,el);}
   el.style.transform=`translate(${x}px,${y}px)`;el.firstChild.style.transform=`rotate(${Number.isFinite(p.track)?p.track:0}deg)`;
  }
  for(const [id,el] of icons)if(!keep.has(id)){el.remove();icons.delete(id);}
 }
 async function refreshMap(){try{const next=await get('/api/weather/map');if(closed)return;if(!next?.weather?.hours?.length)throw Error('No map');map=next;painter.setData(map);redraw();mapAt=Date.now();clearTimeout(expiryTimer);expiryTimer=setTimeout(freshness,MAP_MAX_AGE);freshness();
   const l=map.land;if(l&&[l.z,l.x0,l.x1,l.y0,l.y1].every(Number.isInteger)&&l.x1>=l.x0&&l.y1>=l.y0&&(l.x1-l.x0+1)*(l.y1-l.y0+1)<=36){try{const decoded=await loadLand(l,abort.signal);if(!closed)painter.setLand(decoded);}catch{}}
  }catch{freshness();}finally{if(!closed)mapTimer=setTimeout(refreshMap,map?1800000:30000);}}
 async function refreshPlanes(){try{const result=await get('/api/weather/planes');if(closed)return;planes=Array.isArray(result.planes)?result.planes:[];lastPlanes=Date.now();clearTimeout(planeExpiryTimer);planeExpiryTimer=setTimeout(drawPlanes,210000);}catch{}finally{if(!closed){drawPlanes();planeTimer=setTimeout(refreshPlanes,180000);}}}
 const visibility=()=>freshness();document.addEventListener('visibilitychange',visibility);
 freshness();refreshMap();refreshPlanes();
 return ()=>{if(closed)return;closed=true;clearTimeout(mapTimer);clearTimeout(planeTimer);clearTimeout(planeExpiryTimer);clearTimeout(expiryTimer);abort.abort();painter.stop();document.removeEventListener('visibilitychange',visibility);icons.clear();status.remove();credit.remove();};
}
