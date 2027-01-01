'use strict';
const $ = selector => document.querySelector(selector);
const $$ = selector => Array.from(document.querySelectorAll(selector));
const unit = $('#unit');
const poster = document.documentElement.hasAttribute('data-cover');
const sheet = $('#sheet');
const motion = matchMedia('(prefers-reduced-motion: reduce)');
let lang = new URLSearchParams(location.search).get('lang') === 'en' ? 1 : 0;
const text = {
  headline:['Windows 桌面效率工具箱','A productivity toolkit for Windows'],
  intro:['在任务栏随手记待办，连按两下 Ctrl 启动应用，按 F1 截图。','Add tasks from the taskbar, tap Ctrl twice to launch apps, or press F1 to capture your screen.'],
  keySearch:['快速启动','Quick Launch'],
  keyCapture:['截图标注','Capture and annotate'],
  companion:['可选 Android 互联','Optional Android companion'],
  skip:['直接试用灵动岛','Try the island'],
  output:['输出','Output'], input:['输入','Input'],
  outTitle:['选择声音输出','Choose output'], inTitle:['选择麦克风','Choose input'],
  gallery:['浏览功能','Features'], play:['播放演示','Play demo'], stop:['停止演示','Stop demo'],
  reset:['重置','Reset'], sample:['原生界面 · 示例数据 · 操作仅在本页生效','Native UI · Sample data · Changes stay on this page'],
  galleryTitle:['常用功能','Explore Mori'],
  local:['离线演示，不读取文件或设备。','Offline demo. Your files stay private.'],
  back:['回到灵动岛','Back to the island'], close:['收起','Close'], zoom:['查看大图','Enlarge image'],
  rest:['点按音乐、收纳盒、待办或双眼。','Tap music, shelf, tasks or eyes.'],
  player:['点快速启动看搜索结果，点波形旁的按钮暂停。演示全程静音。','Tap Quick Launch to see search results or pause beside the waveform. This demo is silent.'],
  paused:['播放已暂停。点播放键恢复。','Paused. Press play to resume.'],
  todo:['点一下方框，完成一条待办。','Tick a box to complete a task.'],
  eyes:['耳机还有 86% 的电。点「输出」换到扬声器。','Earbuds at 86%. Select Output to switch to speakers.'],
  shelf:['收纳盒分栏暂存拍摄资料。演示中的文件不会打开。','Keep shoot materials together on the shelf. Files here are samples.'],
  demo:['任务栏灵动岛互动演示','Interactive taskbar demo'],
  cleared:['今天的待办全部完成了。','All three tasks are done.'],
  main:['查看主窗口','View the workspace'],
  shelfFile:['查看拍摄方案所在的工作区','View the file workspace'],
  todoNames:[['确认封面配色','整理湖畔照片','发送拍摄方案'],['Confirm cover colors','Organize lake photos','Send the shoot plan']],
  tools:[['音乐','暂停','收纳盒','待办','双眼与设备'],['Music','Pause','Shelf','Tasks','Eyes and devices']],
  resume:['播放','Resume'],
  galleryLabel:['选择功能','Choose a feature']
};
const t = k => text[k][lang];
const gallery = {
  find: {
    names:['快速启动','Launcher'], files:['launcher-search','launcher-light'],
    alt:[['快速启动按路径区分同名文件','Two documents with the same name and different paths'],['最近启动和固定图标','Recent and pinned items']],
    title:[['文件同名，路径一目了然。','Same name, different folders.'],['常用应用，随时打开。','Keep your favorite apps close.']],
    body:[['连按两下 Ctrl，输入关键词。应用、命令、文件和收藏一起搜。文件可以直接拖到其他窗口，文字按回车复制。','Tap Ctrl twice to search apps, commands, files and favorites. Drag a file into another window or press Enter to copy a text result.'],
          ['不输入文字时，快速启动显示最近打开和固定的项目。点图标即可启动应用或打开系统设置。','Leave the search field empty to see recent and pinned items. Launch apps and open system settings from the grid.']],
    switch:[['查看常用图标','查看搜索结果'],['Show pinned items','Show search results']]
  },
  capture: {
    names:['截图','Capture'], files:['mori-editor','desktop-images-kept'],
    alt:[['框选后标注需要留意的日期','A selected area with a date marked in red'],['剪贴板图片历史','Image history in the clipboard']],
    title:[['圈出重点，贴在旁边。','Mark the part you need.'],['找回之前的截图。','Find an earlier screenshot.']],
    body:[['按 F1 框选，画个框或加个箭头。点图钉贴在桌面，双击关闭，按 F4 原位找回。','Press F1 to select a region. Draw a box or an arrow and pin it for reference. Double-click to close and press F4 to restore it.'],
          ['打开「剪贴板 → 图片」，按日期、尺寸或识别出的文字查找。','Search clipboard images by date, size or recognized text.']],
    switch:[['查看图片历史','查看截图标注'],['Show image history','Show annotations']]
  },
  tasks: {
    names:['待办','Tasks'],files:['set-time','desktop-todo-checklist'],
    alt:[['在待办的时间面板选择提醒时间','Pick a reminder time for a task'],['展开固定待办的检查清单','A recurring task with a checklist']],
    title:[['先记下来，需要时再设提醒。','Add the task first.'],['每天重复的事，只列一次。','Make a reusable checklist.']],
    body:[['在任务栏输入要做的事，按回车保存。需要提醒时，在主窗口找到这条待办，点「… → 安排时间」。','Type a task on the taskbar and press Enter. To set a reminder later, open the task menu in the main window and choose 安排时间.'],
          ['把重复的事设成固定待办。每次打开当天的清单，做完一项勾一项。','Set up a recurring task once. Each day, tick off the steps as you go.']],
    switch:[['查看固定清单','查看提醒时间'],['See the checklist','See reminder options']]
  },
  save: {
    names:['文件选择','Files'], files:['picker-recent','picker-save'],
    alt:[['最近文件列出截图和两个目录下的同名文档','A screenshot and two documents with the same name'],['另存侧栏中的常用目录和最近位置','Saved and recent folders in the Save As sidebar']],
    title:[['上传时直接选最近文件。','Upload a recent file.'],['另存时直达常用目录。','Save to a favorite folder.']],
    body:[['在支持的 Windows 文件对话框右侧，直接选用最近的文件、截图或收纳盒里的内容。','Choose a recent file, screenshot or shelf item on the right side of supported Windows file dialogs.'],
          ['点文件夹名称跳转，点箭头浏览子目录。文件名保持不变，最后在原窗口确认保存。','Select a folder to jump there or the arrow to browse inside. Keep the file name and confirm in the original dialog.']],
    switch:[['查看另存为','查看上传选项'],['Show Save As','Show upload options']]
  },
  phone: {
    names:['手机互联','Android'], files:['android-files','desktop-files'],
    alt:[['Android 文件页右下角的拍照入口','Camera button on the Android Files screen'],['Windows 设备页收到的文件列表','Received files on Windows']],
    title:[['手机一拍，直达电脑。','Send photos straight to your PC.'],['在电脑上直接取用。','Find photos on Windows.']],
    body:[['配对后，在手机「文件」页点「拍照」。确认电脑名再按快门，照片自动排队发送。电脑离线时可等待续传。','After pairing, tap 拍照 in Files. Check the PC name and take the photo to queue it for transfer. The transfer can resume when the PC reconnects.'],
          ['在「设备 → 收到的文件」找照片。电脑已解锁且选中这台手机时，也能从收纳盒拖出。两张图使用独立的示例数据。','Look in Received files on the PC. With the PC unlocked and that phone selected, drag the photo from the shelf. The two views use separate sample data.']],
    switch:[['查看电脑收件箱','查看手机文件页'],['Show the PC inbox','Show Files on Android']]
  }
};
// Positions are in native logical pixels. PNGs are rendered at 192 dpi.
// A bit in mask means that task is complete. All eight states are local fixtures.
const rows = [[69.2,113.1,150.5],[62.7,100.1],[69.2,113.1],[62.7],[69.2,113.1],[62.7],[69.2],[]];
const heights = [226,175,188,138,188,138,151,147];
const tabs = ['player','play','shelf','todo','eyes'];
let panel = 'player', mask = 0, paused = false, guide = null, frame = 0;
let scene = 'tasks', alternate = 0, tick = 0, checking = null;
const sources = {};
const routes = { out:0, in:0 };
let picker = null;
const routeNames = key => key==='out'
  ? ['Studio Buds',lang?'Speakers':'扬声器']
  : [lang?'Microphone array':'麦克风阵列','Studio Buds'];
