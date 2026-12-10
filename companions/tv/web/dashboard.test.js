import test from 'node:test';
import assert from 'node:assert/strict';
import {gaugeView,sceneView,tvPlanFloor,weatherView} from './dashboard-model.js';
import {startSky} from './sky.js';
import {WindMap} from './vendor/windmap.js';
test('gauge uses active watts and historical bounds; tariffs change cost, not scale',()=>{
 const g={lowWatts:400,highWatts:2200};
 assert.deepEqual(gaugeView(1300,.172103,g),{ratio:.5,low:400,high:2200,hourCost:.2237339,band:'habituelle'});
 assert.equal(gaugeView(400,.13717,g).ratio,0);assert.equal(gaugeView(2200,.13717,g).ratio,1);
 assert.equal(gaugeView(3000,.13717,g).band,'élevée');assert.equal(gaugeView(3000,.13717,g).high,2200);
 assert.equal(gaugeView(null,.172103,g).hourCost,null);assert.equal(gaugeView(1000,null,g).hourCost,null);
 assert.equal(gaugeView(1000,.17,{}).ratio,null);
});
test('explicit scene takes precedence over enabled daily rhythm, offline is unknown',()=>{
 const home={scenes:[{id:'full',name:'Plein feu',colors:[]}]};
 const d={state:{rhythm:{value:true},scene:{value:'full'}}};
 assert.equal(sceneView(d,home).name,'Plein feu');assert.equal(sceneView({...d,state:{...d.state,scene:{value:'none'}}},home).name,'Rythme de la journée');
 assert.equal(sceneView({...d,online:false},home).name,'Indisponible');assert.equal(sceneView(null,home).name,'Indisponible');
});
test('TV skips unsupported tree boxes without modifying source plan or other fixtures',()=>{
 const floor={id:'ground',items:[{kind:'tree',height:560},{kind:'chair'},{kind:'tree',height:480}],rooms:[]};
 assert.deepEqual(tvPlanFloor(floor).items,[{kind:'chair'}]);assert.equal(floor.items.length,3);
});
test('weather needs fresh real samples and rejects stale weather',()=>{
 const now=1800000000000,d={online:true,state:{temperature:{value:12,ts:now},weather_code:{value:0,ts:now},daylight:{value:true,ts:now}}};
 assert.equal(weatherView(d,now).label,'Ciel dégagé');assert.equal(weatherView(d,now).temperature,12);
 assert.equal(weatherView(d,now+7200001).temperature,null);assert.equal(weatherView(null,now).label,'Météo indisponible');
});
test('sky expires independently after a failed refresh and cannot restart stale weather',async t=>{
 let now=1000,fail=false,starts=0,stops=0;
 const timers=new Map(),listeners=new Map();let timerId=0;
 const element=()=>({style:{},hidden:false,children:[],append(child){this.children.push(child);},remove(){}});
 const land=element(),air=element(),layer=element(),pin=element(),host=element();
 Object.assign(host,{dataset:{},clientWidth:400,clientHeight:150,querySelector:q=>({'.sky-land':land,'.sky-air':air,'.sky-planes':layer,'.sky-home':pin})[q]});
 const saved=Object.fromEntries(['document','matchMedia','setTimeout','clearTimeout'].map(key=>[key,globalThis[key]]));
 globalThis.document={hidden:false,createElement:element,addEventListener:(name,fn)=>listeners.set(name,fn),removeEventListener:name=>listeners.delete(name)};
 globalThis.matchMedia=()=>({matches:false});
 globalThis.setTimeout=(callback,delay)=>{const id=++timerId;timers.set(id,{callback,due:now+delay});return id;};
 globalThis.clearTimeout=id=>timers.delete(id);
 t.mock.method(Date,'now',()=>now);
 for(const name of ['setData','resize','setHour'])t.mock.method(WindMap.prototype,name,()=>{});
 t.mock.method(WindMap.prototype,'start',()=>{starts++;});t.mock.method(WindMap.prototype,'stop',()=>{stops++;});
 const settled=()=>new Promise(resolve=>setImmediate(resolve));
 const stop=startSky({host,get:async path=>{
  if(path.endsWith('/planes'))return {planes:[]};
  if(fail)throw Error('offline');return {weather:{hours:['2026-11-27T10'],utc_offset_seconds:0},house:[.5,.5]};
 }});
 t.after(()=>{stop();for(const [key,value] of Object.entries(saved)){if(value===undefined)delete globalThis[key];else globalThis[key]=value;}});
 async function runTimer(at){
  const found=[...timers].find(([,timer])=>timer.due===at);assert.ok(found,`timer scheduled at ${at}`);
  timers.delete(found[0]);now=at;found[1].callback();await settled();
 }
 await settled();assert.equal(host.dataset.ready,'true');assert.equal(air.hidden,false);
 fail=true;await runTimer(1000+30*60_000);
 assert.equal(air.hidden,false,'a transient error preserves a still-fresh map');
 await runTimer(1000+40*60_000);
 assert.equal(host.dataset.ready,'stale');assert.equal(land.hidden,true);assert.equal(air.hidden,true);
 assert.ok(host.children.some(el=>!el.hidden&&el.textContent==='Météo en attente'));
 const before=starts;listeners.get('visibilitychange')();assert.equal(starts,before,'stale data cannot resume on visibility');assert.ok(stops>0);
 fail=false;await runTimer(1000+60*60_000);
 assert.equal(host.dataset.ready,'true');assert.equal(air.hidden,false);assert.ok(starts>before);
 const closingAt=now+40*60_000;stop();assert.ok(![...timers.values()].some(timer=>timer.due===closingAt),'expiry timer stops with view');
});
