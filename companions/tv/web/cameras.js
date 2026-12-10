import {t,locale,translateDocument} from './i18n.js';
import {cameraItems,cameraView} from './camera-model.js';

export function startCameras({host}){
 let stopped=false,timer,connected=false,generation=0;const tiles=new Map(),requests=new Set();
 const pending=document.createElement('p');pending.className='camera-pending';pending.textContent=t('tv.camera_connecting');host.append(pending);
 const element=(tag,cls)=>{const node=document.createElement(tag);node.className=cls;return node;};
 function tile(item){
  let t=tiles.get(item.id);if(t)return t;
  const panel=element('section','camera-tile'),picture=element('div','camera-picture'),img=element('img',''),empty=element('span','camera-empty');
  img.alt=item.label;empty.textContent=t('tv.camera_next');picture.append(img,empty);
  const footer=element('div','camera-footer'),head=element('div','camera-heading'),label=element('strong',''),status=element('span','camera-status'),time=element('span','camera-time');
  label.textContent=item.label;head.append(label,status);footer.append(head,time);panel.append(picture,footer);host.append(panel);
  t={panel,img,empty,status,time,item,loaded:null,url:null,failed:false};tiles.set(item.id,t);return t;
 }
 function paint(){for(const t of tiles.values()){
  const view=cameraView({...t.item,capturedAt:t.loaded?.capturedAt??null},Date.now(),connected,!t.failed&&t.loaded?.revision===t.item.revision);
  t.time.textContent=view.caption;t.status.textContent=view.status;t.panel.classList.toggle('camera-live',view.live);
  t.empty.hidden=!!t.loaded;
 }}
 async function request(path,blob=false){
  const c=new AbortController();requests.add(c);const timeout=setTimeout(()=>c.abort(),4000);
  try{const r=await fetch(path,{signal:c.signal,cache:'no-store'});if(!r.ok)throw Error('Camera unavailable');return blob?await r.blob():await r.json();}
  finally{clearTimeout(timeout);requests.delete(c);}
 }
 async function picture(t,item,run){
  if(item.revision===null||t.loaded?.revision===item.revision)return;
  let url;
  try{
   const blob=await request(`/camera-images/${item.id}.jpg?revision=${item.revision}`,true);
   if(stopped||document.hidden||run!==generation)return;if(blob.type!=='image/jpeg'||blob.size>2097152)throw Error('Invalid camera image');
   url=URL.createObjectURL(blob);const img=new Image();
   await new Promise((resolve,reject)=>{const timeout=setTimeout(()=>reject(Error('Camera image timeout')),3000);img.onload=()=>{clearTimeout(timeout);resolve();};img.onerror=()=>{clearTimeout(timeout);reject(Error('Camera image unavailable'));};img.src=url;});
   if(stopped||document.hidden||run!==generation)return;
   t.img.src=url;if(t.url)URL.revokeObjectURL(t.url);t.url=url;url=null;t.loaded=item;t.failed=false;paint();
  }catch{if(!stopped&&run===generation){t.failed=true;paint();}}finally{if(url)URL.revokeObjectURL(url);}
 }
 async function tick(){
  if(stopped||document.hidden)return;
  const run=generation;
  try{
   const feed=await request('/camera-feed.json');if(stopped||document.hidden||run!==generation)return;
   const items=cameraItems(feed);if(!items.length)throw Error('Camera feed unavailable');connected=true;
   pending.hidden=true;
   const ids=new Set(items.map(i=>i.id));for(const [id,t] of tiles)if(!ids.has(id)){t.item={...t.item,status:'offline'};t.failed=true;}
   await Promise.all(items.map(async item=>{const t=tile(item);t.item=item;await picture(t,item,run);}));
  }catch{if(run===generation){connected=false;pending.textContent=t('tv.camera_unavailable');}}
  finally{if(!stopped&&!document.hidden&&run===generation){paint();timer=setTimeout(tick,1000);}}
 }
 function visibility(){generation++;clearTimeout(timer);requests.forEach(c=>c.abort());connected=false;paint();if(!document.hidden)tick();}
 document.addEventListener('visibilitychange',visibility);tick();
 const ageTimer=setInterval(()=>{if(!document.hidden)paint();},1000);
 return ()=>{stopped=true;clearTimeout(timer);clearInterval(ageTimer);requests.forEach(c=>c.abort());document.removeEventListener('visibilitychange',visibility);for(const t of tiles.values())if(t.url)URL.revokeObjectURL(t.url);};
}
