// The README adds a caption rail to the same timeline as the offline demo.
module.exports = async function readme(compact) {
  if (!poster) throw Error('Cover layout was not initialized');
  // Use the launcher's own artwork. Coordinates follow graphics/pack.rs.
  const items = [
    ['快速启动', '连按两下 Ctrl，常用应用在眼前', 'Quick Launch', 'Tap Ctrl twice to see your apps', 1088, 718],
    ['截图与贴图', '框选、标注，贴在旁边对照', 'Screenshots', 'Mark a detail and pin it in view', 40, 44],
    ['任务栏待办', '写下要做的事，回车保存', 'Taskbar tasks', 'Type a task and press Enter', 739, 381]
  ];
  const style = document.createElement('style');
  style.textContent = `
    [data-cover] .brand { display:grid; gap:80px; left:108px; width:656px; top:45%; }
    .cue { display:flex; align-items:center; gap:38px; }
    .cue .tile { width:112px; height:110px; overflow:hidden; flex:none }
    .cue .tile img { width:506.8px; height:380.1px; display:block; max-width:none }
    .cue strong { font-weight:600; display:block; color:#142235; font-size:60px; line-height:1.22; }
    .cue span { color:#3a4e66; font-size:34px; line-height:1.38; display:block; margin-top:14px; }
    :lang(en) .cue strong { font-size:54px; letter-spacing:-1.2px }
    :lang(en) .cue span { font-size:30px }
    [data-compact] .brand { top:72px; left:74px; width:852px; height:166px; transform:none; text-align:left }
    [data-compact] .cue { grid-area:1 / 1; gap:40px }
    [data-compact] .cue strong { font-size:64px }
    [data-compact] .cue span { font-size:40px }
    [data-compact]:lang(en) .cue span { font-size:36px }
  `;
  document.head.append(style);
  const brand = document.querySelector('.brand');
  brand.replaceChildren();
  const cues = items.map(([zh, sub, en, detail, x, y]) => {
    const row = document.createElement('div');
    row.className = 'cue';
    const tile = document.createElement('div');
    tile.className = 'tile';
    const icon = new Image();
    icon.src = '../../assets/native/launcher/command-icons.png';
    icon.style.transform = 'translate(' + -x * .35 + 'px,' + -y * .35 + 'px)';
    tile.append(icon);
    const text = document.createElement('div');
    const name = document.createElement('strong');
    name.textContent = lang ? en : zh;
    const action = document.createElement('span');
    action.textContent = lang ? detail : sub;
    text.append(name, action);
    row.append(tile, text);
    brand.append(row);
    return row;
  });
  pointer.style.display = 'block';
  window.readmeFrame = ms => {
    seek(ms);
    const part = start => ease((ms - start) / 270);
    const shot = part(2030), task = part(4610), back = part(9760);
    const focus = [1 - shot + back, shot - task, task - back];
    cues.forEach((row,i) => {
      row.style.opacity = compact ? focus[i] : .83 + .17 * focus[i];
      row.style.transform = 'translateY(' + (compact ? (1 - focus[i])*12 : 0) + 'px)';
      row.querySelector('strong').style.color = focus[i] > .55 ? '#102038' : '#354960';
    });
  };
  window.readmeFrame(0);
  await Promise.all([...Object.values(sources), ...document.images].map(img=>img.decode()));
  await document.fonts.ready;
  if (cues.some(c=>c.scrollWidth>c.clientWidth+1 || c.querySelector('span').clientHeight>68)) {
    throw Error('README caption overflows');
  }
  return duration;
};
