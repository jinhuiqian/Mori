// Make one offline HTML preview. Uses Node's standard library only.
const fs=require('node:fs');
const path=require('node:path');
const crypto=require('node:crypto');
const here=(...parts)=>path.resolve(__dirname,...parts);
const read=name=>fs.readFileSync(here(name),'utf8').replace(/\r\n/g,'\n');
const uri=(name,type)=>'data:'+type+';base64,'+fs.readFileSync(here(name)).toString('base64');
const output=here('../../artifacts/showcase');
const icon=uri('../../assets/brand/mori-64.png','image/png');
const fonts='../../apps/android/app/src/main/res/font/';
const css=read('style.css')
  .replace(/^@font-face\{font-family:Noto;.*\n/gm,'') // Use the reader's local CJK font.
  .replace(/url\(studio\.svg\)/g,'url('+uri('studio.svg','image/svg+xml')+')')
  .replace(/url\([^)]*\/(mori_geist_\w+\.ttf)\)/g,(_,name)=>'url('+uri(fonts+name,'font/ttf')+')');
const files={};
// Local screenshots next to the demo must never become release attachments.
const reviewed=JSON.parse(read('../../assets/notices/review.json'));
for(const file of Object.keys(reviewed).sort()){
  const match=/^docs\/showcase\/ui\/([a-z0-9-]+)\.png$/.exec(file);
  if(!match)continue;
  const bytes=fs.readFileSync(here('../../'+file));
  if(crypto.createHash('sha256').update(bytes).digest('hex')!==reviewed[file].toLowerCase()){
    throw Error('Unreviewed showcase image: '+file);
  }
  files[match[1]]='data:image/png;base64,'+bytes.toString('base64');
}
const script="window.moriFiles="+JSON.stringify(files)+";\n"+
  "for(const img of document.querySelectorAll('[data-photo]'))img.src=window.moriFiles[img.dataset.photo];\n"+
  read('tour.js');
if(/<\/script/i.test(script))throw Error('Unexpected script terminator');
const digest=crypto.createHash('sha256').update(script).digest('base64');
const notices=['../../LICENSE','../../assets/notices/shared/Artwork.txt',
  '../../assets/native/licenses/MaterialIcons.txt',
  '../../apps/android/app/src/main/assets/licenses/Geist-OFL.txt']
  .map(read).concat('Music panel thumbnail: Sam Lee, 不是對手 · 絕對痴心.手放開. https://music.apple.com/us/song/1648091213 — artwork belongs to its rights holder. Silent interface demo.')
  .join('\n\n').replace(/&/g,'&amp;').replace(/</g,'&lt;');
const page=read('index.html')
  .replace(/content="default-src [^"]*"/,
    'content="default-src \'none\'; img-src data:; style-src \'unsafe-inline\'; font-src data:; script-src \'sha256-'+digest+'\'; base-uri \'none\'; form-action \'none\'"')
  .replaceAll('../../assets/brand/mori-64.png',icon)
  .replace('<link rel="stylesheet" href="style.css">',()=>'<style>'+css+'</style>')
  .replace('<script defer src="tour.js"></script>','')
  .replace(/src="ui\/([\w-]+)\.png"/g,(_,key)=>{
    if(!Object.hasOwn(files,key))throw Error('Missing showcase image: '+key);
    return 'data-photo="'+key+'"';
  })
  .replace('</body>',()=>'<template id="licenses">'+notices+'</template>\n<script>'+script+'</script>\n</body>');
if(require.main===module){
  fs.mkdirSync(output,{recursive:true});
  const result=path.join(output,'Mori.html');
  fs.writeFileSync(result,page);
  console.log(result);
}
module.exports=page;
