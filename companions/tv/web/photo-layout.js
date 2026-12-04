/** Choose an uncropped composition for the actual image proportions. */
export function choosePhotoLayout(photos,width=1120,height=992,gap=12){
 const items=photos.filter(p=>Number.isFinite(p.width)&&Number.isFinite(p.height)&&p.width>0&&p.height>0).slice(0,3);
 if(!items.length)return {kind:'empty',frames:[],coverage:0};
 const splits=[.35,.4,.45,.5,.55,.6,.65];const candidates=[];
 const rect=(x,y,w,h)=>({x,y,w,h});
 if(items.length===1)candidates.push({kind:'single',boxes:[rect(0,0,width,height)]});
 if(items.length===2)for(const s of splits){const x=(width-gap)*s,y=(height-gap)*s;
  candidates.push({kind:'pair-columns',boxes:[rect(0,0,x,height),rect(x+gap,0,width-x-gap,height)]});
  candidates.push({kind:'pair-rows',boxes:[rect(0,0,width,y),rect(0,y+gap,width,height-y-gap)]});
 }
 if(items.length===3){
  candidates.push({kind:'three-columns',boxes:[0,1,2].map(i=>rect(i*(width+gap)/3,0,(width-2*gap)/3,height))});
  for(const s of splits){const x=(width-gap)*s,y=(height-gap)*s;
   candidates.push({kind:'trio-left',boxes:[rect(0,0,x,height),rect(x+gap,0,width-x-gap,(height-gap)/2),rect(x+gap,(height+gap)/2,width-x-gap,(height-gap)/2)]});
   candidates.push({kind:'trio-top',boxes:[rect(0,0,width,y),rect(0,y+gap,(width-gap)/2,height-y-gap),rect((width+gap)/2,y+gap,(width-gap)/2,height-y-gap)]});
  }
 }
 const permutations=items.length===3?[[0,1,2],[0,2,1],[1,0,2],[1,2,0],[2,0,1],[2,1,0]]:items.length===2?[[0,1],[1,0]]:[[0]];
 let best;
 for(const candidate of candidates)for(const order of permutations){let area=0;const frames=candidate.boxes.map((box,i)=>{const photo=items[order[i]],scale=Math.min(box.w/photo.width,box.h/photo.height),w=photo.width*scale,h=photo.height*scale;area+=w*h;return {photo,x:box.x+(box.w-w)/2,y:box.y+(box.h-h)/2,w,h};});
  const coverage=area/(width*height);if(!best||coverage>best.coverage)best={kind:candidate.kind,frames,coverage};
 }
 return best;
}
