import {t,locale,translateDocument} from './i18n.js';
import {installDemo} from './demo.js';
if(new URLSearchParams(location.search).get('demo')==='1')installDemo();
import '@fontsource-variable/figtree';
import {mount} from './vendor/scene3d.js';
import {SKINS} from './vendor/skins.js';
import {startPhotos} from './photos.js';
import {startCameras} from './cameras.js';
import {startVoiceAvatar} from './voice-avatar.js';
import {startSky} from './sky.js';
import {gaugeView,sceneView,tvPlanFloor,weatherView} from './dashboard-model.js';
import {energyView,temperature,markerState,shapeOf,numeric,value,tvFloors,houseNotices,noticePages} from './model.js';
const $=id=>document.getElementById(id), put=(id,t)=>$(id).textContent=t;
const fmt=(v,n=0)=>v===null||v===undefined?'—':v.toLocaleString(locale(),{minimumFractionDigits:n,maximumFractionDigits:n});
const svgNS='http://www.w3.org/2000/svg';
function size(){ $('screen').style.transform=`scale(${Math.min(innerWidth/1920,innerHeight/1080)})`; }
addEventListener('resize',size);size();
function clock(){put('clock',new Date().toLocaleTimeString(locale(),{hour:'2-digit',minute:'2-digit'}));put('date',new Date().toLocaleDateString(locale(),{weekday:'long',day:'numeric',month:'long'}));}
translateDocument();clock();const clockTimer=setInterval(clock,1000);
let config,home={},plan,scenes=[],levels=[],devices={},energy={},series={},updated=0,energyAt=0,seriesAt=0,stopped=false,timer,startTimer,viewTimer,floorTimer,allLevels=[],floorPage=0;
let notices=[],noticeConnected=false,noticeIndex=0,noticeTimer,noticeRetry;
const requests=new Set();
async function get(path){const c=new AbortController();requests.add(c);const timeout=setTimeout(()=>c.abort(),6000);try{const r=await fetch(path,{signal:c.signal,cache:'no-store'});if(!r.ok)throw Error(`HTTP ${r.status}`);return await r.json();}finally{clearTimeout(timeout);requests.delete(c);}}
const skin={...SKINS.nuit,bg:'#161a22',wall3d:'#727787',wall:'#424b5d',glowStrength:.88,
 palette:{...SKINS.nuit.palette,wood:'#78634d',fabric:'#5b6475',soft:'#8d94a2',metal:'#8f98a8'},
 rooms:{...SKINS.nuit.rooms,living:'#353b49',kitchen:'#3d4149',office:'#343d49',bedroom:'#373c4a',bath:'#32434c',hall:'#303745',veranda:'#303f38'}};
