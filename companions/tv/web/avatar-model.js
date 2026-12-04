import {VoiceTimeline} from './voice-model.js';
import {MascotActions} from './vendor/mascot/animation.js';

// Speech and gestures have independent clocks: one never cuts the other short.
export class AvatarTimeline {
 constructor(){this.voice=new VoiceTimeline();this.actions=new MascotActions();this.outfit='christmas';this.accent='amber';}
 accept(event,now,wallNow){
  if(event?.type==='mascot_appearance'){
   if(['classic','christmas'].includes(event.outfit)&&['amber','blue','mint','rose'].includes(event.accent)){
    this.outfit=event.outfit;this.accent=event.accent;
   }
  }else if(event?.type==='mascot_action')this.actions.accept(event,now,wallNow);
  else if(event?.type==='mascot_reset')this.actions.reset();
  else this.voice.accept(event,now);
 }
 view(now){const voice=this.voice.view(now),gesture=this.actions.view(now);
  return {...voice,visible:voice.visible||gesture.active,gesture,outfit:this.outfit,accent:this.accent};
 }
}
