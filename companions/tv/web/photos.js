import {t,locale,translateDocument} from './i18n.js';
import {choosePhotoLayout} from './photo-layout.js';

export function startPhotos({get,host,empty}){
 let closed=false,timer,cleanup,front=0,at=0,round=0,urls=[];
 const stages=[document.createElement('div'),document.createElement('div')];
 stages.forEach(s=>{s.className='photo-composition';host.append(s);});
 const load=src=>new Promise((resolve,reject)=>{const img=new Image();const deadline=setTimeout(()=>reject(Error('Photo timeout')),8000);img.onload=()=>{clearTimeout(deadline);resolve({src,width:img.naturalWidth,height:img.naturalHeight,img});};img.onerror=()=>{clearTimeout(deadline);reject(Error('Photo unavailable'));};img.src=src;});
 async function show(){if(closed)return;try{
  {const feed=await get('/photos.json');const next=[...new Set(feed.photos??[])];if(next.join('\n')!==urls.join('\n'))at=0;urls=next;}if(closed)return;
  if(!urls.length){clearTimeout(cleanup);stages.forEach(s=>{s.replaceChildren();s.classList.remove('visible');});host.dataset.count='0';empty.hidden=false;empty.querySelector('p').textContent=t('tv.next_photos');timer=setTimeout(show,15000);return;}
  const wanted=Math.min([2,1,3,2,3,1][round%6],urls.length),selected=Array.from({length:wanted},(_,i)=>urls[(at+i)%urls.length]);
  const results=await Promise.allSettled(selected.map(load));if(closed)return;
  const images=results.filter(r=>r.status==='fulfilled').map(r=>r.value);if(!images.length)throw Error('No photo loaded');
  const layout=choosePhotoLayout(images,Math.max(1,(host.clientWidth||1152)-32),Math.max(1,(host.clientHeight||1080)-88));const stage=stages[front];stage.replaceChildren();stage.dataset.layout=layout.kind;
  for(const f of layout.frames){const figure=document.createElement('figure');figure.style.cssText=`left:${f.x}px;top:${f.y}px;width:${f.w}px;height:${f.h}px`;f.photo.img.alt='';figure.append(f.photo.img);stage.append(figure);}
  // Keep the previous composition until every next image has loaded.
  stages.forEach(s=>s.classList.toggle('visible',s===stage));empty.hidden=true;host.dataset.count=String(images.length);
  const old=stages[1-front];clearTimeout(cleanup);cleanup=setTimeout(()=>old.replaceChildren(),2700);
  front=1-front;at=(at+wanted)%urls.length;round++;timer=setTimeout(show,45000);
 }catch(e){if(!closed){at=urls.length?(at+1)%urls.length:0;round=0;timer=setTimeout(show,10000);}}}
 show();return ()=>{closed=true;clearTimeout(timer);clearTimeout(cleanup);stages.forEach(s=>s.remove());};
}
