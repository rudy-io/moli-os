import {test} from 'node:test';
import assert from 'node:assert/strict';
import {dashboard,speed,fresh,actionOutcome,preferences} from '../app/model.js';
test('flat and wrapped vehicle contract, finite values and safe actions',()=>{
 const a=dashboard({car:{speed:40,coolant:NaN},actions:[{id:'lamp',name:'Light'},{id:'../secret',name:'Bad'}]},100);
 assert.deepEqual(a.points,{speed:40});assert.equal(a.actions.length,1);
 assert.equal(dashboard({car:{points:{speed:20}}}).points.speed,20);
});
test('fresh GPS wins, stale GPS falls back, missing or stale telemetry stays unknown',()=>{
 const s=dashboard({car:{speed:40},car_meta:{speed:{ts:1000,online:true}}},1000);assert.equal(speed(s,{speed:12,at:1100},1200),12);
 assert.equal(speed(s,{speed:12,at:1100},7000),40);assert.equal(speed(s,null,21000),null);
 assert.equal(speed(dashboard({car:{}},1000),null,1200),null);assert.equal(fresh(s,21000),false);
});
test('polling never revives old zero speed, and legacy or offline samples do not unlock parking',()=>{
 for(const now of [100000,105000])assert.equal(speed(dashboard({car:{speed:0},car_meta:{speed:{ts:40000,online:true}}},now),null,now),null);
 assert.equal(speed(dashboard({car:{speed:0}},100000),null,100000),null);
 assert.equal(speed(dashboard({car:{speed:0},car_meta:{speed:{ts:100000,online:false}}},100000),null,100000),null);
 assert.equal(speed(dashboard({car:{speed:0},car_meta:{speed:{ts:100001,online:true}}},100000),null,100000),null);
});
test('dashboard excludes location and unrecognized measurements',()=>{assert.deepEqual(dashboard({car:{speed:0,latitude:42,longitude:3,gps_accuracy:8,personal_sensor:5}}).points,{speed:0});});
test('guarded action is pending, never presented as completed',()=>{
 assert.equal(actionOutcome(202,{ok:false,pending:'id'}),'pending');assert.equal(actionOutcome(200,{ok:true}),'success');assert.equal(actionOutcome(403,{ok:true}),'error');assert.equal(actionOutcome(200,{}),'error');
});
test('untrusted stored preferences have bounded fields',()=>{const p=preferences({accent:'url(evil)',theme:'bad',journal:[{note:'x'.repeat(1000),date:'2026-01-01'}]});assert.equal(p.accent,'#63d7ce');assert.equal(p.theme,'dark');assert.equal(p.journal[0].note.length,240);});
