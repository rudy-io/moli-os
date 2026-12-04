import test from 'node:test';
import assert from 'node:assert/strict';
import {choosePhotoLayout} from './photo-layout.js';
const image=(id,width,height)=>({id,width,height});
function check(photos){const l=choosePhotoLayout(photos);assert.equal(l.frames.length,photos.length);assert.equal(new Set(l.frames.map(f=>f.photo.id)).size,photos.length);
 for(const f of l.frames){assert.ok(f.x>=-1e-6&&f.y>=-1e-6&&f.x+f.w<=1120.00001&&f.y+f.h<=992.00001);assert.ok(Math.abs(f.w/f.h-f.photo.width/f.photo.height)<1e-8);}
 for(let i=0;i<l.frames.length;i++)for(let j=i+1;j<l.frames.length;j++){const a=l.frames[i],b=l.frames[j];assert.ok(a.x+a.w<=b.x+1e-6||b.x+b.w<=a.x+1e-6||a.y+a.h<=b.y+1e-6||b.y+b.h<=a.y+1e-6);}
 return l;
}
test('single landscapes and panoramas keep the entire image',()=>{for(const ratio of [4/3,16/9,3,.56])check([image('a',1200*ratio,1200)]);});
test('landscape pair uses rows, portrait pair uses columns',()=>{assert.equal(check([image('a',1600,900),image('b',1600,900)]).kind,'pair-rows');assert.equal(check([image('a',900,1600),image('b',900,1600)]).kind,'pair-columns');});
test('three photos use an uncropped mosaic with mixed orientations',()=>{for(const ratios of [[4/3,4/3,4/3],[.75,.75,.75],[.6,1.5,1.5],[3,.5,1]]){const l=check(ratios.map((r,i)=>image(String(i),1200*r,1200)));assert.ok(l.coverage>.45);}});
test('invalid images cannot produce an invalid layout',()=>{assert.equal(choosePhotoLayout([image('bad',0,1)]).frames.length,0);});