function showAudio(key){
  picker = key;
  const options=$('#audio-options');
  options.hidden=!picker;
  for(const b of $$('[data-audio]')){
    const k=b.dataset.audio;
    const label=t(k==='out'?'output':'input');
    const value=routeNames(k)[routes[k]];
    b.querySelector('span').textContent=label;
    b.querySelector('b').textContent=value;
    b.setAttribute('aria-label',label+' · '+value);
    b.setAttribute('aria-expanded',k===picker);
  }
  if(!picker)return;
  const label=t(key==='out'?'outTitle':'inTitle');
  options.querySelector('strong').textContent=label;
  options.setAttribute('aria-label',label);
  $$('#audio-options button').forEach((b,i)=>{
    b.setAttribute('aria-pressed',routes[key]===i);
    b.innerHTML='<svg viewBox="0 0 18 18" aria-hidden="true"><path d="m3 9 4 4 8-8"/></svg>';
    b.append(routeNames(key)[i]);
  });
}
function chooseRoute(i,focus=false){
  if(!picker)return;
  const key=picker;
  routes[key]=i;
  showAudio(null);
  if(focus)$('[data-audio='+key+']').focus({preventScroll:true});
  explain();
}

function load(name) {
  const file=window.moriFiles?.[name]||'ui/'+name+'.png';
  if (!sources[name]) { const img = new Image(); img.src=file; sources[name]=img; }
  return file;
}
function setImage(image,name){
  const file=load(name);
  if(image.getAttribute('src')!==file) image.src=file;
}
const stage=$('.stage'), launcher=$('#launcher'), pointer=$('#pointer');
const capture=$('#capture-frame'), daily=$('#daily'), target=$('#capture-target');
const bars=$$('#unit .meter i'), spectrum=$('#spectrum').getContext('2d');
const face=$('.face'), little=$('.little-eyes');
const elapsed=$('#elapsed');
let levelsTimer=0, position=111000, lastFrame=0;
function spectrumFrame(ms){
  // The offline player advances only while its panel is visible. The
  // exported loop samples the same starting position on each replay.
  if(!poster){
    if(lastFrame)position=(position+ms-lastFrame)%279000;
    lastFrame=ms;
    const seconds=Math.floor(position/1000);
    const clock=Math.floor(seconds/60)+':'+String(seconds%60).padStart(2,'0');
    if(elapsed.textContent!==clock)elapsed.textContent=clock;
    elapsed.hidden=false;
  }
  const at=ms/1000;
  const level=(i)=>.59+.23*Math.sin(i*1.3+at*6)+.17*Math.cos(i*.41-at*9);
  if(poster)bars.forEach((bar,i)=>bar.style.transform='scaleY('+level(i)+')');
  spectrum.clearRect(0,0,608,52);
  for(let i=0;i<65;i++){
    const h=5+(11+Math.sin(i*.72)**2*28)*level(i);
    spectrum.fillStyle=i<Math.round(position*65/279000)?'#83ecda':'#56565d';
    spectrum.beginPath();
    spectrum.roundRect(2+i*9.37,26-h/2,5,h,2.5);
    spectrum.fill();
  }
}
function animateLevels(){
  clearInterval(levelsTimer);
  lastFrame=0;
  if(poster||panel!=='player'||paused)return;
  spectrumFrame(performance.now());
  if(!motion.matches&&inView&&!document.hidden&&!$('#zoom').open)
    levelsTimer=setInterval(()=>spectrumFrame(performance.now()),60);
}
function fit() {
  const w=stage.clientWidth, stacked=w<=870;
  const width=panel==='shelf'?574:panel==='player'?488:456;
  if(poster){
    const s=document.documentElement.hasAttribute('data-compact')?1.76:2;
    unit.style.setProperty('--s',Math.min(s,1000/width));
    stage.style.setProperty('--zoom',s);
    return;
  }
  const floor=$('.bar').offsetTop+$('.bar').offsetHeight/2;
  const start=stacked?$('.controls').getBoundingClientRect().bottom-stage.getBoundingClientRect().top+12:74;
  const room=floor-start;
  const column=Math.min(stacked?w-32:w*.515,room/1.02,950);
  const zoom=Math.min(column/width,room*.46/218,1.92);
  const scale=panel==='eyes'?Math.min((stacked?w-26:w*.52)/width,room/341,1.95):zoom;
  unit.style.setProperty('--s',scale);
  stage.style.setProperty('--zoom',Math.max(.86,zoom));
  unit.style.setProperty('--touch',Math.max(36,42/scale)+'px');
  const gap=Math.max(0,(room-164*Math.min(column/488,room*.46/218,1.92)-column*446/840)/2);
  const top=start+gap*.70;
  stage.style.setProperty('--work-width',column+'px');
  stage.style.setProperty('--work-top',top+'px');
  pointer.style.width=Math.max(18,zoom*20)+'px';
}
function explain(){
  const left=rows[mask].length;
  let msg=t(panel==='player'&&paused?'paused':panel);
  if(panel==='eyes'){
    if(picker)msg=t(picker==='out'?'outTitle':'inTitle');
    else if(routes.out||routes.in)msg=t('output')+' · '+routeNames('out')[routes.out]+'　'+t('input')+' · '+routeNames('in')[routes.in];
  }
  if(panel==='todo' && mask)msg=left===0?t('cleared'):lang?
    'Done. '+left+(left===1?' task remains.':' tasks remain.'):'今天还剩 '+left+' 项。';
  $('#status').textContent=msg;
}
function zone(label,x,y,w,h,fn,cls=''){
  const b=document.createElement('button');
  b.className='zone '+cls;
  Object.assign(b.style,{left:x+'px',top:y+'px',width:w+'px',height:h+'px'});
  b.setAttribute('aria-label',label);
  b.addEventListener('click',()=>{stopDemo();fn(b)});
  $('#hit').append(b);
}
function finishCheck(){
  if(!checking)return;
  cancelAnimationFrame(checking.frame);
  checking.canvas.remove();
  checking.ring.remove();
  $('#panel').style.visibility='';
  sheet.style.height=(heights[mask]+104)+'px';
  $$('.check').forEach(b=>b.style.transform='');
  checking=null;
}
const ease=t=>{const f=Math.max(0,Math.min(1,t));return f*f*(3-2*f)};
// The native frame has a 26px shadow margin and a fixed bottom input.
// Only split it along row boundaries. Text always renders at the same scale.
function checkFrame(ms){
  const {canvas,from,to,oldHeight,newHeight,prev,next,removed}=checking;
  const ctx=canvas.getContext('2d');
  const f=ease((ms-108)/180);
  const h=Math.round((oldHeight+(newHeight-oldHeight)*f)*2)/2;
  const top=canvas.height/2-104-h;
  sheet.style.height=(h+104)+'px';
  // Reveal just the new arc. Keep the number and the click target live.
  const arc=checking.ring.getContext('2d');
  const ratio=1-prev.length/3+ease(ms/214)/3;
  arc.clearRect(0,0,52,52);
  if(ratio<1){
    arc.save();arc.beginPath();
    const angle=(2*ratio-.5)*Math.PI;
    arc.arc(26,26,25,angle,1.5*Math.PI);
    arc.arc(26,26,19,1.5*Math.PI,angle,true);
    arc.clip();arc.drawImage(sources['todo0-strip'],438,10,52,52,0,0,52,52);arc.restore();
  }
  ctx.setTransform(2,0,0,2,0,top*2);
  ctx.clearRect(0,-top,508,canvas.height/2);
  const band=(img,y,dest,height)=>ctx.drawImage(img,0,y*2,1016,height*2,0,dest,508,height);
  const footer=h-53+26;
  band(to,0,0,70);
  band(to,newHeight-53+26,footer,131);
  // The background has no type in this narrow vertical sample.
  ctx.drawImage(to,54,140,3,2*(newHeight-97),26,70,456,h-97);
  ctx.drawImage(to,0,140,52,2*(newHeight-97),0,70,26,h-97);
  ctx.drawImage(to,964,140,52,2*(newHeight-97),482,70,26,h-97);
  ctx.save();ctx.beginPath();ctx.rect(26,70,456,h-97);ctx.clip();
  const fade=1-ease((ms-75)/96);
  const row=(img,y,mid,height)=>ctx.drawImage(img,54,2*(26+y-height/2),908,2*height,27,26+mid-height/2,454,height);
  const gone=prev[removed];
  ctx.globalAlpha=fade;
  row(from,gone,gone,gone===69.2?50:37);
  const done=ease(ms/87);
  if(done && fade){
    ctx.globalAlpha=done*fade;
    ctx.fillStyle='#35bf8d';ctx.beginPath();ctx.roundRect(49.7,17+gone,18,18,5);ctx.fill();
    ctx.strokeStyle='white';ctx.lineWidth=1.6;ctx.lineCap='round';ctx.lineJoin='round';
    ctx.beginPath();ctx.moveTo(54,26+gone);ctx.lineTo(57.5,29.3+gone);ctx.lineTo(63,23+gone);ctx.stroke();
  }
  ctx.globalAlpha=1;
  const buttons=$$('.check');
  next.forEach((end,i)=>{
    const start=prev[i+(i>=removed?1:0)];
    const y=start+(end-start)*f;
    row(to,end,y,end===69.2?50:37);
    buttons[i].style.transform='translateY('+(y-end)+'px)';
  });
  if(!next.length){
    ctx.globalAlpha=ease((ms-136)/130);
    band(to,70,70,newHeight-97);
  }
  ctx.restore();
}
function complete(id,manualClock=false){
  const before=mask;
  const removed=[0,1,2].filter(k=>!(before & 1<<k)).indexOf(id);
  if(removed<0)return;
  const from=sources['todo'+before];
  mask|=1<<id;
  paint();
  const to=sources['todo'+mask];
  if(motion.matches||!from?.naturalWidth||!to?.naturalWidth)return;
  const oldHeight=heights[before],newHeight=heights[mask];
  const canvas=document.createElement('canvas');
  canvas.width=1016;canvas.height=(Math.max(oldHeight,newHeight)+104)*2;
  canvas.style.cssText='position:absolute;bottom:0;left:0;width:508px;pointer-events:none';
  $('#panel').style.visibility='hidden';
  sheet.insertBefore(canvas,$('#hit'));
  const ring=document.createElement('canvas');
  ring.width=ring.height=52;
  ring.style.cssText='position:absolute;left:219px;top:5px;width:26px;pointer-events:none';
  $('.strip').append(ring);
  checking={from,to,oldHeight,newHeight,prev:rows[before],next:rows[mask],removed,canvas,ring};
  const start=performance.now();
  function step(now){
    if(now-start>=288 || motion.matches){finishCheck();return}
    checkFrame(now-start);
    checking.frame=requestAnimationFrame(step);
  }
  if(manualClock)checkFrame(0);else step(start);
}
function paint(animate=false){
  finishCheck();
  const n=rows[mask].length;
  const key=panel==='todo'?'todo'+mask:panel==='player'&&paused?'pause':panel;
  const height=({shelf:202,eyes:302,player:146,todo:heights[mask],rest:0})[panel];
  const width=panel==='shelf'?574:panel==='player'?488:456;
  sheet.getAnimations().forEach(a=>a.cancel());
  stage.dataset.panel=unit.dataset.panel=panel;
  animateLevels();
  unit.dataset.paused=String(paused);
  $('#count').hidden=mask===0&&panel!=='todo';
  $('#sound').hidden=panel!=='eyes';
  showAudio(null);
  setImage($('#base'),panel==='rest'?'rest-strip':panel==='shelf'?'shelf-strip':'player-strip');
  setImage($('#count'),'todo'+[7,3,1,0][n]+'-strip');
  setImage($('#transport'),paused?'pause-strip':'player-strip');
  if(panel!=='rest')setImage($('#panel'),key);
  sheet.style.width=width+52+'px';
  sheet.style.height=height+104+'px';
  $('#hit').replaceChildren();
  fit();
  if(panel==='todo'){
    const items=[0,1,2].filter(k=>!(mask & 1<<k));
    items.forEach((id,k)=>{
      zone(t('todoNames')[id],26+14,26+rows[mask][k]-18,width-26,36,b=>{
        const keepFocus=b.matches(':focus-visible');
        complete(id);
        if(keepFocus)($('.check')||$('[data-open=todo]')).focus({preventScroll:true});
      },'check');
    });
    zone(t('main'),26+width-77,33,32,32,()=>zoom('desktop-todo-checklist',t('main')));
  }
  if(panel==='shelf')zone(t('shelfFile'),36,103,268,50,()=>zoom('desktop-files',t('shelfFile')));
  if(panel==='eyes')zone(t('main'),26+277,26+200,164,89,()=>zoom('desktop-todo-checklist',t('main')));
  if(panel!=='eyes' && panel!=='rest')zone(t('close'),26+width-40,32,36,34,()=>openPanel('rest'));
  tabs.forEach((name,i)=>{
    const button=$('[data-open='+name+']');
    button.setAttribute('aria-label',i===1&&paused?t('resume'):t('tools')[i]);
    button.setAttribute('aria-pressed',i===1?paused:name===panel);
  });
  explain();
  if(animate && !motion.matches && panel!=='rest'){
    sheet.animate(reveal,{duration:275,easing:'cubic-bezier(.17,.83,.23,1)'});
  }
}
const reveal=[
  {clipPath:'inset(82% 27% 0 round 50px)',opacity:0},
  {clipPath:'inset(0 0 0 round 16px)',opacity:1}
];
function openPanel(next){
  if(next==='play'){paused=!paused;paint();return}
  if(next===panel){if(picker){showAudio(null);explain()}return}
  if(next==='rest'&&!motion.matches){
    const closing=sheet.animate(reveal,{direction:'reverse',duration:170,easing:'ease-in'});
    closing.onfinish=()=>{if(panel==='rest')paint()};
    panel='rest';
    return;
  }
  panel=next;
  paint(true);
}
function updatePlay(){
  $('#play').setAttribute('aria-pressed',!!guide);
  $('#play span').textContent=t(guide?'stop':'play');
}
function stopDemo(){
  if(!guide)return;
  cancelAnimationFrame(frame);
  stage.removeAttribute('data-step');
  daily.hidden=capture.hidden=target.hidden=true;
  $('#hit').inert=false;
  launcher.disabled=false;
  launcher.style.opacity='';launcher.style.transform='';
  sheet.style.opacity='';sheet.style.clipPath='';
  guide=null;tick=0;
  pointer.style.display='none';
  for(const part of [face,little]){
    part.style.removeProperty('--look-x');part.style.removeProperty('--look-y');
  }
  mask=0;panel='player';paint();updatePlay();
}
function reset(){
  stopDemo();mask=0;paused=false;position=111000;panel='player';routes.in=routes.out=0;paint(false);
}
// Playback uses only synthetic data and frames captured in the Windows app.
// It shares the island, the player and the timeline with the README exporter.
const duration=11200;
const steps=[
  [0,'player','launch',5], [2200,'rest','capture',5], [3950,'rest','pin',5],
  [4850,'todo','tasks',5], [5660,'todo','write',5], [7030,'todo','saved',1],
  [8550,'todo','done',1], [8790,'todo','done',5], [9740,'rest','return',5],
  [10020,'player','return',5]
];
const hints={
  launch:['连按两下 Ctrl，点开常用应用。','Tap Ctrl twice to bring up your apps.'],
  capture:['按 F1 框选并标注，也可以从快速启动打开截图。','Press F1 or choose Capture in Quick Launch, then mark the area.'],
  pin:['点图钉，留在桌面上对照。','Pin the selection to keep it in view.'],
  tasks:['鼠标移到任务栏的待办上。','Hover over Tasks on the taskbar.'],
  write:['想到一件事，直接写下来。','Type a task in your own words.'],
  saved:['按回车保存。需要提醒时再选时间。','Press Enter to save. Set a reminder only if you want one.'],
  done:['做完一件，勾掉一件。','Check it off when you’re done.'],
  return:['移开鼠标，面板自动收起。','Move away to close the panel.']
};
const clamp01=v=>Math.min(1,Math.max(0,v));
function seek(ms){
  const reduced=motion.matches;
  const part=(start,length)=>reduced?Number(ms>=start):ease((ms-start)/length);
  while(tick<steps.length && steps[tick][0]<=ms){
    const [,next,step,countMask]=steps[tick++];
    if(next!==panel || mask!==countMask || step==='launch'){
      panel=next;
      mask=countMask;
      paint();
    }
    stage.dataset.step=step;
    if(!poster)$('#status').textContent=hints[step][lang];
  }
  const open=panel==='todo'
    ?part(4850,265)*(1-part(9530,210))
    :ms<2200?1-part(1970,230):part(10020,300);
  sheet.style.clipPath=open<1?'inset('+82*(1-open)+'% '+27*(1-open)+'% 0 round 23px)':'';
  sheet.style.opacity=open;
  const launch=1-part(1990,230)+part(9900,300);
  launcher.style.opacity=launch;
  launcher.style.transform='translateY('+(-8*(1-launch))+'px)';
  launcher.disabled=launch<1;
  target.hidden=ms<1390 || ms>=2140;
  target.style.opacity=part(1390,220)*(1-part(1990,150));
  // Pin just inside the selection handles of the native 1080×530 frame.
  const pin=part(3920,300);
  capture.hidden=ms<2200 || ms>=9720;
  capture.style.opacity=part(2200,240)*(1-part(9500,220));
  capture.style.clipPath='inset('+11*pin+'% '+12.2*pin+'% '+26.5*pin+'% '+10.4*pin+'% round '+(1-pin)*12+'px)';
  capture.style.transform='translateY('+(3*pin)+'%) scale('+(1+.06*pin)+')';
  daily.hidden=panel!=='todo';
  if(!daily.hidden){
    // The fixed input and title stay sharp while the list changes height.
    const added=part(7030,210), checked=part(8550,90), removed=part(8660,180);
    const height=heights[5]+(heights[1]-heights[5])*added*(1-removed);
    sheet.style.height=(104+height)+'px';
    $('#day-two').style.opacity=added*(1-part(8640,120));
    const writing=ms>=5670 && ms<7030;
    $('#day-draft').hidden=$('#day-text').hidden=!writing;
    if(writing){
      const phrase='给耳机充电';
      const chars=reduced?phrase.length:Math.max(0,Math.floor((ms-5750)/135));
      $('#day-text').textContent=phrase.slice(0,chars);
    }
    $('#tick-mark').style.opacity=checked*(1-part(8640,120));
  }
  const origin=stage.getBoundingClientRect();
  const point=(node,rx,ry)=>{
    const r=node.getBoundingClientRect();
    return [r.x-origin.x+r.width*rx,r.y-origin.y+r.height*ry];
  };
  const startPoint=point(launcher,.51,.43),shot=point(launcher,.071,.792);
  const work=launcher.parentElement, pinButton=point(work,.75,.808*530/1080*840/446);
  const tab=point(unit,.76,.5);
  const editor=point(daily,.32,.8),done=point(daily,.063,100/(daily.offsetHeight||heights[1]));
  const home=point(unit,.29,.5);
  const keys=[
    [0,startPoint],[870,startPoint],[1570,shot],[2020,shot],
    [2640,point(work,.70,.585)],[3240,point(work,.75,.585)],
    [3730,pinButton],[3910,pinButton],[4750,tab],[5060,tab],
    [5620,editor],[6780,editor],[7280,tab],[7470,tab],
    [8320,done],[8680,done],[9440,tab],[10100,home],[duration,home]
  ];
  const index=keys.findIndex(k=>k[0]>ms);
  const [start,p]=keys[index<0?keys.length-1:index-1];
  const [end,q]=keys[index<0?keys.length-1:index];
  const s=part(start,Math.max(1,end-start));
  const x=p[0]+(q[0]-p[0])*s,y=p[1]+(q[1]-p[1])*s;
  pointer.style.left=x+'px';pointer.style.top=y+'px';
  pointer.style.scale=[1920,3820,5550,8510].some(t=>ms>=t&&ms<t+100)?'.83':'1';
  pointer.style.opacity=part(650,200)*(1-part(10100,180));
  if(!reduced){
    const eye=point(little,.5,.5);
    const blink=t=>1-.94*Math.sin(Math.PI*clamp01((ms-t)/200))**2;
    little.style.setProperty('--look-x',1.65*Math.tanh((x-eye[0])/120)+'px');
    little.style.setProperty('--look-y',1.6*Math.tanh((y-eye[1])/100)+'px');
    if(poster){
      stage.style.setProperty('--lid',Math.min(blink(760),blink(5030),blink(9850)));
      spectrumFrame(ms);
    }
    face.style.setProperty('--look-x','3px');
    face.style.setProperty('--look-y',3*Math.tanh((y-origin.height*.43)/(origin.height*.25))+'px');
  }
}
function run(now){
  if(!guide)return;
  const ms=Math.min(Math.max(0,now-guide.start),duration);
  seek(ms);
  if(ms>=duration)stopDemo();else frame=requestAnimationFrame(run);
}
function zoom(file,alt){
  $('#zoomed').alt=alt; setImage($('#zoomed'),file);
  $('#zoom').showModal();suspend();
}
function galleryView(){
  const item=gallery[scene];
  $$('[data-view]').forEach(btn=>{
    btn.textContent=gallery[btn.dataset.view].names[lang];
    btn.setAttribute('aria-pressed',btn.dataset.view===scene);
  });
  $('#scene-title').textContent=item.title[alternate][lang];
  $('#scene-text').textContent=item.body[alternate][lang];
  $('#swap span').textContent=item.switch[lang][alternate];
  $('#visual').dataset.scene=scene;
  $('#scene').alt=item.alt[alternate][lang];
  const next=item.files[alternate];
  setImage($('#scene'),next);
  if(!motion.matches && !poster){
    const image=$('#scene');
    image.getAnimations().forEach(a=>a.cancel());
    image.animate([{opacity:.52,transform:'translateY(6px)'},{opacity:1,transform:'none'}],{duration:210,easing:'ease-out'});
  }
  $('#visual').setAttribute('aria-label',t('zoom')+' · '+$('#scene').alt);
}
function language(){
  document.documentElement.lang=lang?'en':'zh-CN';
  document.title='Mori · '+t('headline');
  $('.skip').textContent=t('skip');
  $('#language').textContent=lang?'中文':'English';
  $('#language').lang=lang?'zh-CN':'en';
  $$('[data-key]').forEach(x=>{x.textContent=t(x.dataset.key)});
  $('#unit').setAttribute('aria-label',t('demo'));
  $('.tabs').setAttribute('aria-label',t('galleryLabel'));
  $('#zoom button').setAttribute('aria-label',t('close'));
  launcher.setAttribute('aria-label',lang?'Quick Launch · preview search results':'快速启动 · 预览搜索结果');
  updatePlay();galleryView();paint();
}
$('.skip').onclick=e=>{e.preventDefault();$('[data-open=player]').focus()};
launcher.onclick=()=>{
  stopDemo();scene='find';alternate=0;galleryView();
  zoom('launcher-search',gallery.find.alt[0][lang]);
};
$('#play').onclick=()=>{
  if(guide){stopDemo();return}
  reset();guide={start:performance.now()};tick=0;$('#hit').inert=true;
  $('#pointer').style.display=motion.matches?'none':'block';updatePlay();run(guide.start);
};
$('#language').onclick=()=>{stopDemo();lang=1-lang;language()};
$('#reset').onclick=reset;
$$('[data-audio]').forEach(b=>b.onclick=e=>{
  stopDemo();const key=b.dataset.audio;
  showAudio(picker===key?null:key);explain();
  if(picker&&e.detail===0)$('#audio-options [aria-pressed=true]').focus({preventScroll:true});
});
$$('#audio-options button').forEach((b,i)=>b.onclick=()=>{
  stopDemo();chooseRoute(i,b.matches(':focus-visible'));
});
document.addEventListener('pointerdown',e=>{
  if(picker&&!guide&&!e.target.closest('#sound')){showAudio(null);explain()}
});
document.addEventListener('focusin',e=>{
  if(picker&&!guide&&!e.target.closest('#sound')){showAudio(null);explain()}
});

