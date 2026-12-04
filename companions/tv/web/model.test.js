import test from 'node:test';
import assert from 'node:assert/strict';
import { energyView, temperature, markerState, tvFloors, houseNotices, noticePages } from './model.js';
const now=1_800_000_000_000;
test('TV shows two living levels together, excluding the attic roof',()=>{
 const floors=[{id:'attic',size:[1,1],roof:{},elevation:540},{id:'upstairs',size:[1,1],elevation:270},{id:'ground',size:[1,1],elevation:0}];
 assert.deepEqual(tvFloors({floors}).map(f=>f.id),['ground','upstairs']);assert.equal(floors[0].id,'attic');
});
test('house announcements exclude personal messages and old or invalid events',()=>{
 const good={message:'Le linge est prêt',ts:now};
 assert.deepEqual(houseNotices([],good,now),[good]);
 for(const bad of [{...good,to:'person:someone'},{...good,ts:now-600000},{...good,ts:now+31000},{...good,message:''},{...good,ts:undefined}])assert.deepEqual(houseNotices([],bad,now),[]);
});
test('announcements are recent first, bounded and deduplicated',()=>{
 const notes=Array.from({length:6},(_,i)=>({message:`Message ${i}`,ts:now-i*1000}));
 assert.deepEqual(houseNotices(notes,notes[0],now),notes.slice(0,4));
 assert.deepEqual(houseNotices(notes,null,now+610000),[]);
});
test('long announcements are paged without losing the rest of the message',()=>{
 const message=Array.from({length:70},(_,i)=>`mot${i}`).join(' '), pages=noticePages(message);
 assert.ok(pages.length>1);assert.ok(pages.every(p=>p.length<=140));assert.equal(pages.join(' '),message);
 assert.equal(noticePages('x'.repeat(310)).join(''),'x'.repeat(310));
});
test('wide glyphs are paged by rendered width and available lines',()=>{
 const pages=noticePages('W'.repeat(140),s=>s.length*19,640,2);
 assert.ok(pages.length>1);assert.ok(pages.every(p=>p.split('\n').length<=2));assert.ok(pages.flatMap(p=>p.split('\n')).every(l=>l.length*19<=640));assert.equal(pages.join('').replaceAll('\n',''),'W'.repeat(140));
});
test('active power is not apparent power and maximum gauge retains VA',()=>{
 const e=energyView({meters:[{id:'total',power_w:823,power_ts:now}],live:{value:1250,max:9000,unit:'VA',ts:now},today:{meters:{total:{}},total:{kwh:12,cost:2}}},'total',now);
 assert.equal(e.watts,823); assert.equal(e.supply,1250); assert.equal(e.supplyUnit,'VA'); assert.equal(e.ratio,1250/9000);
});
test('missing rows and stale power are unknown rather than zero',()=>{
 const e=energyView({meters:[{id:'total',power_w:823,power_ts:now-100000}],today:{meters:{},total:{kwh:0,cost:0}}},'total',now);
 assert.equal(e.watts,null); assert.equal(e.cost,null); assert.equal(e.ratio,null);
});
test('temperatures require available device and recent real number',()=>{
 assert.equal(temperature({online:true,state:{temperature:{value:21.5,ts:now}}},'temperature',now),21.5);
 assert.equal(temperature({online:false,state:{temperature:{value:21.5,ts:now}}},'temperature',now),null);
 assert.equal(temperature({online:true,state:{temperature:{value:22,ts:now-1900000}}},'temperature',now),null);
});
test('offline lamps do not shine and unchanged known state stays valid while online',()=>{
 const d={id:'hue:example',online:true,points:[{key:'on',kind:{type:'binary'}},{key:'brightness',access:{write:true}}],state:{on:{value:true,ts:now-10000000},brightness:{value:50}}};
 assert.equal(markerState(d,'a').state,'lit'); assert.equal(markerState(d,'a').level,.5);
 assert.equal(markerState({...d,online:false},'a').state,'off');
});
test('Moli fixtures, groups and semantic on-off use the same rules',()=>{
 const d={id:'test',model:'Luminaire',online:true,points:[{key:'on_off',semantic:'on_off',kind:{type:'binary'}}],state:{on_off:{value:1}}};
 assert.equal(markerState(d,'test').state,'lit'); assert.equal(markerState(d,'test').shines,true);
 assert.equal(markerState({...d,model:'room'},'test').shines,false);
});
test('yesterday cannot be labelled today after server period ends',()=>{
 const e=energyView({today:{from:now-10000,to:now-1,meters:{total:{}},total:{cost:3,kwh:15}}},'total',now);
 assert.equal(e.cost,null); assert.equal(e.kwh,null);
});
