export const safeId = id => typeof id==='string' && /^[a-z0-9_-]{1,32}$/.test(id);
export const telemetryFields=['speed','odometer','coolant','adapter_voltage','vidange_km_left'];
export function dashboard(raw, now=Date.now()) {
  const car=raw?.car?.points??raw?.car??{};
  const points=Object.fromEntries(Object.entries(car).filter(([key,v])=>telemetryFields.includes(key)&&typeof v==='number'&&Number.isFinite(v)));
  const actions=(Array.isArray(raw?.actions)?raw.actions:[]).filter(a=>safeId(a.id)&&typeof a.name==='string').slice(0,40).map(a=>({id:a.id,name:a.name.slice(0,100)}));
  const meta=raw?.car_meta?.speed;
  const speedAt=meta?.online===true&&typeof meta.ts==='number'&&Number.isFinite(meta.ts)&&meta.ts<=now?meta.ts:null;
  return {points,speedAt,shared:raw?.shared&&typeof raw.shared==='object'?raw.shared:{},actions,received:now,at:raw?.at??null};
}
export function speed(state,gps,now=Date.now()) {
  if(gps&&now-gps.at>=0&&now-gps.at<4000&&Number.isFinite(gps.speed))return Math.max(0,gps.speed);
  if(state&&state.speedAt!==null&&now-state.speedAt>=0&&now-state.speedAt<20000&&now-state.received>=0&&now-state.received<20000&&Number.isFinite(state.points.speed))return Math.max(0,state.points.speed);
  return null;
}
export const fresh=(state,now=Date.now())=>!!state&&now>=state.received&&now-state.received<20000;
export function actionOutcome(status,body) {return status===202?'pending':status>=200&&status<300&&body?.ok===true?'success':'error';}
export function preferences(value={}) {
  return {theme:['dark','light','auto'].includes(value.theme)?value.theme:'dark',accent:/^#[0-9a-f]{6}$/i.test(value.accent)?value.accent:'#63d7ce',voice:value.voice===true,journal:(Array.isArray(value.journal)?value.journal:[]).filter(e=>typeof e.note==='string'&&typeof e.date==='string').slice(0,100).map(e=>({note:e.note.slice(0,240),date:e.date.slice(0,10)}))};
}
export const demoDashboard={car:{speed:0,odometer:12480,coolant:82,adapter_voltage:12.7,vidange_km_left:7520},shared:{inside_temperature:21},actions:[{id:'example_light',name:'Demo'}]};
