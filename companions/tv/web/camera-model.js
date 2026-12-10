import {t,locale,translateDocument} from './i18n.js';
const id=/^[a-z][a-z0-9-]{0,23}$/;
const stamp=n=>Number.isSafeInteger(n)&&n>0;
export function cameraItems(feed){
 if(feed?.version!==1||!Array.isArray(feed.items))return [];
 const seen=new Set();return feed.items.slice(0,3).filter(i=>{
  if(!i||!id.test(i.id)||seen.has(i.id)||typeof i.label!=='string'||i.label.length>40||!['live','event'].includes(i.mode))return false;
  if((i.capturedAt!==null&&!stamp(i.capturedAt))||(i.revision!==null&&!stamp(i.revision)))return false;
  if((i.capturedAt===null)!==(i.revision===null))return false;
  seen.add(i.id);return true;
 }).map(i=>({id:i.id,label:i.label,mode:i.mode,capturedAt:i.capturedAt,revision:i.revision,status:i.status}));
}
export function cameraView(item,now=Date.now(),connected=true,imageHealthy=true){
 const at=item.capturedAt,valid=stamp(at)&&at<=now+2000;
 const live=connected&&imageHealthy&&item.mode==='live'&&item.status==='live'&&valid&&now-at<10000;
 let caption=t('tv.image_wait');
 if(live)caption=t('tv.direct');
 else if(valid){
  const date=new Date(at),today=new Date(now).toDateString()===date.toDateString();
  caption=t('tv.image_at',{date:today?'':date.toLocaleDateString(locale(),{day:'2-digit',month:'2-digit'}),time:date.toLocaleTimeString(locale(),{hour:'2-digit',minute:'2-digit'})});
 }
 const status=!connected?t('tv.connection_interrupted'):item.status==='offline'?t('tv.offline'):item.status==='error'?t('tv.connection_unavailable'):item.mode==='event'?t('tv.on_activity'):'';
 return {live,caption,status};
}