$$('[data-open]').forEach(b=>{
  const key=b.dataset.open;
  b.addEventListener('pointerenter',e=>{if(!guide && key!=='play' && e.pointerType==='mouse')openPanel(key)});
  b.onclick=()=>{stopDemo();openPanel(key)};
});
$$('[data-view]').forEach(b=>b.onclick=()=>{scene=b.dataset.view; alternate=0;galleryView()});
$('#swap').onclick=()=>{alternate=1-alternate;galleryView()};
$('#visual').onclick=()=>zoom(gallery[scene].files[alternate],$('#scene').alt);
$('#zoom').onclick=e=>{if(e.target===$('#zoom'))$('#zoom').close()};
document.addEventListener('keydown',e=>{
  if(e.key==='Escape'&&!$('#zoom').open){
    if(!unit.contains(document.activeElement)&&!unit.matches(':hover')&&!guide)return;
    stopDemo();
    if(picker){const before=picker;showAudio(null);explain();$('[data-audio='+before+']').focus();return}
    const last=panel==='rest'?'player':panel;
    openPanel('rest');$('[data-open='+last+']').focus({preventScroll:true});
  }
});
let lookFrame=0;
document.addEventListener('pointermove',e=>{
  if(!inView || document.hidden || $('#zoom').open || motion.matches || e.pointerType!=='mouse'||guide)return;
  if(lookFrame)return;
  lookFrame=requestAnimationFrame(()=>{
    lookFrame=0;
    const r=$('.mark').getBoundingClientRect();
    const dx=e.clientX-r.left-r.width/2,dy=e.clientY-r.top-r.height/2;
    const mag=Math.max(220,Math.hypot(dx,dy));
    $('.face').style.setProperty('--look-x',.036*r.width*dx/mag+'px');
    $('.face').style.setProperty('--look-y',.036*r.width*dy/mag+'px');
    const eye=$('.little-eyes').getBoundingClientRect();
    const x=e.clientX-eye.left-eye.width/2,y=e.clientY-eye.top-eye.height/2;
    const dist=Math.max(80,Math.hypot(x,y));
    $('.little-eyes').style.setProperty('--look-x',1.5*x/dist+'px');
    $('.little-eyes').style.setProperty('--look-y',1.4*y/dist+'px');
  });
});
let inView=true;
function suspend(){
  const hidden=document.hidden||!inView||$('#zoom').open;
  stage.toggleAttribute('data-asleep',hidden);
  if(hidden)stopDemo();
  animateLevels();
}
if(!poster&&'IntersectionObserver' in window){
  new IntersectionObserver(entries=>{inView=entries[0].isIntersecting;suspend()}).observe($('.stage'));
}
document.addEventListener('visibilitychange',suspend);
$('#zoom').addEventListener('close',suspend);
motion.addEventListener('change',()=>{stopDemo();finishCheck();paint()});
window.addEventListener('resize',fit);
document.fonts.ready.then(fit);
language();
['eyes','todo0','todo1','todo2','todo3','todo4','todo5','todo6','todo7','eyes','shelf','player','pause','rest-strip','pause-strip','shelf-strip','todo1-strip','todo3-strip','todo7-strip'].forEach(load);
