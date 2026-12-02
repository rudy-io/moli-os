import test from 'node:test';
import assert from 'node:assert/strict';
import {AvatarTimeline} from './avatar-model.js';

const WALL=1795000000000;
const action=(id='one')=>({type:'mascot_action',id,action:'flip',ts:WALL});
test('an idle gesture replaces photos briefly and cannot replay after a feed gap',()=>{
 const model=new AvatarTimeline();assert.equal(model.view(0).visible,false);
 model.accept(action(),10,WALL);assert.equal(model.view(20).visible,true);assert.equal(model.view(20).gesture.action,'flip');
 model.accept({type:'mascot_reset'},100,WALL);assert.equal(model.view(100).visible,false);
 model.accept(action(),110,WALL);assert.equal(model.view(110).visible,false);
 model.accept(action('two'),200,WALL);assert.equal(model.view(1600).visible,false);
});
test('gesture and appearance changes preserve live mouth samples and playback',()=>{
 const model=new AvatarTimeline();
 const clip={type:'voice_visual',device:'voice:test',clip:'sample',ts:WALL,offset_ms:0,step_ms:40,complete:false};
 model.accept({...clip,phase:'audio',levels:[255,0]},0,WALL);
 model.accept({...clip,phase:'playing',levels:[]},0,WALL);
 model.accept(action(),1,WALL);
 model.accept({type:'mascot_appearance',outfit:'classic',accent:'blue'},2,WALL);
 const v=model.view(10);assert.equal(v.phase,'speaking');assert.equal(v.level,1);assert.equal(v.gesture.active,true);assert.equal(v.outfit,'classic');
 assert.equal(model.view(50).level,0);
 model.accept({type:'mascot_reset'},60,WALL);assert.equal(model.view(60).visible,true);assert.equal(model.view(60).phase,'speaking');
 model.accept({...clip,phase:'stopped',levels:[]},100,WALL);assert.equal(model.view(801).visible,false);
});
test('offline satellite still allows a gesture from the mobile, without reviving speech',()=>{
 const model=new AvatarTimeline();model.accept({type:'voice_connection',connected:false},0,WALL);
 model.accept(action(),1,WALL);assert.equal(model.view(10).visible,true);assert.equal(model.view(10).phase,'idle');
 model.accept({type:'voice_state',state:'speaking',ts:WALL},20,WALL);assert.equal(model.view(20).phase,'idle');
});
test('invalid appearance and expired gesture leave the current display alone',()=>{
 const model=new AvatarTimeline();model.accept({type:'mascot_appearance',outfit:'christmas',accent:'rose'},0,WALL);
 model.accept({type:'mascot_appearance',outfit:'https://remote',accent:'blue'},1,WALL);
 model.accept(action(),2,WALL+5001);const v=model.view(3);assert.equal(v.visible,false);assert.equal(v.outfit,'christmas');assert.equal(v.accent,'rose');
});

test('a hidden TV consumes reconnect controls and resumes only fresh speech', async (t)=>{
 const {startVoiceAvatar}=await import('./voice-avatar.js');
 const doc=new EventTarget();doc.hidden=false;
 const motion=new EventTarget();motion.matches=false;
 const canvas={getContext:()=>new Proxy({}, {get:()=>()=>{}})};
 const host={dataset:{},classList:{toggle(){},remove(){}},setAttribute(){},
  querySelector:selector=>selector==='canvas'?canvas:{}};
 const env={document:doc,window:{},matchMedia:()=>motion,requestAnimationFrame:()=>1,cancelAnimationFrame:()=>{}};
 for(const [key,value] of Object.entries(env)){
  const previous=Object.getOwnPropertyDescriptor(globalThis,key);
  Object.defineProperty(globalThis,key,{value,configurable:true});
  t.after(()=>previous?Object.defineProperty(globalThis,key,previous):delete globalThis[key]);
 }
 const stop=startVoiceAvatar(host);
 try{
  const send=window.moliVoiceEvent;
  send({type:'voice_connection',connected:false});
  doc.hidden=true;doc.dispatchEvent(new Event('visibilitychange'));
  send({type:'voice_connection',connected:true});
  send({type:'voice_reset'});send({type:'mascot_reset'});
  send({type:'voice_state',state:'speaking',ts:2});
  send({type:'mascot_action',id:'hidden',action:'flip',ts:Date.now()});
  doc.hidden=false;doc.dispatchEvent(new Event('visibilitychange'));
  assert.equal(host.dataset.phase,'idle');
  send({type:'voice_state',state:'listening',ts:3});
  assert.equal(host.dataset.phase,'listening');
 }finally{stop();}
});
