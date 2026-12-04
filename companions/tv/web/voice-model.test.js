import test from 'node:test';
import assert from 'node:assert/strict';
import {VoiceTimeline} from './voice-model.js';
const state=(state,ts=1000)=>({type:'voice_state',state,ts,received_at_ms:ts});
const packet=(phase,extra={})=>({type:'voice_visual',device:'voice:test',clip:'clip1',phase,ts:1000,offset_ms:0,step_ms:40,levels:[],complete:false,...extra});
test('listening appears immediately; preparing speech does not fake mouth movement',()=>{
 const v=new VoiceTimeline();v.accept(state('listening'),0);assert.equal(v.view(0).phase,'listening');
 v.accept(state('thinking',2000),1000);assert.equal(v.view(1000).phase,'thinking');
 v.accept(state('speaking',3000),2000);assert.equal(v.view(2000).phase,'preparing');assert.equal(v.view(2000).level,0);
});
test('mouth follows actual sample clock only after playback starts and closes in silence',()=>{
 const v=new VoiceTimeline();v.accept(packet('audio',{levels:[0,255,128,0],complete:true}),0);
 assert.equal(v.view(0).visible,false);
 v.accept(packet('playing',{ts:1100,received_at_ms:1110}),100);
 assert.equal(v.view(100).level,0);assert.equal(v.view(140).level,1);assert.equal(v.view(180).level,128/255);
 assert.equal(v.view(220).level,0);assert.equal(v.view(600).level,0);
});
test('late frames cannot reopen stopped clip; disconnect removes overlay',()=>{
 const v=new VoiceTimeline();v.accept(packet('playing'),0);v.accept(packet('stopped'),40);
 v.accept(packet('audio',{levels:[255]}),80);v.accept(packet('playing'),100);
 assert.equal(v.view(100).level,0);assert.equal(v.view(1000).visible,false);
 v.accept(state('listening'),1100);v.accept({type:'voice_connection',connected:false},1200);
 assert.equal(v.view(1200).visible,false);
 v.accept(packet('playing',{clip:'late'}),1250);assert.equal(v.view(1250).visible,false);
 v.accept({type:'voice_connection',connected:true},1300);v.accept(state('listening',3000),1350);assert.equal(v.view(1350).visible,true);
});
test('new turn fences an old clip and missing events time out',()=>{
 const v=new VoiceTimeline();v.accept(packet('playing'),0);v.accept(state('listening',2000),300);
 v.accept(packet('audio',{levels:[255]}),400);assert.equal(v.view(400).level,0);
 assert.equal(v.view(121000).visible,false);
});
test('chunks can precede start, arrive late or omit silence without shifting audio',()=>{
 const v=new VoiceTimeline();v.accept(packet('audio',{offset_ms:80,levels:[128,255]}),0);
 v.accept(packet('playing'),100);assert.equal(v.view(140).level,0);assert.equal(v.view(180).level,128/255);
 v.accept(packet('audio',{offset_ms:0,levels:[255,0]}),200);assert.equal(v.view(220).level,1);
});
test('invalid envelopes and unbounded clips are rejected',()=>{
 const v=new VoiceTimeline();v.accept(packet('audio',{levels:[NaN,999],step_ms:1}),0);
 v.accept(packet('playing'),10);assert.equal(v.view(10).level,0);
 for(let i=0;i<100;i++)v.accept(packet('audio',{clip:`c${i}`,levels:[100]}),i+20);
 assert.ok(v.clips.size<=4);
});
test('late speaking state preserves actual playback and its sample clock',()=>{
 const v=new VoiceTimeline();v.accept(packet('audio',{levels:[255,128,0]}),0);
 v.accept(packet('playing',{ts:1100}),100);v.accept(state('speaking',1200),120);
 assert.equal(v.view(140).phase,'speaking');assert.equal(v.view(140).level,128/255);
 assert.equal(v.clips.get(v.active).start,100);
});
test('new server turn rejects old known and unknown audio irrespective of local clock offset',()=>{
 for(const offset of [0,1800000000000]){
  const v=new VoiceTimeline();v.accept(packet('audio',{clip:'known',ts:offset+1400,levels:[255]}),10);
  v.accept(state('listening',offset+2000),20);
  for(const clip of ['known','unknown']){
   v.accept(packet('audio',{clip,ts:offset+1500,levels:[255]}),30);
   v.accept(packet('playing',{clip,ts:offset+1600}),40);
  }
  assert.equal(v.view(40).phase,'listening');assert.equal(v.view(40).level,0);assert.equal(v.clips.size,0);
  v.accept(state('thinking',offset+2100),50);
  v.accept(packet('audio',{clip:'before-thinking',ts:offset+2050,levels:[255]}),55);
  v.accept(packet('playing',{clip:'before-thinking',ts:offset+2075}),56);
  assert.equal(v.view(56).phase,'thinking');assert.equal(v.clips.size,0);
  v.accept(packet('audio',{clip:'new',ts:offset+2200,levels:[255,0]}),60);
  v.accept(state('speaking',offset+2400),70);
  v.accept(packet('playing',{clip:'new',ts:offset+2300}),80);
  assert.equal(v.view(80).phase,'speaking');assert.equal(v.view(80).level,1);
 }
});
test('idle fences pending audio even while already idle, and terminal clip memory stays bounded',()=>{
 const v=new VoiceTimeline();v.accept(state('idle',1000),0);
 v.accept(packet('audio',{clip:'queued',ts:1100,levels:[255]}),10);
 v.accept(state('idle',1200),20);assert.equal(v.clips.size,0);
 v.accept(packet('playing',{clip:'queued',ts:1150}),30);
 assert.equal(v.view(30).phase,'idle');
 for(let i=0;i<100;i++)v.accept(packet('stopped',{clip:`done-${i}`,ts:1300+i}),40+i);
 assert.ok(v.retired.size<=32);
 v.accept(packet('audio',{clip:'queued',ts:1100,levels:[255]}),200);
 v.accept(packet('playing',{clip:'queued',ts:1150}),210);
 assert.equal(v.view(210).visible,false);
});
test('local snapshot reset never imports the TV clock into server fences',()=>{
 for(const skew of [-20000,20000]){
  const server=1800000000000,v=new VoiceTimeline();
  v.accept(state('listening',server-2000),0);
  v.accept(packet('audio',{clip:'old',ts:server-1000,levels:[255]}),10);
  v.accept(packet('playing',{clip:'old',ts:server-500}),20);
  v.accept({type:'voice_reset',received_at_ms:server+skew},30);
  assert.equal(v.view(30).visible,false);assert.equal(v.clips.size,0);
  assert.equal(v.stateTs,server-2000);assert.equal(v.turnTs,server-2000);
  v.accept(state('listening',server+1000),40);assert.equal(v.view(40).phase,'listening');
  v.accept(packet('audio',{clip:'new',ts:server+1500,levels:[255]}),50);
  v.accept(packet('playing',{clip:'new',ts:server+2000}),60);
  assert.equal(v.view(60).phase,'speaking');assert.equal(v.view(60).level,1);
  const freshPage=new VoiceTimeline();freshPage.accept({type:'voice_reset',received_at_ms:server+skew},0);
  assert.equal(freshPage.stateTs,0);assert.equal(freshPage.turnTs,0);
  freshPage.accept(state('listening',server+1000),10);assert.equal(freshPage.view(10).phase,'listening');
 }
});
