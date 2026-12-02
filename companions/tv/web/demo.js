/** Entirely invented house and procedural images. No pass-through to a real server. */
export function demoData(now=Date.now()){
 const sample=value=>({value,ts:now});
 const lamp={id:'demo:lamp',native_name:'Demo lamp',online:true,model:'Luminaire',points:[{key:'state',kind:{type:'binary'},semantic:'on_off',access:{read:true,write:true}},{key:'brightness',access:{read:true,write:true}}],state:{state:sample(true),brightness:sample(70)}};
 const floor=(id,name,elevation)=>({id,name,elevation,size:[650,450],offset:[0,0],height:230,rooms:[{id:id+'-living',name:'Demo',kind:'living',poly:[[0,0],[650,0],[650,450],[0,450]]}],walls:[{x:0,y:0,w:650,h:12},{x:0,y:0,w:12,h:450},{x:640,y:0,w:12,h:450}],openings:[],items:[{kind:'sofa',x:60,y:90,w:220,h:90},{kind:'table',x:330,y:180,w:140,h:80}],devices:[{id:'demo:lamp',x:150,y:240}]});
 const start=new Date(now);start.setHours(0,0,0,0);const from=+start;
 const meters=[{id:'demo-grid',name:'Demo meter',role:'total',power_w:520,power_ts:now}];
 const energy={currency:'€',meters,price_now:.20,today:{from,to:from+86400000,total:{kwh:6.4,cost:1.28},meters:{'demo-grid':{kwh:6.4,cost:1.28}}},yesterday:{total:{cost:2.16}}};
 return {
  '/config.json':{powerMeter:'demo-grid',indoor:{device:'demo:inside',point:'temperature',label:'Inside / Intérieur'},outdoor:{device:'demo:weather',point:'temperature',label:'Outside / Dehors'},energyGauge:{lowWatts:100,highWatts:3000},cameras:false},
  '/api/home':{outdoor:{weather:'demo:weather'},favorites:{}},
  '/api/plan':{version:1,floors:[floor('demo-ground','Demo · 1',0),floor('demo-upper','Demo · 2',260),floor('demo-studio','Demo · 3',520)]},
  '/api/devices':{devices:[lamp,{id:'demo:inside',online:true,state:{temperature:sample(21.3)}},{id:'demo:weather',online:true,state:{temperature:sample(17.5),weather_code:sample(0),daylight:sample(true)}}]},
  '/api/energy':energy,
  '/api/energy/series?step=hour':{buckets:Array.from({length:24},(_,i)=>({start:from+i*3600000,meters:{'demo-grid':{kwh:.08+(i%7)*.09}}}))},
  '/notices.json':{connected:true,notices:[{ts:now,title:'DEMO · SYNTHETIC',message:'All readings, rooms and images in this demonstration are invented. Toutes les données de cette démonstration sont fictives.'}]},
  '/api/weather/planes':{planes:[]}
 };
}
export function installDemo(){
 const images=Array.from({length:3},(_,i)=>{
  const c=document.createElement('canvas');c.width=i===1?720:1100;c.height=850;
  const ctx=c.getContext('2d'),g=ctx.createLinearGradient(0,0,0,850);g.addColorStop(0,['#abc7d1','#b5b3cf','#d8bc9c'][i]);g.addColorStop(1,'#eee5d2');ctx.fillStyle=g;ctx.fillRect(0,0,c.width,c.height);
  ctx.fillStyle='#f9deaa';ctx.beginPath();ctx.arc(c.width*.7,190,75,0,Math.PI*2);ctx.fill();
  for(let n=0;n<3;n++){ctx.fillStyle=['#76969a','#43676d','#25474c'][n];ctx.beginPath();ctx.moveTo(0,850);ctx.lineTo(0,550+n*85);ctx.bezierCurveTo(c.width*.3,220+n*100,c.width*.55,800-n*60,c.width,460+n*75);ctx.lineTo(c.width,850);ctx.fill();}
  ctx.fillStyle='#fff';ctx.font='20px sans-serif';ctx.fillText('SYNTHETIC DEMO / IMAGE GÉNÉRÉE PAR CODE',28,810);return c.toDataURL('image/png');
 });
 globalThis.fetch=async input=>{
  const url=new URL(typeof input==='string'?input:input.url,location.origin);
  const path=url.pathname+url.search,data=demoData();
  const body=path==='/photos.json'?{photos:images}:data[path];
  return new Response(JSON.stringify(body??{error:'demo_route_unavailable'}),{status:body?200:404,headers:{'Content-Type':'application/json'}});
 };
 const emit=()=>window.moliVoiceEvent?.({type:'mascot_action',id:'demo-'+Date.now(),action:'wave',ts:Date.now(),received_at_ms:Date.now(),received_elapsed_ms:performance.now()});
 const first=setTimeout(emit,12000),repeat=setInterval(emit,60000);
 addEventListener('pagehide',()=>{clearTimeout(first);clearInterval(repeat);},{once:true});
}