function houseUnavailable(){const failed=scenes;scenes=[];for(const s of failed)try{s.dispose();}catch(e){console.warn('Scene cleanup failed',e.message);}$('house').replaceChildren();$('house-error').hidden=false;put('house-error',t('tv.scene_unavailable'));put('lights-caption','');}
function paintScene(){if(!scenes.length)return;try{
 const stale=Date.now()-updated>45000;
 const placed=new Set(levels.flatMap(f=>(f.devices??[]).map(p=>p.id)));
 const fixtureMembers=new Set(Object.values(devices).filter(d=>d.model==='Luminaire'&&placed.has(d.id)).flatMap(d=>d.members??[]));
 const states=levels.flatMap(f=>(f.devices??[]).map(p=>{const s=markerState(stale?null:devices[p.id],p.id,devices);if(fixtureMembers.has(p.id)){s.shines=false;s.hidden=true;}return s;}));
 scenes.forEach((scene,i)=>scene.update({skin,floorId:levels[i].id,devices:states}));
 const lit=states.filter(s=>s.shines&&(s.state==='lit'||s.state==='on')).length;
 put('lights-caption',stale?t('tv.lights_unavailable'):t('tv.lights',{count:lit}));
 }catch(e){console.warn('Scene update failed',e.message);houseUnavailable();}
}
function readings(){const now=Date.now(),e=energyView(now-energyAt<45000?energy:{},config.powerMeter,now),g=gaugeView(e.watts,now-energyAt<45000?energy.price_now:null,config.energyGauge);
 $('watts').replaceChildren(document.createTextNode(e.watts===null?'—':fmt(e.watts>=1000?e.watts/1000:e.watts,e.watts>=1000?2:0)));
 if(e.watts!==null){const u=document.createElement('small');u.textContent=e.watts>=1000?'kW':'W';$('watts').append(u);}
 $('dial-fill').style.strokeDasharray=`${g.ratio===null?0:g.ratio*100} 100`;
 $('dial-fill').style.stroke=g.band===t('tv.high')?'#ee865c':'#f5ae4c';
 put('supply',g.low===null?t('tv.reference_wait'):t('tv.references',{low:fmt(g.low),high:fmt(g.high/1000,1)}));
 put('cost',e.cost===null?'—':`${fmt(e.cost,2)} ${energy.currency??'€'}`);
 put('kwh',e.kwh===null?'—':`${fmt(e.kwh,1)} kWh`);
 put('yesterday',now-energyAt<45000&&numeric(energy.yesterday?.total?.cost)!==null?`${fmt(energy.yesterday.total.cost,2)} ${energy.currency??'€'}`:'—');
 put('tariff',g.hourCost===null?t('tv.cost_unavailable'):t('tv.hour_cost',{cost:fmt(g.hourCost,2),currency:energy.currency??'€'}));
 $('tariff').title=t('tv.cost_help');
 const d=now-updated<45000?devices:{};
 for(const side of ['indoor','outdoor']){const c=config[side]; const t=temperature(d[c.device],c.point,now);put(side,t===null?'—':`${fmt(t,1)}°`);put(`${side}-label`,c.label);}
 const climate=home.favorites?.climate?.find(c=>c.sensor===`${config.indoor.device}/${config.indoor.point}`);
 const pair=climate?.setpoint?.split('/');const target=pair?numeric(value(d[pair[0]],pair[1])):null;
 put('target',target!==null?t('tv.target',{value:fmt(target,1)}):t('tv.temperature_inside'));
 put('connection',now-updated<45000?t('tv.live_home'):t('tv.data_unavailable'));
 put('refresh',updated?t('tv.last_reading',{time:new Date(updated).toLocaleTimeString(locale())}):t('tv.readings_wait'));
 const sceneDevice=Object.values(d).find(x=>x.id==='scenes:maison'||x.model==='Scènes'),scene=sceneView(sceneDevice,home);
 put('scene-name',scene.name);$('scene-colors').replaceChildren();for(const color of scene.colors){const dot=document.createElement('i');dot.style.background=color;$('scene-colors').append(dot);}
 $('scene-card').dataset.rhythm=String(scene.rhythm);
 const weather=weatherView(d[home.outdoor?.weather],now);put('weather-temp',weather.temperature===null?'—':`${fmt(weather.temperature)}°`);put('weather-label',weather.label);$('weather-icon').dataset.kind=weather.icon;
 const meters=now-energyAt<45000?(energy.meters??[]).filter(m=>['circuit','appliance'].includes(m.role)&&!m.estimated&&numeric(m.power_w)!==null&&now-m.power_ts<90000&&m.power_w>1).sort((a,b)=>b.power_w-a.power_w).slice(0,4):[];
 $('circuits').replaceChildren();for(const m of meters){const row=document.createElement('div'),name=document.createElement('span'),watts=document.createElement('strong'),bar=document.createElement('div'),fill=document.createElement('i');name.textContent=m.name;watts.textContent=`${fmt(m.power_w)} W`;bar.className='mini-bar';fill.style.width=`${Math.min(100,m.power_w/Math.max(e.watts??m.power_w,1)*100)}%`;bar.append(fill);row.append(name,watts,bar);$('circuits').append(row);}
 paintScene();
}
function chart(){if(Date.now()-seriesAt>360000||!(energy.today?.from<=Date.now()&&Date.now()<energy.today?.to)){$('chart').replaceChildren();return;}const rows=(series.buckets??[]).filter(b=>b.start>=energy.today?.from&&b.start<energy.today?.to);
 const values=rows.map(b=>numeric(b.meters?.[config.powerMeter]?.kwh));const max=Math.max(.1,...values.filter(x=>x!==null));
 $('chart').replaceChildren();for(let i=0;i<rows.length;i++){if(values[i]===null)continue;const h=values[i]/max*92;const hour=(rows[i].start-energy.today.from)/3600000;const rect=document.createElementNS(svgNS,'rect');rect.setAttribute('x',hour*25+3);rect.setAttribute('y',100-h);rect.setAttribute('width',17);rect.setAttribute('height',h);rect.setAttribute('rx',4);rect.setAttribute('fill',i===rows.length-1?'#f5ae4c':'#7e9dff');rect.setAttribute('opacity',i===rows.length-1?'1':'.65');$('chart').append(rect);}}
