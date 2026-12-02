import {chromium} from 'playwright';
import {createServer} from 'node:http';
import {readFile,mkdir} from 'node:fs/promises';
import assert from 'node:assert/strict';
const server=createServer(async(req,res)=>{const path=new URL(req.url,'http://localhost').pathname;const files={'/':'index.html','/app.js':'app.js','/app.css':'app.css'};if(!files[path]){res.writeHead(404);res.end();return;}res.setHeader('Content-Type',path.endsWith('.js')?'text/javascript':path.endsWith('.css')?'text/css':'text/html');res.end(await readFile(`dist/${files[path]}`));});
await new Promise(resolve=>server.listen(0,'127.0.0.1',resolve));
const browser=await chromium.launch({headless:true,args:['--use-angle=swiftshader','--enable-unsafe-swiftshader']});
try {
 const page=await browser.newPage({viewport:{width:1920,height:720}}),errors=[];
 page.on('pageerror',e=>errors.push(e.message));
 await page.goto(`http://127.0.0.1:${server.address().port}/?demo=1`);await page.waitForFunction(()=>window.MoliAuto);
 await page.waitForTimeout(1200);await mkdir('.artifacts',{recursive:true});await page.screenshot({path:'.artifacts/auto-demo-fr.png'});
 assert.equal(await page.locator('#demo').textContent(),'DÉMONSTRATION · DONNÉES FICTIVES');assert.equal(await page.locator('#speed').textContent(),'0');
 await page.locator('#actions button').click();await page.getByText('Les actions sont simulées dans la démonstration.').waitFor();
 for(const name of ['Musique','Applications','Maison','Copilote','Garage']){await page.locator('#dock').getByRole('button',{name,exact:true}).click();assert.equal(await page.locator('#overlay').isVisible(),true);await page.locator('#close').click();}
 await page.locator('#dock').getByRole('button',{name:'Copilote',exact:true}).click();await page.locator('#question').fill('Question de démonstration');await page.getByRole('button',{name:'Envoyer',exact:true}).click();await page.getByText('Mode démonstration : le véhicule est à l’arrêt.',{exact:false}).waitFor();
 await page.locator('#tabs').getByRole('button',{name:'Ambiance',exact:true}).click();await page.getByRole('button',{name:'Jour',exact:true}).click();assert.equal(await page.locator('body').evaluate(el=>el.classList.contains('light')),true);
 await page.goto(`http://127.0.0.1:${server.address().port}/?demo=1&lang=en`);await page.waitForTimeout(500);await page.screenshot({path:'.artifacts/auto-demo-en.png'});assert.equal(await page.locator('#hello').textContent(),'Ready for the road.');
 await page.goto(`http://127.0.0.1:${server.address().port}/`);await page.waitForTimeout(1200);assert.equal(await page.locator('#speed').textContent(),'—');
 await page.evaluate(()=>window.MoliAuto.dashboard({car:{speed:0},actions:[{id:'safe',name:'<img src=x onerror=alert(1)>'}]}));assert.equal(await page.locator('#actions img').count(),0);assert.equal(await page.locator('#actions button').textContent(),'<img src=x onerror=alert(1)>');
 await page.evaluate(()=>window.MoliAuto.reset());assert.equal(await page.locator('#actions button').count(),0);await page.waitForTimeout(1100);assert.equal(await page.locator('#speed').textContent(),'—');
 assert.deepEqual(errors,[]);console.log('UI smoke passed: FR/EN, demo isolation, cockpit pages, local copilot demo, theme, unknown telemetry and text injection.');
} finally {await browser.close();await new Promise(resolve=>server.close(resolve));}
