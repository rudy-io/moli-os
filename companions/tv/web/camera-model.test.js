import test from 'node:test';
import assert from 'node:assert/strict';
import {cameraItems,cameraView} from './camera-model.js';
const now=1795800000000;
const item={id:'doorbell',label:'Sonnette',mode:'live',capturedAt:now-1000,revision:now-1000,status:'live'};
test('direct requires a recent actually loaded image and a healthy feed',()=>{
 assert.equal(cameraView(item,now,true).live,true);
 assert.equal(cameraView({...item,capturedAt:now-11000},now,true).live,false);
 assert.equal(cameraView(item,now,false).live,false);
 assert.equal(cameraView(item,now,true,false).live,false);
 assert.equal(cameraView({...item,capturedAt:now+6000},now,true).live,false);
});
test('event images retain their hour while sleeping or offline',()=>{
 const i={...item,mode:'event',status:'offline',capturedAt:now-7200000};
 const view=cameraView(i,now,true);assert.equal(view.live,false);assert.match(view.caption,/Image/);assert.match(view.status,/Hors ligne/);
 assert.match(cameraView({...i,capturedAt:null},now,true).caption,/image/i);
});
test('manifest cannot introduce paths, external images, duplicate cameras or malformed times',()=>{
 assert.equal(cameraItems({version:1,items:[item]}).length,1);
 assert.equal(cameraItems({version:1,items:[item,item]}).length,1);
 for(const patch of [{id:'../x'},{id:'https://x'},{revision:'1'},{capturedAt:'1'},{mode:'stream'}])assert.equal(cameraItems({version:1,items:[{...item,...patch}]}).length,0);
 assert.equal(cameraItems({version:2,items:[item]}).length,0);
});
