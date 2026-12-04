import {powerPoint,knownDeviceKind,positionPoint,coverOrder} from './vendor/capabilities.js';
export const numeric = x => typeof x === 'number' && Number.isFinite(x) ? x : null;
export const value = (d,k) => d?.state?.[k]?.value;
export function tvFloors(plan){return (plan?.floors??[]).filter(f=>f.size&&!f.roof).sort((a,b)=>(a.elevation??0)-(b.elevation??0)).slice(0,32);}
export function houseNotices(previous,incoming,now=Date.now()){
 const list=[...(incoming?[incoming]:[]),...previous], seen=new Set();
 return list.filter(n=>{
  if(!n||n.to!=null||typeof n.message!=='string'||!n.message.trim()||typeof n.ts!=='number'||n.ts>now+30000||now-n.ts>=600000)return false;
  const key=JSON.stringify([n.ts,n.title,n.message,n.from]);if(seen.has(key))return false;seen.add(key);return true;
 }).sort((a,b)=>b.ts-a.ts).slice(0,4);
}
export function noticePages(message,measure=s=>s.length,width=140,linesPerPage=1){
 const lines=[];let line='';for(const word of message.trim().split(/\s+/)){const candidate=line?`${line} ${word}`:word;if(measure(candidate)<=width){line=candidate;continue;}if(line){lines.push(line);line='';}for(const char of word){if(line&&measure(line+char)>width){lines.push(line);line='';}line+=char;}}if(line)lines.push(line);
 const pages=[];for(let i=0;i<lines.length;i+=linesPerPage)pages.push(lines.slice(i,i+linesPerPage).join('\n'));return pages;
}
const fresh = (ts,now,age) => typeof ts==='number' && ts<=now+30000 && now-ts<age;
export function energyView(e={},meter,now=Date.now()) {
 const m=e.meters?.find(m=>m.id===meter), live=e.live;
 const rows=e.today?.meters??{};
 const hasRows=(e.today?.from??0)<=now&&now<(e.today?.to??Infinity)&&(Object.hasOwn(rows,meter)||(e.meters??[]).some(m=>m.role==='grid'&&Object.hasOwn(rows,m.id)));
 const supply=fresh(live?.ts,now,90000)?numeric(live?.value):null;
 const max=numeric(live?.max);
 return {watts:fresh(m?.power_ts,now,90000)?numeric(m?.power_w):null,
   kwh:hasRows?numeric(e.today?.total?.kwh):null,cost:hasRows?numeric(e.today?.total?.cost):null,
   supply,max,supplyUnit:live?.unit??'',ratio:supply!==null&&max>0?Math.min(1,Math.max(0,supply/max)):null};
}
export function temperature(d,key,now=Date.now()) {
 const s=d?.state?.[key]; return d?.online!==false&&fresh(s?.ts,now,1800000)?numeric(s.value):null;
}
const has=(d,k,w=false)=>d?.points?.some(p=>p.key===k&&(!w||p.access?.write));
const group=d=>d?.model==='room'||d?.model==='zone';
const fixture=d=>d?.model==='Luminaire';
const LIGHTISH=/lumi|lamp|light|spot|plafon|applique|ampoule|globe|suspension|bureau|salon|cuisine|couloir|studio|véranda|veranda|entrée|chambre|toilette|combles|meuble|bulb|ceiling|desk|kitchen|hallway|bedroom|attic|fixture|lounge|éclairage|eclairage|néon|neon|\bleds?\b|veilleuse|guirlande|phare/i;
const NOT_LIGHT=/vmc|ventil|pompe|prise|chauffe|\bfan\b|pump|heater|outlet|socket/i;
export function kindOf(d){
 if(!d)return 'unknown';if(has(d,'progress')&&has(d,'nozzle_temperature'))return 'printer';
 if(has(d,'key',true))return 'tv';if(d.camera)return 'camera';const known=knownDeviceKind(d);if(known)return known;
 if(has(d,'target_temperature'))return 'climate';if(has(d,'playing')&&has(d,'volume'))return 'speaker';
 if(positionPoint(d)||coverOrder(d)||has(d,'percent_control'))return 'cover';
 if(powerPoint(d,false)){if(group(d))return 'group';if(fixture(d))return 'light';const name=d.label?.name||d.native_name||'';
 if(NOT_LIGHT.test(name)||/plug/i.test(d.model??''))return 'plug';
 if(d.id?.startsWith('hue:')||LIGHTISH.test(name)||['brightness','color_temp','color'].some(k=>has(d,k,true)))return 'light';return 'plug';}
 return 'sensor';
}
export function shapeOf(d){const kind=kindOf(d);if(kind==='light'||kind==='group')return fixture(d)||['brightness','color','color_temp'].some(k=>has(d,k))?'lamp':'switch';
 return {plug:'plug',camera:'camera',climate:'climate',tv:'media',speaker:'media'}[kind]??'sensor';}
export function markerState(d,id,all={},seen=new Set()) {
 const shape=shapeOf(d),kind=kindOf(d);let raw=value(d,powerPoint(d,false));
 let on=raw===true||raw==='ON'||raw==='on'||raw===1;
 if(group(d)&&d.members?.length&&!seen.has(id)){seen.add(id);on=d.members.some(id=>{if(seen.has(id))return false;const s=markerState(all[id],id,all,new Set(seen));return ['lit','on'].includes(s.state);});}
 if(shape==='media')on=on||value(d,'playing')===true;
 const shines=kind==='light';
 let state=on?(shape==='lamp'?'lit':'on'):'idle';
 if(shape==='sensor')state=value(d,'smoke')===true||value(d,'water_leak')===true?'alarm':value(d,'contact')===false||value(d,'doorcontact_state')===true||value(d,'occupancy')===true?'open':'idle';
 if(!d||d.online===false)state='off';
 return {id,shape,state,shines,level:Math.max(.15,Math.min(1,(numeric(value(d,'brightness'))??100)/100))};
}
