"""Local, deterministic failure injection for the production Pocket shell. Run from the repo root."""
import functools
import http.server
import json
from pathlib import Path
import threading
from playwright.sync_api import sync_playwright

class Static(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args):
        pass

PROBE = r"""async n => {
  let failed = [];
  const check = (v, name) => { if (!v) failed.push(name); };
  const frame = () => new Promise(resolve => requestAnimationFrame(resolve));
  const sync = async (next,delivery) => {
    rpc = async () => ({device, pin, delivery, devices:[{id:device,online:true,connected:true,level:2}],view:next});
    await pollOnce(generation);
    clearTimeout(timer);
  };
  device='pc'; pin='t'; control=connected=true;
  view={title:'标题'.repeat(140),thread:pin,scope:'scope',turn:'turn',independent:true,uploads:true,
    prefs:{model:'alpha'.repeat(20),effort:'xhigh'},adjustable:true,messageAckSupported:true,
    rows:Array.from({length:n},(_,i)=>({user:i%2===0,text:i+' 界面，检查 👩‍💻 '+ 'abc'.repeat(33)}))};
  view.rows.push({text:'<img src=x onerror=alert(1)> https://example.org/'+ 'c'.repeat(n)+'\n\n|a|b|\n|---|---|\n|c|d|\n\n~~~sh\n'+'x'.repeat(n)+'\n~~~'});
  view.stats={usage:12400,window:258400};
  const savedRows=view.rows;
  const initial = view.prefs;
  const levelsForTest=['none','minimal','low','medium','high','xhigh','max','ultra','persistent'];
  view.choices=[{id:initial.model,levels:levelsForTest},{id:'other',levels:[],saved:''}];
  view.rows=[];
  render();settings();await frame();
  const slider=$('#contents input[type=range]'), selectModel=$('#contents select');
  check(!prefs && slider.value==='6' && !slider.disabled,'open-no-effort-write');
  const rail=$('.ticks').getBoundingClientRect();
  for (const [i,mark] of [...document.querySelectorAll('.ticks button')].entries()) {
    const box=mark.getBoundingClientRect();
    check(Math.abs(box.x+box.width/2-rail.x-rail.width*i/9)<=1 && box.width>=24 && box.height>=40,
      'effort-position-'+i);
    mark.click();
    check(prefs.effort===(levelsForTest[i-1]||'') && +slider.value===i &&
      mark.getAttribute('aria-pressed')==='true' && document.querySelectorAll('.mark[aria-pressed=true]').length===1,
      'effort-mark-'+i);
  }
  view.choices=[...view.choices].reverse();
  selectModel.value='1';selectModel.dispatchEvent(new Event('change'));
  check(slider.disabled && !slider.offsetWidth && prefs.effort==='' && prefs.model==='other',
      'effort-stable-picker-and-no-levels');
  check($('#contents').scrollWidth <= $('#contents').clientWidth+1,'effort-width');
  closeSheet();delete view.choices;prefs=null;
  view.rows=[];
  view.threads=[{id:'t',title:'Home'},{id:'a',title:'Batch',state:'running'},
    {id:'b',title:'Batch',state:'review'},null,{id:'c',title:'Private QA'}];
  render();menu();
  const chooser=$('#threadChoices'), search=$('#threadSearch');
  const task=chooser.querySelector('[data-thread=a]'),review=chooser.querySelector('[data-thread=b]');
  check(chooser.children.length===4 && task.dataset.state==='running' && review.dataset.state==='review'
    && task.textContent.includes('#a') && review.textContent.includes('#b'),'distinct-task-states');
  search.value='Batch';search.dispatchEvent(new Event('input'));
  check(chooser.querySelector('[data-thread=t]').hidden && !task.hidden,'search-thread');
  view.threads=[view.threads[2],{id:'a',title:'Batch',state:'finished'},view.threads[0]];
  render();
  check(chooser.children[1]===task && task.dataset.state==='finished' && chooser.firstElementChild===review
    && !chooser.querySelector('[data-thread=c]') && search.value==='Batch' && !task.hidden,'stable-task-update');
  control=false;render();
  check(!chooser.children.length,'no-tasks-read-only');
  control=true;closeSheet();delete view.threads;
  const command='cargo test --locked';
  view.rows=[{text:'~~~pwsh\r\n'+command+'\r\n~~~\n~~~sh\nline one\nline two\n~~~\n~~~rust\nfn main() {}\n~~~\n~~~text\n'+'相'.repeat(52)+'\n~~~'}];
  render();
  const short = rows.querySelector('pre.quickCode');
  check(short && rows.querySelectorAll('pre.quickCode').length===1 &&
    short.querySelector('span').textContent===command && !short.querySelector('b'),'single-line-shell');
  check(!short || (short.offsetHeight<=56 && short.querySelector('button').offsetHeight>=44 &&
    short.querySelector('button').offsetWidth>=44 && short.scrollWidth <= short.clientWidth+1),'short-shell-layout');
  check(rows.querySelectorAll('pre b').length===3 && rows.querySelector('pre[data-shell] b'),'long-code-label');
  let copied='';
  Object.defineProperty(navigator,'clipboard',{configurable:true,value:{writeText:async s=>{copied=s;}}});
  short?.querySelector('button')?.click();
  await Promise.resolve();
  check(copied===command && short?.querySelector('button[data-copied]'),'copy-command');
  rows.querySelector('pre[data-shell] b button')?.click();
  await Promise.resolve();
  check(copied==='line one\nline two','copy-long-code');
  delete navigator.clipboard;
  active=false;
  const questions=[{title:"View?", options:["Small","Detailed"]},
                   {title:"Theme?", options:["Dark","Light, <img src=x> "+'详细'.repeat(36)]}];
  const text=questions.map(q=>q.title+q.options.map(o=>'\n- '+o).join('')).join('\n\n');
  view.rows=[{text},{questions,text,turnId:"q"},{questions,text,truncated:true},{questions,text:text+'\nother'}];
  render();await frame();
  const options=[...rows.querySelectorAll('.asyncGroup button')];
  check(options.length===4 && !rows.querySelector('img') && options.every(b=>b.clientHeight>=44 &&
    b.scrollWidth<=b.clientWidth+1 && b.getAttribute('aria-pressed')==='false'),'option-bounds');
  promptBox.value='Note';changeDraft();
  options[0].click();options[2].click();options[1].click();
  check(promptBox.value==='Note\n1. Detailed\n2. Dark' && !pending && options[1].getAttribute('aria-pressed')==='true',
    'draft-no-send');
  render();
  check(rows.contains(options[0]),'choice-survives-refresh');
  options[2].click();
  check(promptBox.value==='Note\n1. Detailed','untoggle');
  promptBox.value+=' edited';changeDraft();options[2].click();
  check(promptBox.value==='Note\n1. Detailed edited\n2. Dark','preserve-edits');
  let draft=promptBox.value;
  const priorView=view;
  leave();view=priorView;render();
  const restored=[...rows.querySelectorAll('.asyncGroup button')];
  check(promptBox.value===draft && restored[2]?.getAttribute('aria-pressed')==='true','restore-other-thread');
  restored[2].click();
  check(promptBox.value==='Note\n1. Detailed edited','restore-edit-in-place');
  draft=promptBox.value;
  options.splice(0,options.length,...restored);
  voiceMode(true);options[1].click();voiceMode(false);
  connected=false;changeDraft();options[0].click();
  check(options[0].disabled && promptBox.value===draft,'offline-choice');
  connected=true;
  control=false;render();options[0].click();
  check(!rows.contains(options[0]) && !rows.querySelector('.asyncGroup') && promptBox.value===draft,'revoked-choice');
  control=true;render();options[2].click();
  check(promptBox.value===draft,'discarded-selection');
  promptBox.value='';changeDraft();
  view.rows=savedRows;active=false;
  render();
  await frame(); await frame();
  const usageRow=$('#metrics').children[2];
  const head=rows.querySelector('pre b');
  check(head && head.getBoundingClientRect().height<=32,'compact-code-header');
  check(usageRow.lastChild.textContent==='12K/258K' && usageRow.title.includes('12400 / 258400') &&
    usageRow.firstChild.textContent.includes('5%'),'context-counts');
  check(usageRow.lastChild.scrollWidth<=usageRow.lastChild.clientWidth+1,'context-layout');
  if(document.body.classList.contains('compact'))check($('#shortContext').offsetWidth>0,'landscape-tokens');
  showStats({...view.stats,elapsed:3});
  check($('#metrics').children[2]===usageRow,'stable-context-node');
  showStats({usage:1050});
  check(usageRow.lastChild.textContent==='1.1K' && !usageRow.classList.contains('meter'),'context-provider-no-limit');
  showStats(view.stats);
  check(!rows.querySelector('img') && rows.querySelector('pre[data-shell]') && rows.querySelector('table'), 'markdown');
  for(const node of [document.body,timeline,$('.toolbar'),$('footer')])
    check(node.scrollWidth <= node.clientWidth+1, 'width-'+(node.id||node.tagName));
  const usable=()=>$('#send').getBoundingClientRect().bottom<=innerHeight+1 && timeline.clientHeight>=60;
  check(usable(),'viewport');
  check(latest.disabled && gap()<=1,'jump-initial');
  timeline.scrollTop=0;await frame();await frame();
  check(!latest.disabled,'jump-reveal');
  const pos=latest.getBoundingClientRect();
  const footer=$('footer').getBoundingClientRect(), jumpStyle=getComputedStyle(latest);
  check(pos.width>=44 && pos.height>=44 && pos.bottom<=timeline.getBoundingClientRect().bottom+1 &&
    pos.bottom<=footer.top+1 && Math.abs(pos.left+pos.width/2-footer.left-footer.width/2)<=1,'jump-position');
  check(jumpStyle.backgroundColor==='rgba(0, 0, 0, 0)' && jumpStyle.borderTopWidth==='0px' &&
    jumpStyle.boxShadow==='none','jump-without-box');
  view.rows.push({text:'new while reading'});render();await frame();
  check(timeline.scrollTop<2,'jump-wont-steal');
  latest.click();
  if(matchMedia('(prefers-reduced-motion:reduce)').matches){
    check(gap()<=1 && latest.disabled,'jump-reduced');
  }else{
    await frame();
    view.rows.push({text:'more '.repeat(120)});
    render();
    await new Promise(resolve=>setTimeout(resolve,260));
  }
  check(gap()<=1 && latest.disabled,'jump-latest');
  timeline.scrollTop=0;await frame();await frame();latest.click();
  timeline.dispatchEvent(new Event('touchstart'));timeline.scrollTop=30;
  await frame();await frame();
  check(Math.abs(timeline.scrollTop-30)<=1 && !latest.disabled,'jump-interrupt');
  follow(true);await frame();await frame();
  promptBox.value='multi\n'.repeat(12);changeDraft();
  check(usable(),'multiline');
  file=new File(['a'],'image.jpg');changeDraft();
  check(usable(),'multiline-file');
  file=null;changeDraft();
  if(matchMedia('(prefers-reduced-motion:reduce)').matches)
    check(getComputedStyle($('#status')).transitionDuration==='0s','reduced');
  const first=rows.firstChild;
  const samples=[], next=[];
  for(let i=0;i<24;i++){
    promptBox.value='repeat';changeDraft();
    rpc=async()=>({});
    const start=performance.now();
    send();
    check($('#pending article') && $('#send').disabled,'synchronous');
    samples.push(performance.now()-start);
    await frame();next.push(performance.now()-start);
    const updated={...view,rows:[...view.rows,{user:true,text:'repeat'}]};
    const ack={id:pending.id,accepted:true};
    if (i%3===0) {
      await sync({...view,messageAck:{id:'stale',accepted:true}});
      check(!!pending && !!$('#pending article'),'wrong-id');
    }
    if (i%4===1) {
      await sync({...view,messageAck:ack});
      check(!pending && Array.from(timeline.querySelectorAll('article.me')).filter(n=>n.textContent.startsWith('repeat')).length===i+1,'ack-before-row');
      await sync({...updated,messageAck:ack});
      check(Array.from(timeline.querySelectorAll('article.me')).filter(n=>n.textContent.startsWith('repeat')).length===i+1,'after-early-ack');
    } else if(i%2===0){
      await sync(updated);
      check(!$('#pending article') && !!pending,'duplicate-while-waiting');
      await sync({...updated,messageAck:ack});
    } else {
      await sync({...updated,messageAck:ack});
    }
    check(!pending && rows.children.length===updated.rows.length,'ack');
    await frame();
  }
  check(first===rows.firstChild,'reuse');
  promptBox.value='original';changeDraft();send();
  promptBox.value='followup';
  await sync({...view,messageAck:{id:pending.id,accepted:false}});
  check(promptBox.value==='original\nfollowup','failure-merge');
  for(const size of [0,48*1024*1024+1]){
    $('#picker').onchange({target:{files:[{size}]}});
    check(!file,'size');
  }
  file=new File(['fails'],'file.txt');changeDraft();
  rpc=async()=>({offset:0});
  await send();
  check(file?.name==='file.txt' && !pending && promptBox.value==='original\nfollowup','failed-file');
  file=null;promptBox.value='';changeDraft();
  // Exercise the independent controls on a busy PC, including a turn
  // ending during a tap and a permission change during the first chunk.
  const beforeBusy=view;
  const busy={...view,busy:true,steerSupported:true,queueSupported:true,queuedCount:3,turn:'run1'};
  let actions=[];
  const captureAction=async b=>{actions.push(b);return {};};
  view=busy;promptBox.value='follow-up';render();await frame();
  check(!$('#halt') && !$('#queue') && !$('#fast'),'no-duplicate-actions');
  for(const id of ['#send']){
    const r=$(id).getBoundingClientRect();
    check(r.height>=44 && r.x>=0 && r.right<=innerWidth+1 && r.bottom<=innerHeight+1,'busy-bounds-'+id);
  }
  check(usable() && $('#progress span').textContent.includes('3') && $('#progress').scrollWidth<=$('#progress').clientWidth+1,'busy-viewport');
  rpc=captureAction;
  $('#send').dispatchEvent(new Event('pointerdown'));
  view=beforeBusy;render();$('#send').click();
  check(!pending && !actions.length && promptBox.value==='follow-up','ended-on-pointer');
  view=busy;render();$('#send').dispatchEvent(new Event('pointerdown'));
  view={...busy,turn:'run2'};render();$('#send').click();
  check(!pending && !actions.length && promptBox.value==='follow-up','different-turn-steer');
  $('#send').click();
  check(!pending?.queued && actions.length===1 && actions[0]?.action.steer===true &&
    actions[0].action.turn==='run2' && !actions[0].action.queue,'steer-followup');
  check(!actions[0].action.preferences,'no-stale-settings');
  await sync(undefined,{messageAck:{id:'older',accepted:true}});
  check(!!pending,'old-receipt-skipped');
  await sync(undefined,{messageAck:{id:pending.id,accepted:true}});
  check(!pending && confirmed.lastChild?.querySelector('small').textContent===t('电脑已接收','Received'),'steer-receipt');
  for(const node of [...confirmed.children])forgetEcho(node);
  promptBox.value='steer';changeDraft();rpc=captureAction;
  promptBox.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',metaKey:true}));
  check(actions.length===2 && actions[1]?.action.steer && !actions[1].action.queue,'steer-explicit');
  finish(false);
  view={...busy,turn:''};render();
  check(primaryMode()==='blocked' && $('#send').disabled,'early-no-queue');
  view={...busy,scope:''};render();
  check(primaryMode()==='blocked' && $('#send').disabled,'scope-required');
  view={...busy,approval:'old',request:'read'};render();
  $('#deny').dispatchEvent(new Event('pointerdown'));
  view={...view,approval:'new'};render();$('#deny').click();
  check(actions.length===2,'approval-changed');
  promptBox.value='';view=busy;render();
  check(primaryMode()==='stop' && $('#send').classList.contains('stop'),'busy-blank-stop');
  const ask={answerable:true,turnId:busy.turn,questionId:'q1',text:'Size?\n- L\n- S\n\nTone?\n- A\n- B',
    questions:[{title:'Size?',options:['L','S']},{title:'Tone?',options:['A','B']}]};
  const multi={title:'想看哪些内容？',options:['运行结果','改动对比','检查记录','测试报告','性能分析','错误日志','受影响文件','后续建议']};
  view={...busy,rows:[{...ask,multiAnswer:true,questions:[multi],questionId:'m1',text:multi.title+'\n- '+multi.options.join('\n- ')}]};
  actions=[];rpc=captureAction;render();
  const picks=quick.querySelectorAll('.answer');
  picks[4].click();picks[1].click();
  const filter=quick.querySelector('.filterOptions input');
  filter.value='运行';filter.dispatchEvent(new Event('input'));quick.querySelector('.pickAll').click();
  filter.value='';filter.dispatchEvent(new Event('input'));
  quick.querySelector('.pickFold').click();quick.querySelector('.pickToggle').click();
  check(!pending && quick.querySelectorAll('[aria-pressed=true]').length===3,'filtered-choices');
  quick.querySelector('.pickSend').click();quick.querySelector('.pickSend').click();
  check(actions.length===1 && actions[0].action.picks.join(',')==='0,1,4' &&
    actions[0].action.text==='运行结果\n改动对比\n性能分析','multi-choice-order-once');
  finish(false);
  const fragment=document.createElement('article');
  inline(fragment,'[local](http://localhost:3000) [unsafe](javascript:invalid) [file](src/main.rs:25)');
  check(fragment.querySelectorAll('a').length===1 && fragment.querySelectorAll('button.messageLink').length===2,'link-targets');
  const bubble=document.createElement('span');
  const raw='看 [定位](src/lib.rs#L9) 与 `G:\\项目 A\\foo.rs`，http://localhost:4123。';
  userLinks(bubble,raw);
  check(bubble.textContent===raw&&bubble.querySelectorAll('.messageLink').length===3&&
    bubble.querySelector('button').title==='src/lib.rs#L9'&&bubble.querySelector('a').hostname==='localhost','bubble-link-labels');
  const mixed=document.createElement('span');
  const content='预览：localhost:8080，127.0.0.1:4173/test。src/demo.rs:13 与 localhost:80@elsewhere.invalid。';
  literalLinks(mixed,content);
  check(mixed.textContent===content && mixed.querySelectorAll('a').length===2 &&
    mixed.querySelector('a').href==='http://localhost:8080/' &&
    mixed.querySelector('button')?.title==='src/demo.rs:13','loopback-and-relative-file-links');
  const saved='1. S\n2. A';
  const originalFile=file=new File([new Uint8Array(3)],'private.txt');
  promptBox.value=saved;view={...busy,rows:[ask]};render();await frame();
  let buttons=quick.querySelectorAll('.asyncGroup button');
  check(!quick.hidden && buttons.length===4 && $('#rows article').hidden && quick.getBoundingClientRect().bottom<=$('footer').getBoundingClientRect().top+1,'live-question-bounds');
  actions=[];rpc=captureAction;
  buttons[1].click();
  check(actions.length===0 && promptBox.value===saved && file===originalFile,'pick-incomplete');
  render();buttons[2].click();buttons[2].click();
  check(actions.length===1 && actions[0].action.answerTo==='q1' && actions[0].action.steer &&
    !actions[0].action.attachment && !actions[0].action.preferences && actions[0].action.text===saved &&
    actions[0].action.picks.join(',')==='1,0' && pending?.choice && promptBox.value===saved && file===originalFile,'live-question-send-once');
  finish(false);
  check(promptBox.value===saved && file===originalFile,'live-question-rejected');
  view={...busy,rows:[{...ask,questionId:'q2'}]};render();
  buttons[2].click();
  check(!pending && actions.length===1 && quick.querySelectorAll('[aria-pressed=true]').length===0,'no-stale-answers');
  const choices=quick.querySelectorAll('.asyncGroup button');choices[1].click();choices[2].click();
  const stale={...view,messageAck:{id:pending.id,accepted:true}};
  await sync(stale);
  check(!pending && quick.hidden && !rows.querySelector('.asyncGroup'),'accepted-question-not-reactivated');
  await sync({...busy,rows:[{...ask,questionId:'q2'},{user:true,text:saved}]});
  check(!rows.querySelector('.asyncGroup') && rows.textContent.includes('Size?'),'answered-question-is-history');
  check(!pending && quick.hidden && promptBox.value===saved && file===originalFile,'live-question-draft-preserved');
  for(const node of [...confirmed.children])forgetEcho(node);
  for (const delta of [{turn:'next'},{scope:'changed'},{steerSupported:false},{uploads:false},{busy:false}]) {
    actions=[];view=busy;file=new File([new Uint8Array(246000)],'queued.txt');promptBox.value='with file';render();
    rpc=async body=>{
      actions.push(body.op);
      if(body.op==='upload') {
        view={...view,...delta};
        return {offset:245760,complete:false};
      }
      return {};
    };
    await send('steer');
    check(actions.join(',')==='upload,discard' && !pending && file?.name==='queued.txt' && promptBox.value==='with file','chunk-change-'+Object.keys(delta)[0]);
  }
  file=null;promptBox.value='';view=beforeBusy;render();
  check($('#progress').hidden && !$('#queue') && !$('#halt'),'no-idle-controls');
  const old=++generation;
  let deliver;
  rpc=()=>new Promise(resolve=>deliver=resolve);
  const delay=pollOnce(old);
  generation++;
  deliver({devices:[],view:{rows:[]}});
  await delay;
  check(active && view.thread==='t','stale');
  const handlers={};
  const track={stop:()=>{window.stopped=true;},addEventListener:(name,fn)=>handlers[name]=fn};
  const stream = {getTracks:()=>[track]};
  if (!navigator.mediaDevices) Object.defineProperty(navigator,'mediaDevices',{value:{}});
  Object.defineProperty(navigator.mediaDevices,'getUserMedia',{value:async()=>stream});
  function weak(size=8000,volume=24) {
    const raw=new ArrayBuffer(44+size*2),data=new DataView(raw);
    const tag=(at,text)=>{for(let i=0;i<text.length;i++)data.setUint8(at+i,text.charCodeAt(i));};
    tag(0,'RIFF');data.setUint32(4,raw.byteLength-8,true);tag(8,'WAVEfmt ');
    data.setUint32(16,16,true);data.setUint16(20,1,true);data.setUint16(22,1,true);
    data.setUint32(24,16000,true);data.setUint32(28,32000,true);
    data.setUint16(32,2,true);data.setUint16(34,16,true);tag(36,'data');data.setUint32(40,size*2,true);
    for(let i=0;i<size;i++)data.setInt16(44+i*2,Math.sin(i*.15)*volume,true);
    if(volume)data.setInt16(44+640,31900,true); // a loud tap on an otherwise quiet recording
    return new Blob([raw],{type:'audio/wav'});
  }
  let sample=weak();
  const encoded=async()=>{const end=performance.now()+4000;while(encoding && performance.now()<end)await frame();};
  window.MediaRecorder=class {
    start(){this.state='recording';}
    stop(){this.ondataavailable({data:sample});this.onstop();}
  };
  hold.setPointerCapture=()=>{};
  const down = () => hold.onpointerdown({isPrimary:true,button:0,pointerId:1,clientY:200,preventDefault(){}});
  voiceMode(true);await down();
  check(recording?.recorder?.state==='recording','record');
  hold.onpointerup({pointerId:1,clientY:51});
  check(window.stopped && !file && !recording,'cancel');
  for (const why of ['mute','ended']) {
    window.stopped=false;
    await down();
    handlers[why]();
    hold.onpointerup({pointerId:1,clientY:200});
    check(window.stopped && !file && !recording,'interruption-'+why);
  }
  await down();
  const oldRecorder=recording.recorder;
  let finishLater;
  oldRecorder.stop=()=>{finishLater=()=>{oldRecorder.ondataavailable({data:new Blob(['old'])});oldRecorder.onstop();};};
  hold.onpointerup({pointerId:1,clientY:200});
  await down();
  finishLater();
  check(!!recording && !file,'stale-voice');
  endRecord(true);
  await down(); hold.onpointerup({pointerId:1,clientY:200});
  await encoded();
  check(file && /^voice-1s-[a-f0-9]+\.wav$/.test(file.name) && file.type==='audio/wav','voice-name');
  if(file){
    const data=new DataView(await file.arrayBuffer());
    const values=new Int16Array(data.buffer,44);
    check(data.getUint32(24,true)===16000 && data.getUint16(22,true)===1 &&
      data.getUint16(34,true)===16 && data.getUint32(40,true)===file.size-44,'voice-type');
    check(Math.max(...values.slice(-3200))>10500 && Math.max(...values)<=32000,'voice-gain');
  }
  let played=false;
  window.Audio=class {play(){played=true;return Promise.resolve();}pause(){}};
  $('#listen').click();
  check(isVoice(file) && played,'preview');
  stopSound();file=null;
  for (sample of [weak(8000,0),weak(1000),new Blob(['broken'])]) {
    voiceMode(true);await down();hold.onpointerup({pointerId:1,clientY:200});
    await encoded();check(!file && !encoding,'voice-invalid');
  }
  voiceMode(false);
  check(forkButton.hidden,'legacy-no-fork');
  view.forkSupported=true;
  view.rows[1].turnId='turn-a';
  render();
  const origin={...view};
  promptBox.value='do not copy me';file=new File(['private'],'unsent.txt');changeDraft();
  check(!forkButton.hidden && !forkButton.disabled && !!rows.querySelector('.forkTurn'),'fork-entry');
  check($('#create').getBoundingClientRect().right<=innerWidth && $('#state').clientWidth>20,'fork-layout');
  let sent=[];
  rpc=async body=>{sent.push(body);return {};};
  rows.querySelector('.forkTurn').click();
  forkButton.click();await Promise.resolve();
  const firstFork=branch.id;
  check(sent.length===1 && sent[0].action.afterTurnId==='turn-a' && sent[0].pin==='t' &&
    !JSON.stringify(sent[0]).includes('do not copy') && !sent[0].action.preferences,'fork-single');
  await sync({...view,forkAck:{id:'stale',accepted:true,thread:'wrong'}});
  check(branch?.id===firstFork && view.thread==='t','fork-ignore-old');
  await sync({...view,forkAck:{id:firstFork,accepted:false}});
  check(!branch && promptBox.value==='do not copy me' && file.name==='unsent.txt','fork-denied');
  rpc=async body=>{sent.push(body);return {};};
  await forkConversation();
  check(sent.length===2 && !sent[1].action.afterTurnId,'fork-head');
  await sync({...view,forkAck:{id:branch.id,accepted:true,thread:'new-thread'}});
  check(pin==='new-thread' && !branch && $('#welcome').hidden && !promptBox.value && !file,'fork-switch');
  await sync({...origin,thread:pin,rows:origin.rows.slice(0,2)});
  check(rows.childElementCount===2 && !promptBox.value && !file,'fork-cut');
  select('pc','t');await sync(origin);
  check(promptBox.value==='do not copy me' && file.name==='unsent.txt' && rows.childElementCount>2,'fork-restore');
  const last=[...view.rows].reverse().find(r=>r.user);
  last.turnId='last-user';view.rewindTurnId=last.turnId;
  last.truncated=true;
  rpc=async body=>{sent.push(body);return {};};
  await forkConversation(undefined,true);
  check(!branch && sent.length===2,'no-truncated-rewind');
  last.truncated=false;
  await forkConversation(undefined,true);
  check(sent.length===3 && sent[2].action.beforeTurnId===last.turnId && !sent[2].action.text &&
    !sent[2].action.afterTurnId && !sent[2].action.preferences,'undo-visible-only');
  await sync({...view,forkAck:{id:branch.id,accepted:true,thread:'edit-prior'}});
  await sync({...origin,thread:pin,rows:[]});
  check(promptBox.value===last.text && !file && !pending,'undo-prompt');
  select('pc','t');await sync(origin);
  check(promptBox.value==='do not copy me' && file?.name==='unsent.txt','undo-saved');
  file=null;
  // Offline while still authorized vs. loss of the previous grant.
  promptBox.value='preserve locally';changeDraft();
  const restore=view;
  rpc=async()=>({device,pin,devices:[{id:device,online:false,connected:true,level:2}]});
  await pollOnce(generation); clearTimeout(timer);
  check(!active && $('#pending').childElementCount===0,'offline');
  device='pc'; pin='t';
  await sync(restore);
  check(promptBox.value==='preserve locally','offline-draft');
  rpc=async()=>({});
  await forkConversation();
  check(!!branch,'fork-before-revoke');
  menu();
  rpc=async()=>({device,pin,devices:[{id:device,online:true,connected:true,level:1}]});
  await pollOnce(generation); clearTimeout(timer);
  check(!branch && !active && !promptBox.value && !drafts.size && !$('#threadChoices'),'revoked');
  device='pc';pin='t';
  await sync(restore);
  session.token='fixture';
  promptBox.value='while away';changeDraft();
  const priorThread=view.thread;
  const priorText=$('#rows').innerText;
  await sync({...view,thread:'old-scope',rows:[{text:'wrong transcript'}]});
  check(!connected && $('#send').disabled && view.thread===priorThread && $('#rows').innerText===priorText,'reject-old-scope');
  await sync(undefined);
  check(!connected && $('#send').disabled && revision==null && cursor==null,'no-empty-resume');
  await sync(restore);
  check(connected && !$('#send').disabled && promptBox.value==='while away','verified-resume');
  window.dispatchEvent(new Event('pagehide'));
  check(!connected && $('#send').disabled && forkButton.disabled,'suspended');
  let release;
  rpc=()=>new Promise(resolve=>release=resolve);
  const shown=new Event('pageshow');
  Object.defineProperty(shown,'persisted',{value:true});
  window.dispatchEvent(shown);
  check(!connected && $('#send').disabled && revision==null && cursor==null,'revalidate');
  release({device,pin,devices:[{id:device,online:true,connected:true,level:1}]});
  await Promise.resolve();await Promise.resolve();clearTimeout(timer);
  check(!active && !drafts.size && !promptBox.value,'bfcache-revoked');
  session={};
  device='pc';pin='t';
  await sync(restore);
  select('pc','other');
  check($('#welcome').hidden,'flash');
  const p95 = a => Math.round(a.sort((a,b)=>a-b)[Math.ceil(a.length*.95)-1]*10)/10;
  check(p95(samples)<=50 && p95(next)<=100,'echo-budget');
  return {failed:[...new Set(failed)], echo_ms:p95(samples), frame_ms:p95(next)};
}"""
if __name__ == "__main__":
    root = Path(__file__).resolve().parents[2] / "pocket"
    server = http.server.ThreadingHTTPServer(("127.0.0.1",0),functools.partial(Static,directory=root))
    threading.Thread(target=server.serve_forever,daemon=True).start()
    success = True
    import faulthandler
    faulthandler.dump_traceback_later(100,exit=True)
    with sync_playwright() as pw:
        for browser in [pw.webkit, pw.chromium]:
            print("launch",browser.name,flush=True)
            b=browser.launch()
            for i,(w,h) in enumerate([(320,640),(500,900),(740,320),(376,812),(361,700),(800,300)]):
                flip = (i + (browser == pw.chromium)) % 2
                p=b.new_page(viewport={"width":w,"height":h},locale='en-US' if flip else 'zh-CN',
                             is_mobile=True,has_touch=True,reduced_motion="reduce" if flip else "no-preference",
                             service_workers="block")
                errors=[]
                p.on("pageerror",lambda e:errors.append(str(e)))
                p.goto(f'http://127.0.0.1:{server.server_port}/')
                if flip:
                    p.evaluate("switchTheme()")
                result=p.evaluate(PROBE,200+i*37+flip*21)
                print(browser.name,w,h,json.dumps(result),errors,flush=True)
                success &= not (errors or result["failed"])
                p.close()
            print("done",browser.name,flush=True)
            b.close()
    server.shutdown()
    faulthandler.cancel_dump_traceback_later()
    assert success