async function refresh(){if(stopped)return;await Promise.allSettled([
 get('/api/devices').then(d=>{devices=Object.fromEntries(d.devices.map(x=>[x.id,x]));updated=Date.now();}),
 get('/api/energy').then(e=>{energy=e;if(!config.powerMeter)config.powerMeter=(e.meters??[]).find(m=>m.role==='total'||m.role==='grid')?.id??'';energyAt=Date.now();}),
 ...(Date.now()-seriesAt>180000?[get('/api/energy/series?step=hour').then(s=>{series=s;seriesAt=Date.now();})]:[])
]);if(stopped)return;try{readings();chart();}catch(e){console.warn('Display update failed',e.message);}finally{timer=setTimeout(refresh,10000);}}
async function loadHouse(){if(stopped)return;try{[plan,home]=await Promise.all([get('/api/plan'),get('/api/home')]);}catch(e){if(stopped)return;$('house-error').hidden=false;put('house-error',t('tv.house_wait'));startTimer=setTimeout(loadHouse,15000);return;}if(stopped)return;
 try{allLevels=tvFloors(plan).map(tvPlanFloor);if(!allLevels.length)throw Error('No living floors');showFloors();if(allLevels.length>2)floorTimer=setInterval(()=>{floorPage=floorPage+2<allLevels.length?floorPage+2:0;showFloors();},45000);
 }catch(e){console.warn('Scene unavailable',e.message);houseUnavailable();}}
function showFloors(){
 for(const scene of scenes)scene.dispose();scenes=[];
 levels=allLevels.slice(floorPage,floorPage+2);
 for(let i=0;i<2;i++){
  const key=i?'b':'a',host=$(`level-${key}`),floor=levels[i];host.replaceChildren();host.hidden=!floor;put(`level-${key}-name`,floor?.name??'');
  if(!floor)continue;
  const single={...plan,floors:[{...floor,elevation:0,offset:[0,0]}]};
  scenes.push(mount(host,{plan:single,onTap:()=>{},shapeOf:id=>shapeOf(devices[id]),ambient:true,cameraPadding:1.12}));
 }
 paintScene();$('house-error').hidden=true;
}
const noticeCanvas=document.createElement('canvas').getContext('2d');
function paintNotice(){notices=houseNotices(notices,null);noticeCanvas.font=getComputedStyle($('notice-message')).font;const slides=notices.flatMap(n=>{const pages=noticePages(n.message,s=>noticeCanvas.measureText(s).width,Math.max(100,$('notice-message').clientWidth-4),2);return pages.map((text,i)=>({n,text,page:i+1,total:pages.length}));});const slide=slides[noticeIndex%Math.max(1,slides.length)],n=slide?.n;
 put('notice-meta',noticeConnected?(n?`${new Date(n.ts).toLocaleTimeString(locale(),{hour:'2-digit',minute:'2-digit'})}${slide.total>1?` · ${slide.page}/${slide.total}`:''}`:t('tv.live')):t('tv.reconnecting'));
 put('notice-title',n?(n.title||t('tv.house_message')):(noticeConnected?t('tv.no_announcements'):t('tv.news')));
 put('notice-message',n?slide.text:(noticeConnected?t('tv.next_messages'):t('tv.feed_connecting')));
}
async function refreshNotices(){if(stopped)return;try{const feed=await get('/notices.json');if(stopped)return;noticeConnected=feed.connected===true;const accepted=houseNotices(feed.notices??[],null);if(accepted[0]&&!notices.some(n=>n.ts===accepted[0].ts&&n.title===accepted[0].title&&n.message===accepted[0].message&&n.from===accepted[0].from))noticeIndex=0;notices=accepted;paintNotice();}catch(e){noticeConnected=false;if(!stopped)paintNotice();}finally{if(!stopped)noticeRetry=setTimeout(refreshNotices,2000);}}
function connectNotices(){refreshNotices();noticeTimer=setInterval(()=>{noticeIndex++;paintNotice();},12000);}
let stopPhotos=()=>{},stopCameras=()=>{};
async function start(){try{config=await get('/config.json');if(stopped)return;
 $('screen').classList.toggle('has-cameras',config.cameras===true);$('cameras').hidden=config.cameras!==true;
 if(config.cameras===true)stopCameras=startCameras({host:$('cameras')});
 stopPhotos=startPhotos({get,host:$('photos'),empty:$('photo-empty')});
 refresh();loadHouse();viewTimer=setInterval(()=>{readings();chart();},5000);}catch(e){put('connection',t('tv.moli_unavailable'));startTimer=setTimeout(start,15000);}}
const stopVoice=startVoiceAvatar($('voice-overlay'));
const stopSky=startSky({get,host:$('sky-map')});
connectNotices();start();
document.fonts.ready.then(()=>{if(!stopped)paintNotice();});
function stop(){if(stopped)return;stopped=true;stopVoice();stopSky();stopPhotos();stopCameras();clearTimeout(timer);clearTimeout(startTimer);clearTimeout(noticeRetry);clearInterval(viewTimer);clearInterval(floorTimer);clearInterval(clockTimer);clearInterval(noticeTimer);requests.forEach(c=>c.abort());for(const s of scenes)s.dispose();}
addEventListener('pagehide',stop);
// Native host calls stop before destroying the view; no JavaScript/native command bridge.
window.moliStop=stop;
