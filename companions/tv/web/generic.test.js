import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {tvFloors} from './model.js';
import {demoData} from './demo.js';
test('all configured living floors remain reachable',()=>{
 assert.equal(tvFloors({floors:Array.from({length:5},(_,i)=>({id:String(i),size:[500,500],elevation:i*250}))}).length,5);
});
test('demo is a synthetic three-level house with fresh readings',()=>{
 const data=demoData(1800000000000);assert.equal(data['/api/plan'].floors.length,3);
 assert.ok(data['/api/devices'].devices.every(d=>d.id.startsWith('demo:')));
 assert.equal(data['/api/energy'].meters[0].power_ts,1800000000000);
});
test('French and English catalogs have the same keys and placeholders',()=>{
 const fr=JSON.parse(readFileSync(new URL('./locales/fr.json',import.meta.url))),en=JSON.parse(readFileSync(new URL('./locales/en.json',import.meta.url)));
 assert.deepEqual(Object.keys(fr).sort(),Object.keys(en).sort());
 for(const key of Object.keys(fr))assert.deepEqual((fr[key].match(/\{\w+\}/g)??[]).sort(),(en[key].match(/\{\w+\}/g)??[]).sort(),key);
});
