import {t,locale,translateDocument} from './i18n.js';
import {AvatarTimeline} from './avatar-model.js';
import {drawMascot} from './vendor/mascot/renderer.js';
const labels={listening:[t('tv.listening'),t('tv.your_turn')],thinking:[t('tv.thinking'),t('tv.moment')],preparing:[t('tv.preparing'),t('tv.here')],speaking:[t('tv.speaking'),''],done:[t('tv.done'),'']};
const hiddenEvents=new Set(['voice_connection','voice_reset','mascot_reset','mascot_appearance']);
const gestures={flip:t('tv.flip'),wave:t('tv.wave'),dance:t('tv.dance')};
export function startVoiceAvatar(host){
 const model=new AvatarTimeline(),canvas=host.querySelector('canvas'),ctx=canvas.getContext('2d');
 const title=host.querySelector('.voice-title'),sub=host.querySelector('.voice-subtitle'),tag=host.querySelector('.voice-state');
 const motion=matchMedia('(prefers-reduced-motion: reduce)');
 let raf=0,closed=false,wasVisible=false,phase='',lastFrame=-Infinity;
 canvas.width=1000;canvas.height=620;
 function paint(now){
  raf=0;if(closed||document.hidden)return;
  const v=model.view(now),displayPhase=v.gesture.active?v.gesture.action:v.phase;
  if(v.visible!==wasVisible){host.classList.toggle('visible',v.visible);host.setAttribute('aria-hidden',String(!v.visible));wasVisible=v.visible;}
  host.dataset.outfit=v.outfit;
  if(displayPhase!==phase){
   phase=displayPhase;host.dataset.phase=phase;
   const words=v.gesture.active?[gestures[v.gesture.action],'']:labels[v.phase]??['',''];
   title.textContent=words[0];sub.textContent=words[1];
   tag.textContent=v.gesture.active?'MOLI':phase==='listening'?t('tv.listening_tag'):phase==='thinking'?t('tv.thinking_tag'):phase==='preparing'?t('tv.answer_tag'):phase==='speaking'?t('tv.speaking_tag'):'MOLI';
  }
  if(v.visible&&now-lastFrame>=32){
   drawMascot(ctx,{width:canvas.width,height:canvas.height,phase:v.phase,level:v.level,time:now/1000,
    outfit:v.outfit,accent:v.accent,action:v.gesture.action,progress:v.gesture.progress,reducedMotion:motion.matches,scene:true});
   lastFrame=now;
  }
  if(v.visible)raf=requestAnimationFrame(paint);
 }
 const repaint=()=>{if(raf)cancelAnimationFrame(raf);lastFrame=-Infinity;paint(performance.now());};
 const visibility=()=>{
  if(document.hidden){cancelAnimationFrame(raf);raf=0;model.actions.reset();model.voice.reset(performance.now());}
  else repaint();
 };
 window.moliVoiceEvent=e=>{
  if(closed)return;
  const now=performance.now(),before=phase;
  // Keep lifecycle and appearance in sync without playing hidden speech or gestures.
  if(document.hidden&&!hiddenEvents.has(e?.type))return;
  model.accept(e,now,Date.now());if(raf)cancelAnimationFrame(raf);paint(now);
  if(before!==phase&&Number.isFinite(e.received_at_ms))requestAnimationFrame(()=>{
   if(!closed)console.info(`MoliVoice ${phase} native_to_frame_ms=${Math.max(0,Date.now()-e.received_at_ms)}`);
  });
 };
 motion.addEventListener('change',repaint);document.addEventListener('visibilitychange',visibility);
 return ()=>{closed=true;cancelAnimationFrame(raf);delete window.moliVoiceEvent;motion.removeEventListener('change',repaint);document.removeEventListener('visibilitychange',visibility);host.classList.remove('visible');};
}
