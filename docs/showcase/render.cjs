// Optional maintainer tool. Captures the offline page locally, without a server.
// Requires Node 20+ and Playwright Chromium. No signing, apps or network.
const fs = require('node:fs');
const path = require('node:path');
const {pathToFileURL} = require('node:url');
const {chromium} = require(process.env.MORI_PLAYWRIGHT || 'playwright');
const readme = require('./readme.cjs');
const file = name => path.join(__dirname,name);

function number(value,bytes=3) {
  const out=Buffer.alloc(bytes);
  out.writeUIntLE(value,0,bytes);
  return out;
}
function chunk(name,data) {
  return Buffer.concat([Buffer.from(name),number(data.length,4),data,Buffer.alloc(data.length%2)]);
}
// Frame one fills the stage. Subsequent frames retain static pixels
// by blending the cropped, transparent patches over the previous frame.
function movie(frames){
  const {width:W,height:H}=frames[0];
  const parts=[chunk('VP8X',Buffer.concat([number(18,4),number(W-1),number(H-1)])),
               chunk('ANIM',Buffer.alloc(6))];
  for(const {x,y,width,height,image,delay} of frames){
    if(x%2||y%2||delay<12 || x+width>W || y+height>H)throw Error('Invalid frame');
    const header=[x/2,y/2,width-1,height-1,delay].map(v=>number(v));
    const data=[];
    for(let i=12;i+8<=image.length;){
      const size=image.readUInt32LE(i+4),next=i+8+size+(size&1);
      if(['VP8 ','VP8L','ALPH'].includes(image.toString('ascii',i,i+4)))data.push(image.subarray(i,next));
      i=next;
    }
    if(!data.length)throw Error('Invalid WebP');
    parts.push(chunk('ANMF',Buffer.concat([...header,number(parts.length===2?2:0,1),...data])));
  }
  return chunk('RIFF',Buffer.concat([Buffer.from('WEBP'),...parts]));
}

// Use the tour's clock. Smooth short movements, sparse holds, and no
// hard-coded regions: moving the launcher must not leave stale pixels.
function times(end){
  const ranges=[[640,2590],[3140,5820],[6700,7520],[7700,10500]];
  const clock=[];
  for(let t=0;t<end;t+=40){
    if(t%80===0 || ranges.some(([a,b])=>t>=a&&t<=b))clock.push(t);
  }
  return clock;
}

// Transparent deltas allow the eyes, waveform and cursor to advance
// together without having to encode the static parts between them.
async function delta(png){
  const source=await createImageBitmap(new Blob([Uint8Array.fromBase64 ? Uint8Array.fromBase64(png) : Uint8Array.from(atob(png),ch=>ch.charCodeAt(0))],{type:'image/png'}));
  const w=source.width,h=source.height;
  const canvas=window.surface??=document.createElement('canvas');
  const ctx=canvas.getContext('2d',{willReadFrequently:true});
  canvas.width=w;canvas.height=h;
  ctx.drawImage(source,0,0);source.close();
  const image=ctx.getImageData(0,0,w,h);
  const pixels=new Uint32Array(image.data.buffer);
  const last=window.previous;
  window.previous=pixels.slice();
  let x=0,y=0,right=w,bottom=h;
  if(last){
    x=w;y=h;right=bottom=0;
    for(let row=0,at=0;row<h;row++){
      let first=w,edge=0;
      for(let col=0;col<w;col++,at++){
        if(pixels[at]===last[at])pixels[at]=0;
        else {if(first===w)first=col;edge=col+1}
      }
      if(edge){x=Math.min(first,x);right=Math.max(edge,right);y=Math.min(y,row);bottom=row+1}
    }
    if(!right)return null;
    x&=~1;y&=~1;
    canvas.width=right-x;canvas.height=bottom-y;
    ctx.putImageData(image,-x,-y);
  }
  return {x,y,width:canvas.width,height:canvas.height,data:canvas.toDataURL('image/webp',last ? .91 : .96).split(',')[1]};
}

