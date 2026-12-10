import * as T from 'three';
import {GLTFLoader} from 'three/addons/loaders/GLTFLoader.js';
import {RoomEnvironment} from 'three/addons/environments/RoomEnvironment.js';

export function vehicleScene(canvas,getSpeed) {
 const renderer=new T.WebGLRenderer({canvas,antialias:true,powerPreference:'low-power'});
 renderer.setPixelRatio(Math.min(devicePixelRatio,1.25));renderer.setSize(810,490,false);
 renderer.outputColorSpace=T.SRGBColorSpace;renderer.toneMapping=T.ACESFilmicToneMapping;renderer.toneMappingExposure=1.3;
 const scene=new T.Scene();scene.background=new T.Color('#111418');scene.fog=new T.Fog('#111418',13,45);
 const camera=new T.PerspectiveCamera(36,810/490,.1,80);
 const pmrem=new T.PMREMGenerator(renderer),room=new RoomEnvironment(),environment=pmrem.fromScene(room,.04);
 scene.environment=environment.texture;room.dispose();pmrem.dispose();
 scene.add(new T.HemisphereLight(0xe4f6ff,0x35404a,3));
 const sun=new T.DirectionalLight(0xffffff,3);sun.position.set(-4,7,5);scene.add(sun);
 const root=new T.Group();scene.add(root);
 const paint=new T.MeshStandardMaterial({color:0x9baeb7,metalness:.78,roughness:.27});
 const glass=new T.MeshStandardMaterial({color:0x10232e,metalness:.55,roughness:.12});
 const trim=new T.MeshStandardMaterial({color:0x12171c,roughness:.6,metalness:.15});
 const chrome=new T.MeshStandardMaterial({color:0x9caab2,metalness:.85,roughness:.22});
 function part(geometry,material,x,y,z,parent=root){const m=new T.Mesh(geometry,material);m.position.set(x,y,z);parent.add(m);return m;}
 // Original, unbranded compact body. No scanned or generated vehicle assets.
 function profile(points,width,mat){const shape=new T.Shape();points.forEach(([z,y],i)=>i?shape.lineTo(z,y):shape.moveTo(z,y));shape.closePath();const geo=new T.ExtrudeGeometry(shape,{depth:width,bevelEnabled:true,bevelSegments:3,steps:1,bevelSize:.10,bevelThickness:.10});geo.translate(0,0,-width/2);geo.rotateY(-Math.PI/2);return part(geo,mat,0,0,0);}
 profile([[-2,.55],[-2,.94],[-1.45,1.05],[1.55,1.05],[2,.89],[2,.54]],1.63,paint);
 profile([[-1.30,1.06],[-.65,1.78],[.85,1.75],[1.48,1.09]],1.36,glass);
 profile([[-.71,1.76],[-.55,1.86],[.8,1.83],[.97,1.74]],1.39,paint);
 for(const x of [-.76,.76]){
  part(new T.BoxGeometry(.06,.68,.09),paint,x,1.42,.25).rotation.x=.03;
  part(new T.BoxGeometry(.20,.12,.28),paint,x*1.22,1.25,-.65);
  part(new T.BoxGeometry(.04,.04,.22),chrome,x*1.12,1.03,.13);
  part(new T.BoxGeometry(.04,.04,.22),chrome,x*1.12,1.03,.94);
 }
 const wheels=[];
 for(const x of [-.88,.88])for(const z of [-1.25,1.24]){
  const wheel=new T.Group();wheel.position.set(x,.47,z);root.add(wheel);wheels.push(wheel);
  const tyre=part(new T.CylinderGeometry(.42,.42,.24,32),trim,0,0,0,wheel);tyre.rotation.z=Math.PI/2;
  const rim=part(new T.CylinderGeometry(.28,.28,.255,24),chrome,0,0,0,wheel);rim.rotation.z=Math.PI/2;
  const hub=part(new T.CylinderGeometry(.11,.11,.27,20),trim,0,0,0,wheel);hub.rotation.z=Math.PI/2;
  for(let i=0;i<5;i++){const spoke=part(new T.BoxGeometry(.27,.045,.45),trim,0,0,0,wheel);spoke.rotation.x=i*Math.PI/5;}
 }
 part(new T.BoxGeometry(1.48,.21,.08),trim,0,.68,-2.05);
 part(new T.BoxGeometry(1.45,.17,.08),trim,0,.67,2.05);
 const white=new T.MeshBasicMaterial({color:0xd9f4ff}),red=new T.MeshBasicMaterial({color:0xed5858});
 for(const x of [-.6,.6]){part(new T.BoxGeometry(.36,.1,.07),white,x,.92,-2.04);part(new T.BoxGeometry(.29,.12,.07),red,x,.96,2.04);}
 const shadowCanvas=document.createElement('canvas');shadowCanvas.width=128;shadowCanvas.height=128;
 const ctx=shadowCanvas.getContext('2d'),g=ctx.createRadialGradient(64,64,5,64,64,64);g.addColorStop(0,'rgba(0,0,0,.8)');g.addColorStop(.6,'rgba(0,0,0,.5)');g.addColorStop(1,'rgba(0,0,0,0)');ctx.fillStyle=g;ctx.fillRect(0,0,128,128);
 const shadow=part(new T.PlaneGeometry(3.2,5.7),new T.MeshBasicMaterial({map:new T.CanvasTexture(shadowCanvas),transparent:true,depthWrite:false}),0,.015,0,scene);shadow.rotation.x=-Math.PI/2;
 const road=part(new T.PlaneGeometry(5,90),new T.MeshBasicMaterial({color:0x171d22,transparent:true,opacity:0}),0,-.015,-35,scene);road.rotation.x=-Math.PI/2;
 const markings=new T.Group();scene.add(markings);
 for(let i=0;i<30;i++)for(const x of [-2.2,2.2]){const m=part(new T.PlaneGeometry(.035,1.2),new T.MeshBasicMaterial({color:0x62747f,transparent:true,opacity:.35}),x,.005,-i*3,markings);m.rotation.x=-Math.PI/2;}
 let custom=null,angle=.63,height=3.0,drag=null,lastTouch=performance.now(),frame=0,last=0,spin=0,light=false;
 function tick(now){frame=requestAnimationFrame(tick);if(document.hidden)return;const moving=(getSpeed()??0)>2,active=now-lastTouch<6000;if(now-last<(active?16:moving?42:66))return;const dt=Math.min(.1,(now-last)/1000);last=now;
  if(!drag){if(moving&&!active){angle+=(.48-angle)*dt*.6;height+=(3-height)*dt;}else if(!active)angle+=dt*.04;}
  camera.position.set(Math.sin(angle)*7.4,height,Math.cos(angle)*7.4);camera.lookAt(.2,.8,0);
  spin+=(getSpeed()??0)*dt/3.6/.42;wheels.forEach(w=>w.rotation.x=spin);road.material.opacity=moving?.45:0;markings.visible=moving;markings.position.z=(spin*.42)%3;
  renderer.render(scene,camera);
 }
 canvas.addEventListener('pointerdown',e=>{drag={x:e.clientX,y:e.clientY};lastTouch=performance.now();canvas.setPointerCapture(e.pointerId);});
 canvas.addEventListener('pointermove',e=>{if(!drag)return;angle-=(e.clientX-drag.x)*.012;height=T.MathUtils.clamp(height+(e.clientY-drag.y)*.018,1.25,6);drag={x:e.clientX,y:e.clientY};lastTouch=performance.now();});
 for(const event of ['pointerup','pointercancel','lostpointercapture'])canvas.addEventListener(event,()=>{drag=null;lastTouch=performance.now();});
 document.addEventListener('visibilitychange',()=>{cancelAnimationFrame(frame);frame=0;if(!document.hidden){last=performance.now();frame=requestAnimationFrame(tick);}});
 frame=requestAnimationFrame(tick);
 return {theme(day){light=day;scene.background.set(day?'#e4e9eb':'#111418');scene.fog.color.copy(scene.background);},async model(enabled){if(custom){scene.remove(custom);custom.traverse(o=>{o.geometry?.dispose();if(o.material){for(const m of Array.isArray(o.material)?o.material:[o.material]){for(const v of Object.values(m))if(v?.isTexture)v.dispose();m.dispose();}}});custom=null;}root.visible=true;if(!enabled)return;
  try{const gltf=await new GLTFLoader().loadAsync('/model/vehicle.glb');const box=new T.Box3().setFromObject(gltf.scene),size=box.getSize(new T.Vector3()),center=box.getCenter(new T.Vector3());const scale=4.2/Math.max(size.x,size.z,.1);gltf.scene.position.sub(center);const holder=new T.Group();holder.add(gltf.scene);holder.scale.setScalar(scale);holder.position.y=size.y*scale/2+.05;scene.add(holder);custom=holder;root.visible=false;}catch{root.visible=true;}
 }};
}
