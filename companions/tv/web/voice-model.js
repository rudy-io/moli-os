// Audio envelopes are sample-clock data, not animation timers or speech guesses.
export class VoiceTimeline {
 constructor(){this.clips=new Map();this.retired=new Map();this.phase='idle';this.changedAt=0;this.lastAt=0;this.active=null;this.hideAt=0;this.stateTs=0;this.turnTs=0;this.connected=true;}
 retire(key,now){this.retired.set(key,now);while(this.retired.size>32)this.retired.delete(this.retired.keys().next().value);this.clips.delete(key);if(this.active===key)this.active=null;}
 reset(now){for(const key of this.clips.keys())this.retire(key,now);this.active=null;this.phase='idle';this.hideAt=0;this.lastAt=now;}
 accept(e,now){
  if(!e||!Number.isFinite(now))return;
  if(e.type==='voice_connection'){this.connected=e.connected===true;if(!this.connected)this.reset(now);return;}
  if(e.type==='voice_reset'){this.reset(now);return;}
  if(!this.connected)return;
  if(e.type==='voice_state'){
   if(!['idle','listening','thinking','speaking'].includes(e.state)||!Number.isFinite(e.ts)||e.ts<this.stateTs)return;
   this.stateTs=e.ts;this.lastAt=now;this.hideAt=0;
   if(e.state!=='speaking'){
    // Compare only timestamps from the same server clock, never local animation time.
    this.turnTs=e.ts;for(const key of this.clips.keys())this.retire(key,now);
   }
   const playing=this.active!==null&&this.clips.get(this.active)?.start!=null;
   const next=e.state==='speaking'?(playing?'speaking':'preparing'):e.state;
   if(next!==this.phase){
    this.phase=next;this.changedAt=now;
   }
   return;
  }
  if(e.type!=='voice_visual'||typeof e.device!=='string'||typeof e.clip!=='string'||!e.clip||e.clip.length>128||!Number.isFinite(e.ts))return;
  if(!['audio','playing','stopped'].includes(e.phase)||e.ts<this.turnTs)return;
  const key=`${e.device}/${e.clip}`;
  if(this.retired.has(key))return;
  if(e.phase==='stopped'){
   const wasActive=this.active===key;this.retire(key,now);
   if(wasActive&&this.phase!=='thinking'&&this.phase!=='listening'){this.phase='done';this.hideAt=now+700;}
   return;
  }
  if(e.phase==='audio'&&(!Array.isArray(e.levels)||e.levels.length>256||e.levels.some(n=>!Number.isInteger(n)||n<0||n>255)||e.step_ms!==40||!Number.isInteger(e.offset_ms)||e.offset_ms<0||e.offset_ms%40!==0||e.offset_ms+40*e.levels.length>120000))return;
  let clip=this.clips.get(key);
  if(!clip){
   while(this.clips.size>=4){const oldest=[...this.clips.keys()].find(k=>k!==this.active);if(!oldest)return;this.retire(oldest,now);}
   clip={levels:new Map(),start:null,at:now,end:null};this.clips.set(key,clip);
  }
  this.lastAt=now;
  if(e.phase==='audio'){
   for(let i=0;i<e.levels.length;i++)clip.levels.set(e.offset_ms/40+i,e.levels[i]);
   if(e.complete===true)clip.end=e.offset_ms+e.levels.length*40;
  }else if(clip.start===null){
   // Receipt is a local monotonic anchor. Never compare TV/server wall clocks.
   if(this.active&&this.active!==key)this.retire(this.active,now);
   clip.start=now;this.active=key;this.phase='speaking';this.changedAt=now;this.hideAt=0;
  }
 }
 view(now){
  for(const [key,clip] of this.clips)if(now-clip.at>120000)this.retire(key,now);
  if(now-this.lastAt>120000||(this.hideAt&&now>=this.hideAt)){this.reset(now);}
  const clip=this.clips.get(this.active),elapsed=clip?.start!==null&&clip?.start!==undefined?now-clip.start:null;
  let level=0;
  if(elapsed!==null&&elapsed>=0&&(clip.end===null||elapsed<clip.end))level=(clip.levels.get(Math.floor(elapsed/40))??0)/255;
  if(clip&&elapsed>120000){this.retire(this.active,now);this.phase='idle';}
  return {visible:this.phase!=='idle',phase:this.phase,level,age:now-this.changedAt};
 }
}