async function record(browser,lang,compact){
  const viewport=compact?{width:1000,height:1200}:{width:1800,height:1000};
  const page=await browser.newPage({viewport,deviceScaleFactor:compact ? .72 : 1,reducedMotion:'no-preference',offline:true});
  const issues=[];
  page.on('pageerror',e=>issues.push(e.message));
  await page.addInitScript(narrow=>{
    document.addEventListener('readystatechange',()=>{
      document.documentElement.dataset.cover='';
      if(narrow)document.documentElement.dataset.compact='';
    }, {once:true});
  },compact);
  await page.goto(pathToFileURL(file('index.html')).href+'?lang='+lang);
  const end=await page.evaluate(readme,compact);
  const cdp=await page.context().newCDPSession(page);
  const codec=await browser.newPage({offline:true});
  const frames=[], timeline=times(end);
  for(const [i,t] of timeline.entries()){
    await page.evaluate(ms=>window.readmeFrame(ms),t);
    const snap=await cdp.send('Page.captureScreenshot',{format:'png',captureBeyondViewport:false});
    const patch=await codec.evaluate(delta,snap.data);
    const delay=(timeline[i+1]??end)-t;
    if(patch){
      frames.push({x:patch.x,y:patch.y,width:patch.width,height:patch.height,image:Buffer.from(patch.data,'base64'),delay});
    }else{frames.at(-1).delay+=delay}
  }
  await codec.close();
  const result=movie(frames);
  if(issues.length)throw Error(issues.join(', '));
  const still=compact?'compact-':'cover-', loop=compact?'compact-loop-':'loop-';
  console.log(loop+lang,result.length,'bytes',frames.length,'frames');
  fs.writeFileSync(file(still+lang+'.webp'),frames[0].image);
  fs.writeFileSync(file(loop+lang+'.webp'),result);
  await page.close();
}
// Compare the same synthetic tasks and clipboard history on both devices.
// Keep the paired captures outside ui/ so the offline download stays unchanged.
async function paired(browser){
  const width=1728,height=910;
  const page=await browser.newPage({viewport:{width,height},offline:true});
  await page.route('**/tour.js',route=>route.fulfill({contentType:'text/javascript',body:''}));
  await page.goto(pathToFileURL(file('index.html')).href);
  const cdp=await page.context().newCDPSession(page);
  const image=async()=>{
    const snap=await cdp.send('Page.captureScreenshot',{format:'webp',quality:96});
    return Buffer.from(snap.data,'base64');
  };
  await page.evaluate(async()=>{
    document.body.replaceChildren();
    document.body.className='exhibit devices';
    for(const device of ['pc','phone']){
      const container=document.createElement('div');
      container.className=device==='pc'?'window-sample':'phone-sample';
      container.style.cssText='display:grid;width:'+(device==='pc'?1136:388)+'px';
      document.body.append(container);
      for(const view of ['tasks','clipboard']){
        const img=new Image();
        img.style.gridArea='1 / 1';
        img.src='paired/'+device+'-'+view+'.png';
        img.className=view;
        container.append(img);
      }
    }
    await Promise.all([...document.images].map(img=>img.decode()));
  });
  const frames=[];
  for(const opacity of [0,.22,.68,1,.68,.22]){
    await page.evaluate(value=>{
      for(const img of document.querySelectorAll('.clipboard'))img.style.opacity=value;
    },opacity);
    frames.push({x:0,y:0,width,height,image:await image(),delay:opacity===0||opacity===1?4200:65});
  }
  fs.writeFileSync(file('sync-still.webp'),frames[0].image);
  fs.writeFileSync(file('sync.webp'),movie(frames));
  await page.setViewportSize({width:1080,height:1040});
  await page.evaluate(()=>{
    const pc=document.querySelector('.window-sample');
    const phone=document.querySelector('.phone-sample');
    const second=phone.cloneNode(false);
    pc.remove();
    const clip=phone.querySelector('.clipboard');
    clip.style.opacity=1;
    second.append(clip);
    document.body.append(second);
    phone.style.width=second.style.width='464px';
  });
  fs.writeFileSync(file('sync-compact.webp'),await image());
  await page.close();
}
async function still(browser){
  // Use the production stylesheet, without starting any tour listeners.
  const page=await browser.newPage({viewport:{width:1728,height:720},offline:true});
  await page.route('**/tour.js',r=>r.fulfill({contentType:'text/javascript',body:''}));
  await page.goto(pathToFileURL(file('index.html')).href);
  const cdp=await page.context().newCDPSession(page);
  const layouts=[
    ['search',720,[['launcher-search',928],['picker-recent',494]]],
    ['capture',800,[['capture-quick-todo',524],['desktop-images-kept',972]]],
    ['islands',600,[['player',540,250],['shelf',626,306]]],
    ['devices',970,[['desktop-files',1130],['android-files',364]]]
  ];
  for(const [key,height,tiles] of layouts){
    if(process.argv.includes('--music') && key!=='islands')continue;
    await page.setViewportSize({width:1728,height});
    await page.evaluate(async ({key,tiles})=>{
      document.body.replaceChildren();
      document.body.className='exhibit '+key;
      for(const [name,w,h] of tiles){
        const stage=document.createElement('div');
        const panel=!!h;
        stage.className=panel?'panel-sample':name.startsWith('android')?'phone-sample':'window-sample';
        stage.style.width=(panel?w*1.45:w)+'px';
        if(panel)stage.style.height=h*1.45+'px';
        const img=new Image();
        img.src='ui/'+name+'.png';
        stage.append(img);
        if(panel){
          const strip=new Image();
          strip.src='ui/'+name+'-strip.png';
          strip.style.cssText='position:absolute;left:50%;translate:-50%;bottom:37.7px;width:472.7px';
          stage.append(strip);
        }
        document.body.append(stage);
      }
      await Promise.all([...document.images].map(i=>i.decode()));
    },{key,tiles});
    const snap=await cdp.send('Page.captureScreenshot',{format:'webp',quality:96});
    fs.writeFileSync(file(key+'.webp'),Buffer.from(snap.data,'base64'));
  }
  await page.close();
}
(async()=>{
  const browser=await chromium.launch({headless:true,executablePath:process.env.MORI_BROWSER||undefined,
    args:['--disable-background-networking','--disable-extensions','--no-first-run','--disable-sync','--disable-component-update','--font-render-hinting=none']});
  try{
    if(!process.argv.includes('--hero-only')&&!process.argv.includes('--music'))await paired(browser);
    if(process.argv.includes('--paired-only'))return;
    if(!process.argv.includes('--hero-only'))await still(browser);
    for(const locale of ['zh','en'])await Promise.all([record(browser,locale,false),record(browser,locale,true)]);
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
