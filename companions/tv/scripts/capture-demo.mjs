// Dedicated headless browser, loopback-only synthetic demo. Never attaches to a user's browser.
import {spawn} from 'node:child_process';
import {createServer} from 'node:http';
import {readFile,mkdir,mkdtemp,writeFile} from 'node:fs/promises';
import {fileURLToPath} from 'node:url';
import path from 'node:path';
const root=path.resolve(path.dirname(fileURLToPath(import.meta.url)),'..');
const out=path.join(root,'out');await mkdir(out,{recursive:true});
const profile=await mkdtemp(path.join(out,'demo-browser-'));
const assets=path.join(root,'app/src/main/assets/tv');
const server=createServer(async(req,res)=>{
 try{
  const name=new URL(req.url,'http://localhost').pathname.slice(1);
  if(!/^[a-zA-Z0-9_.-]+$/.test(name))throw Error();
  const data=await readFile(path.join(assets,name));
  res.setHeader('Content-Type',name.endsWith('.js')?'application/javascript':name.endsWith('.css')?'text/css':name.endsWith('.woff2')?'font/woff2':'text/html');res.end(data);
 }catch{res.writeHead(404);res.end();}
});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const port=server.address().port;
const chrome=process.env.CHROME_BIN??(process.platform==='win32'?'C:/Program Files/Google/Chrome/Application/chrome.exe':'google-chrome');
const child=spawn(chrome,['--headless=new','--disable-background-networking','--disable-component-update','--disable-sync','--metrics-recording-only','--disable-default-apps','--no-first-run','--no-default-browser-check','--remote-debugging-port=0',`--user-data-dir=${profile}`,'--window-size=1920,1080','--hide-scrollbars','about:blank'],{stdio:'ignore',windowsHide:true});
const delay=ms=>new Promise(resolve=>setTimeout(resolve,ms));
let ws;
try{
 let debugPort;
 for(let i=0;i<100;i++){try{debugPort=(await readFile(path.join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0];break;}catch{await delay(100);}}
 if(!debugPort)throw Error('Headless browser did not start');
 const targets=await(await fetch(`http://127.0.0.1:${debugPort}/json`)).json();
 ws=new WebSocket(targets.find(t=>t.type==='page').webSocketDebuggerUrl);
 await new Promise((resolve,reject)=>{ws.onopen=resolve;ws.onerror=reject;});
 let seq=0;const pending=new Map(),errors=[];
 ws.onmessage=({data})=>{const message=JSON.parse(data);if(message.id){const p=pending.get(message.id);pending.delete(message.id);if(message.error)p.reject(Error(message.error.message));else p.resolve(message.result);}else if(message.method==='Runtime.exceptionThrown')errors.push(message.params.exceptionDetails.text);};
 const call=(method,params={})=>new Promise((resolve,reject)=>{const id=++seq;pending.set(id,{resolve,reject});ws.send(JSON.stringify({id,method,params}));});
 await call('Page.enable');await call('Runtime.enable');await call('Emulation.setDeviceMetricsOverride',{width:1920,height:1080,deviceScaleFactor:1,mobile:false});
 for(const lang of ['en','fr']){
  await call('Page.navigate',{url:`http://127.0.0.1:${port}/index.html?demo=1&lang=${lang}`});await delay(5500);
  const check=await call('Runtime.evaluate',{expression:'JSON.stringify({watts:document.getElementById("watts").textContent,floors:document.querySelectorAll("#house canvas").length,photos:document.querySelectorAll(".photo-composition.visible img").length})',returnByValue:true});
  const state=JSON.parse(check.result.value);if(!state.watts.includes('520')||state.floors!==2||state.photos<1||errors.length)throw Error('Demo smoke check failed: '+JSON.stringify({state,errors}));
  const capture=await call('Page.captureScreenshot',{format:'png'});await writeFile(path.join(out,`demo-${lang}.png`),Buffer.from(capture.data,'base64'));
  console.log(`demo-${lang}.png: 1920x1080, two rendered floors, photos and synthetic power verified`);
 }
 await delay(7000);
 const mascot=await call('Runtime.evaluate',{expression:'document.querySelector("#voice-overlay.visible") !== null',returnByValue:true});
 if(!mascot.result.value)throw Error('Synthetic mascot gesture was not displayed');
 const mascotCapture=await call('Page.captureScreenshot',{format:'png'});await writeFile(path.join(out,'demo-mascot.png'),Buffer.from(mascotCapture.data,'base64'));
 console.log('demo-mascot.png: synthetic robot gesture verified');
 await call('Browser.close');
}finally{ws?.close();child.kill();server.close();}
