import {build} from 'esbuild';
import {mkdir,copyFile,writeFile} from 'node:fs/promises';
await mkdir('dist',{recursive:true});
await build({entryPoints:['app/app.js'],bundle:true,format:'esm',target:'chrome87',outfile:'dist/app.js',minify:true});
for(const name of ['index.html','app.css']) await copyFile(`app/${name}`,`dist/${name}`);
await copyFile('node_modules/three/LICENSE','dist/THREE-LICENSE.txt');
// Original procedural tones: no sampled or third-party audio assets.
await mkdir('dist/sounds',{recursive:true});
for (const [name,base,seconds] of [['chime',523,1.2],['space',90,2],['bubble',260,1],['applause',160,1.5]]) {
  const rate=22050,n=Math.floor(rate*seconds),buf=Buffer.alloc(44+n*2);
  buf.write('RIFF');buf.writeUInt32LE(36+n*2,4);buf.write('WAVEfmt ',8);buf.writeUInt32LE(16,16);buf.writeUInt16LE(1,20);buf.writeUInt16LE(1,22);buf.writeUInt32LE(rate,24);buf.writeUInt32LE(rate*2,28);buf.writeUInt16LE(2,32);buf.writeUInt16LE(16,34);buf.write('data',36);buf.writeUInt32LE(n*2,40);
  for(let i=0;i<n;i++){const t=i/rate,envelope=Math.min(1,t*30)*(1-t/seconds)**2;const chirp=Math.sin(2*Math.PI*(base*t+(name==='bubble'?150:-20)*t*t));buf.writeInt16LE(Math.round(chirp*envelope*6500),44+i*2);}
  await writeFile(`dist/sounds/${name}.wav`,buf);
}
