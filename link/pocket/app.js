'use strict';
const $ = s => document.querySelector(s);
const zh = navigator.language.startsWith('zh'), t = (cn,en) => zh ? cn : en;
document.documentElement.lang = zh ? 'zh-Hans' : 'en';
const el = (tag, text = '', cls = '') => {
  const n = document.createElement(tag);
  n.textContent = text;
  n.className = cls;
  return n;
};
function icon(button, name) {
  if (button.dataset.current === name) return;
  const sprite = {branch:'fork', new:'write', keys:'keyboard'}[name];
  if(sprite) {
    button.replaceChildren(el('i','','px '+sprite));
    button.dataset.current=name;
    return;
  }
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', '#' + name);
  svg.append(use);
  button.replaceChildren(svg);
  button.dataset.current = name;
}
document.querySelectorAll('[data-icon]').forEach(b => icon(b, b.dataset.icon));
const promptBox = $('#prompt'), timeline = $('#timeline'), rows = $('#rows');
const hex = bytes => Array.from(bytes, b => b.toString(16).padStart(2,'0')).join('');
const uuid = () => hex(crypto.getRandomValues(new Uint8Array(16)));
const lifetime=uuid();
let deletion;
const drafts = new Map();
let session = {}, device = '', pin = '', cursor, revision, devices = [], view = {};
let connected = false, active = false, control = false;
let pending, upload, file, prefs, timer, toastTimer, poll, generation = 0, retry = 0;
let branch, navigationTimer;
const forkButton=$('#fork');
forkButton.ariaLabel=t('分支对话','Fork conversation');
forkButton.append(el('span',t('分支','Fork')));
forkButton.onclick=()=>forkConversation();
const levels = {auto:t('自动','Auto'),none:t('关闭','Off'),minimal:t('极低','Min'),low:t('低','Low'),medium:t('中','Med'),
  high:t('高','High'),xhigh:t('极高','X-high'),ultra:t('超高','Ultra'),max:t('最高','Max'),persistent:t('持续','Pers.')};
$('#back span').textContent=t('返回','Back');
$('#back').onclick=()=>select('');
$('#nav').ariaLabel=t('切换对话','Switch conversation');
$('#create').append(el('span',t('新建','New')));
$('#latest').ariaLabel=t('回到底部','Jump to latest');
$('#plan').textContent=t('计划','Plan');
const fastMode=el('button');
fastMode.id='fast';
fastMode.type='button';
fastMode.ariaLabel=t('快速模式，可能增加用量','Fast mode may increase usage');
icon(fastMode,'fastMark');
fastMode.append(el('span',t('快速模式','Fast mode')),el('i','','toggle'));
$('#voice').ariaLabel=t('语音','Voice');
$('#attach').ariaLabel=t('添加附件','Attach');
$('#closeSheet').ariaLabel=t('关闭','Close');
$('#file button[data-icon]').ariaLabel=t('移除附件','Remove file');
$('#userLabel').textContent=t('登录账号','Username');
$('#emailLabel').textContent=t('绑定邮箱','Recovery email');
$('#passLabel').textContent=t('密码','Password');
$('#inviteLabel').textContent=t('管理员邀请码','Admin invitation');
$('#deviceLabel').textContent=t('设备名','Device name');
$('#resetAccountLabel').textContent=t('账号或绑定邮箱','Username or bound email');
$('#resetAccount').placeholder=t('输入 codex.rs 账号或邮箱','codex.rs username or email');
$('#resetCodeLabel').textContent=t('邮箱验证码','Verification code');
$('#resetCode').placeholder=t('6 位数字验证码','6-digit code');
$('#resetPassLabel').textContent=t('新密码','New password');
$('#resetPass').placeholder=t('至少 6 个字符','At least 6 characters');
$('#resetPass2Label').textContent=t('确认新密码','Confirm new password');
$('#resetPass2').placeholder=t('再次输入新密码','Repeat new password');
$('#haveResetCode').textContent=t('已有验证码？直接填写','Already have a code?');
$('#resetSubmit').textContent=t('重置密码','Reset password');
$('#forgot').textContent=t('忘记密码','Forgot password');
$('#blank span').textContent=t('发送消息，开始对话','Send a message to get started.');
const pocketBuild='0.9.14-1';
const home=createHome();
const appMode=matchMedia('(display-mode: standalone), (display-mode: fullscreen)');
function updateAppMode(){
  const installed=navigator.standalone===true||appMode.matches;
  document.documentElement.classList.toggle('installed',installed);
  $('#install').hidden=installed;
}
updateAppMode();
appMode.addEventListener?.('change',updateAppMode);
$('#install').textContent=t('添加到主屏幕','Add to Home Screen');
$('#install').onclick=()=>{
  sheet($('#install').textContent);
  $('#contents').append(el('p',t('在 iPhone 上用 Safari 打开此页，轻点分享，选择“添加到主屏幕”。',
    'Open this page in Safari on iPhone. Tap Share and choose Add to Home Screen.')));
};
function toast(text) {
  clearTimeout(toastTimer);
  $('#notice').textContent = text;
  $('#notice').hidden = false;
  toastTimer = setTimeout(() => $('#notice').hidden = true, 5400);
}
function status(text, running = false) {
  $('#state').textContent = text;
  document.body.classList.toggle('running', running);
}
function sheet(name) {
  $('#topic').textContent = name;
  $('#contents').replaceChildren();
  $('#shade').hidden = false;
  $('#closeSheet').focus({preventScroll:true});
}
function closeSheet() { $('#shade').hidden = true; $('#contents').replaceChildren(); }
$('#closeSheet').onclick = closeSheet;
$('#shade').onclick = e => { if (e.target === $('#shade')) closeSheet(); };
document.onkeydown = e => { if(e.key === 'Escape') closeSheet(); };
function option(name, detail, action, parent = $('#contents')) {
  const b = el('button', '', 'choice');
  b.append(el('span',name));
  if (detail) b.append(el('small',detail));
  b.onclick = () => { closeSheet(); action(); };
  parent.append(b);
  return b;
}
let measuredDraft, measuredWidth, replySelection;
function clearReplySelection() {
  if (!replySelection) return;
  for (const b of replySelection.panel?.querySelectorAll('[aria-pressed=true]')||[]) b.setAttribute('aria-pressed','false');
  replySelection=undefined;
}
function replyEnabled() {
  return !!(active && control && connected && !branch && !pending &&
    !recording && !encoding && !promptBox.hidden && !view.loading && !view.unavailable);
}
const quick=$('#quick');
let answeredQuestion;
function alreadyAnswered(row) {
  return !!answeredQuestion && row.questionId===answeredQuestion.id &&
    row.turnId===answeredQuestion.turn && view.thread===answeredQuestion.thread;
}
function updateQuestionButtons() {
  const disabled=!replyEnabled();
  if (quick.dataset.disableChoices!==String(disabled)) {
    quick.dataset.disableChoices=String(disabled);
    quick.firstElementChild?.refresh?.();
  }
  if (rows.dataset.disableChoices!==String(disabled)) {
    rows.classList.toggle('choicesDisabled',disabled);
    rows.dataset.disableChoices=String(disabled);
    for (const button of rows.querySelectorAll('.asyncGroup button')) button.disabled=disabled;
  }
}
function liveQuestion() {
  if(!control || !canFollow('steer') || !view.messageAckSupported ||
    typeof view.approval==='string' || view.loading || view.unavailable) return;
  const list=view.rows||[];
  for(let i=list.length-1;i>=0;i--){
    const row=list[i];
    if(row.user || alreadyAnswered(row))return;
    if(row.answerable===true)return row.turnId===view.turn && typeof row.questionId==='string' && row.questionId?row:undefined;
  }
}
function pinQuestion() {
  const row=liveQuestion();
  const key=row?JSON.stringify([generation,device,pin,view.scope,view.thread,row]):'';
  if(quick.identity!==key){
    quick.identity=key;
    quick.replaceChildren();
    quick.hidden=!row || !questionPanel(row,quick,row.text,true);
    quick.scrollTop=0;
  }
  return quick.hidden?undefined:row;
}
// Live questions are bound to the exact host, turn and published options.
// A rejected send keeps the picks for retry and leaves the composer alone.
const answerIcons=[
  [/错误|故障|报错|error|bug|failure/i,'bug'],[/性能|速度|统计|performance|metrics|benchmark/i,'graph'],
  [/改动|对比|变更|diff|compare|change/i,'changes'],[/测试|实验|test|trial/i,'flask'],
  [/检查|报告|日志|记录|check|report|log/i,'clipboard'],[/文件|目录|项目|file|folder|project/i,'folder'],
  [/建议|后续|方案|idea|suggest|next step|recommend/i,'idea'],[/结果|运行|命令|终端|输出|command|result|run|output/i,'terminal'],
  [/安全|权限|授权|允许|security|access|allow/i,'shield'],[/网络|网页|network|web/i,'network'],
  [/手机|移动|安卓|android|iphone|mobile/i,'phone'],[/电脑|桌面|desktop|windows/i,'monitor'],
  [/编辑|修改|文字|text|edit/i,'write'],[/稍后|时间|暂时|现在不|later|time/i,'clock']
];
function answerIcon(caption,index){
  const name=answerIcons.find(([re])=>re.test(caption.slice(0,160)))?.[1]||['chat','star','plugin','idea','chip','write'][index%6];
  return el('em','','px '+name);
}
function livePanel(row,node,owner,thread){
  const groups=row.questions,first=groups[0],one=groups.length===1,total=first.options.length;
  const explicit=first.multiple??first.multiSelect;
  const single=typeof explicit==='boolean'?!explicit:/单选|只选一|选一项|选择一个|only one|choose one|pick one|select one/i.test(first.title);
  const canMulti=one && row.multiAnswer===true && !single && total>1;
  let multi=canMulti && (explicit===true||/多选|哪些|哪几|select all that apply|choose multiple|select multiple|choose any|pick any/i.test(first.title));
  let folded=false;
  const selected=new Set(),answers=new Map(),choices=[];
  const panel=el('div','','livePanel'),head=el('div','','liveHead'),foot=el('div','','liveFoot'),body=el('div','','liveBody');
  const title=el('strong',one?first.title:t('回答问题','Questions'));
  const control=(name,style,act)=>{
    const b=el('button',name,style);
    b.type='button';b.onclick=act;
    return b;
  };
  const valid=()=>replyEnabled() && owner===draftKey() && view.thread===thread && quick.contains(panel) &&
    liveQuestion()?.questionId===row.questionId && view.turn===row.turnId;
  function submit(picks){
    if(!valid() || !picks.length)return;
    const text=picks.map((j,i)=>one?first.options[j]:String(i+1)+'. '+groups[i].options[j]).join('\n');
    if(new TextEncoder().encode(text).length>16000)return toast(t('回答过长，请减少选项','Reply is too long. Select fewer options.'));
    return send('steer',{id:row.questionId,picks,text});
  }
  function fold(){
    folded=!folded;
    if(folded)search.blur();
    update();
  }
  const field=el('label','','filterOptions'),search=el('input');
  search.type='search';search.maxLength=64;search.placeholder=t('筛选选项','Filter options');
  search.ariaLabel=search.placeholder;search.autocomplete='off';search.oninput=()=>{body.scrollTop=0;update();};
  field.append(el('i','','px search'),search);
  const change=control(t('多选','Multi-select'),'pickMany',()=>{multi=true;update();});
  const all=control(t('全选','Select all'),'pickAll',()=>{
    for(const {button,j} of choices)if(!button.hidden)selected.add(j);
    update();
  });
  const toggle=control('','pickToggle',fold);
  toggle.append(el('i','','chevron'));
  head.append(el('i','','px guide'),title,field,change,all,toggle);
  const hide=control(t('收起','Collapse'),'pickFold',fold);
  hide.prepend(el('i','','chevron'));
  const count=el('span','','pickCount');
  const reset=control(t('清空','Clear'),'pickClear',()=>{selected.clear();update();});
  const post=control(t('发送','Send'),'pickSend',()=>submit([...selected].sort((a,b)=>a-b)));
  foot.append(hide,count,reset,post);
  for (const [i,q] of groups.entries()){
    const group=el('div','','asyncGroup');
    group.setAttribute('role','group');
    group.setAttribute('aria-label',q.title);
    if(!one)body.append(el('strong',(i+1)+'. '+q.title));
    for(const [j,caption] of q.options.entries()){
      const button=control('','answer',()=>{
        if(!valid())return;
        if(multi){
          if(selected.has(j))selected.delete(j);else selected.add(j);
          update();return;
        }
        answers.set(i,j);
        update();
        if(answers.size===groups.length)submit(groups.map((_,n)=>answers.get(n)));
      });
      button.append(el('i','','pickBox'),answerIcon(caption,j),el('span',caption));
      choices.push({i,j,button,caption:caption.toLowerCase()});group.append(button);
    }
    body.append(group);
  }
  const none=el('div',t('没有匹配项','No matches'),'noChoice');
  body.append(none);
  function update(){
    const term=search.value.trim().toLowerCase(),disabled=!replyEnabled();
    panel.classList.toggle('folded',folded);
    panel.classList.toggle('many',multi);
    field.hidden=folded||!one||total<=3;
    change.hidden=folded||!canMulti||multi;
    all.hidden=!multi||folded;
    toggle.hidden=multi&&!folded;
    toggle.ariaLabel=folded?t('展开','Expand'):t('收起','Collapse');
    toggle.setAttribute('aria-expanded',String(!folded));
    body.hidden=folded;foot.hidden=!multi||folded;
    let n=0;
    for(const {i,j,button,caption} of choices){
      button.hidden=!!term&&!caption.includes(term);
      if(!button.hidden)n++;
      if(!one||multi)button.setAttribute('aria-pressed',String(multi?selected.has(j):answers.get(i)===j));
      button.disabled=disabled;
    }
    if(one){
      const list=body.firstElementChild;
      list.style.setProperty('--choice-rows',Math.max(1,Math.ceil(n/2)));
      list.classList.toggle('solo',n<2);
    }
    none.hidden=n>0;
    all.disabled=disabled||!n;
    count.textContent=t('已选 ','')+selected.size+' / '+total;
    post.disabled=reset.disabled=disabled||!selected.size;
  }
  panel.append(head,body,foot);
  panel.refresh=update;
  node.append(panel);
  update();
  return true;
}
function questionPanel(row,node,text,live=false) {
  const questions=row.questions;
  if (!control || row.truncated || row.kind || !Array.isArray(questions) ||
      !questions.length || questions.length>16) return false;
  let total=0;
  const fallback=[];
  for (const q of questions) {
    const options=q?.options??[];
    if (typeof q?.title!=='string' || !q.title.trim() || !Array.isArray(options) ||
        options.length>32 || !options.every(o=>typeof o==='string' && o.trim())) return false;
    total+=options.length;
    fallback.push(q.title+options.map(o=>'\n- '+o).join(''));
  }
  // Only replace Core's complete, structured fallback. Plain Markdown lists,
  // unrecognized fields and clipped messages remain ordinary readable text.
  if (!total || total>64 || fallback.join('\n\n')!==text || live && questions.some(q=>!q.options?.length)) return false;
  const owner=draftKey(), thread=view.thread;
  if(live)return livePanel(row,node,owner,thread);
  const identity=JSON.stringify([owner,thread,row.turnId,row.questionId,text]);
  const panel=el('div','','asyncChoices');
  if(replySelection?.identity===identity && replySelection.written===promptBox.value &&
      !replySelection.panel?.isConnected) replySelection.panel=panel;
  for (const [i,q] of questions.entries()) {
    const group=el('div','','asyncGroup');
    group.setAttribute('role','group');
    group.setAttribute('aria-label',q.title);
    const heading=el('strong',q.title);
    group.append(heading);
    for (const [j,caption] of (q.options||[]).entries()) {
      const b=el('button');
      b.type='button';
      b.disabled=!replyEnabled();
      b.setAttribute('aria-pressed',replySelection?.panel===panel && replySelection.picks.get(i)===j?'true':'false');
      b.append(el('i'),answerIcon(caption,j),el('span',caption));
      b.onclick=()=>{
        if (!replyEnabled() || owner!==draftKey() || view.thread!==thread || !rows.contains(panel)) return;
        if (replySelection?.panel!==panel || replySelection.written!==promptBox.value) {
          clearReplySelection();
          replySelection={panel,identity,before:promptBox.value,picks:new Map()};
        }
        const s=replySelection;
        if (s.picks.get(i)===j) s.picks.delete(i);
        else s.picks.set(i,j);
        for (const [k,button] of [...group.querySelectorAll('button')].entries())
          button.setAttribute('aria-pressed',s.picks.get(i)===k?'true':'false');
        let result=s.before;
        questions.forEach((question,k)=>{
          if (!s.picks.has(k)) return;
          if (result && !result.endsWith('\n')) result+='\n';
          if (questions.length>1) result+=String(k+1)+'. ';
          result+=question.options[s.picks.get(k)];
        });
        s.written=promptBox.value=result;
        changeDraft();
      };
      group.append(b);
    }
    panel.append(group);
  }
  node.append(panel);
  return true;
}
// Busy actions target one specific host, conversation and turn. A public
// snapshot can keep showing the conversation without granting these actions.
function canFollow(mode) {
  if(!view.busy || !pin || pin!==view.thread || !view.scope || typeof view.turn!=='string')return false;
  if(mode==='queue')return view.queueSupported===true;
  return mode==='steer' && view.steerSupported===true && !!view.turn;
}
function primaryMode() {
  if(!view.busy)return 'send';
  if(file || promptBox.value.trim()){
    return canFollow('steer')?'steer':'blocked';
  }
  return 'stop';
}
function changeDraft() {
  if (replySelection && (replySelection.written!==promptBox.value || !rows.contains(replySelection.panel))) clearReplySelection();
  updateQuestionButtons();
  if (!$('footer').hidden && !promptBox.hidden && (promptBox.value !== measuredDraft || innerWidth !== measuredWidth)) {
    measuredDraft = promptBox.value;
    measuredWidth = innerWidth;
    promptBox.style.height = 'auto';
    promptBox.style.height = Math.min(promptBox.scrollHeight,140) + 'px';
  }
  $('#file').hidden = !file;
  $('#file span').textContent = file ? (isVoice(file) ? t('语音','Voice')+' · '+(file.seconds || '')+' s' : file.name) : '';
  $('#listen').hidden=!isVoice(file);
  $('#file').classList.toggle('note',isVoice(file));
  const canFork = control && active && !!view.forkSupported && !!pin && pin===view.thread;
  forkButton.hidden = !canFork;
  forkButton.disabled = !!branch || !!pending || !connected || !!view.busy;
  document.body.classList.toggle('canFork',canFork && !forkButton.disabled);
  $('#voice').disabled=!!branch || !!pending || !!file;
  $('#attach').disabled=!!branch || !!pending || !!file;
  const mode=primaryMode(), stop=mode==='stop';
  const blocked=!!branch || !connected || !control || !active || !!pending;
  const label=stop?t('停止','Stop'):t('发送','Send');
  if ($('#send').textContent!==label) $('#send').textContent=label;
  $('#composer').classList.toggle('talking',!$('#hold').hidden);
  $('#send').classList.toggle('stop',stop);
  $('#send').ariaLabel=label;
  $('#deny').disabled = $('#allow').disabled = !connected || !control;
  $('#send').disabled = blocked || mode==='blocked' ||
    (!stop && !file && !promptBox.value.trim());
}
promptBox.oninput = changeDraft;
function draftKey() { return device + '/' + (pin || view.thread || 'new'); }
function keepDraft(key, draft) {
  drafts.delete(key);
  drafts.set(key,draft);
  let bytes = 0;
  for (const [k,v] of [...drafts].reverse()) {
    bytes += v.file?.size || 0;
    if (bytes > 64*1024*1024 && v.file) {
      v.file=null;
      if(!v.text)drafts.delete(k);
    }
  }
}
function leave() {
  cancelRead();
  const selection=replySelection && replySelection.written===promptBox.value
    ? {...replySelection,panel:null} : undefined;
  clearReplySelection();
  resetBranch();
  lastHostUpdateState = '';
  forkButton.hidden=true;
  $("#temporary").hidden=true;
  document.body.classList.remove('canFork');
  stopSound(); clips.clear(); endRecord(true); voiceMode(false);
  if (active && (promptBox.value || file)) keepDraft(draftKey(),{text:promptBox.value,file,selection});
  active = false;
  document.body.classList.remove('conversation','switching');
  measuredDraft = undefined;
  promptBox.value = '';
  file = prefs = null;
  view = {};
  rows.replaceChildren();
  answeredQuestion=undefined;
  quick.replaceChildren();quick.hidden=true;quick.identity=undefined;
  for (const node of [...confirmed.children]) forgetEcho(node);
  $('#pending').replaceChildren();
  $('#shortContext').textContent='';
  $('#metrics').dataset.key='';
  $('#progress').hidden = $('#heading').hidden = timeline.hidden = $('footer').hidden = $('#approval').hidden = true;
  stopFollowing();$('#latest').disabled=true;
  $('#welcome').hidden = false;
  $('#starts').replaceChildren();
  closeSheet();
}
const latest=$('#latest');
let scrollingFrame=0, followingFrame=0, jumpFrame=0;
let trackingLatest=false;
const gap=()=>timeline.scrollHeight-timeline.clientHeight-timeline.scrollTop;
function syncJump(){
  scrollingFrame=0;
  const hide=!active || trackingLatest || gap()<=24 || timeline.clientHeight<62;
  if(hide!==latest.disabled)latest.disabled=hide;
}
function stopFollowing(){
  trackingLatest=false;
  cancelAnimationFrame(jumpFrame);
  cancelAnimationFrame(followingFrame);
  jumpFrame=followingFrame=0;
}
function follow(force = false) {
  if(force)trackingLatest=true;
  if (trackingLatest) {
    if(followingFrame || jumpFrame)return;
    followingFrame=requestAnimationFrame(()=>{
      followingFrame=0;
      if(active){timeline.scrollTop=timeline.scrollHeight;syncJump();}
    });
  } else if(!scrollingFrame)scrollingFrame=requestAnimationFrame(syncJump);
}
timeline.addEventListener('scroll',()=>{
  if(active && !jumpFrame){
    if(gap()<=2)trackingLatest=true;
    else if(trackingLatest)follow();
  }
  if(!scrollingFrame)scrollingFrame=requestAnimationFrame(syncJump);
},{passive:true});
// A tap, an expanding block or the keyboard moving the viewport is not a
// request to leave the live reply. Only actual scroll gestures release it.
timeline.addEventListener('wheel',e=>{if(e.deltaY)stopFollowing();},{passive:true});
timeline.addEventListener('touchmove',stopFollowing,{passive:true});
timeline.addEventListener('pointermove',e=>{if(e.buttons && e.movementY)stopFollowing();},{passive:true});
timeline.addEventListener('pointerdown',e=>{
  if(e.pointerType==='mouse' && e.clientX>=timeline.getBoundingClientRect().right-14)stopFollowing();
},{passive:true});
timeline.addEventListener('keydown',e=>{if(['PageUp','Home','ArrowUp'].includes(e.key))stopFollowing();});
// WebKit suppresses the synthetic click after preventDefault on a touch
// pointerdown. Keep mouse focus in the editor without swallowing a tap.
latest.onpointerdown=e=>{if(e.pointerType==='mouse')e.preventDefault();};
latest.onclick=()=>{
  if(latest.disabled)return;
  stopFollowing();
  trackingLatest=true;
  const start=performance.now(), from=timeline.scrollTop;
  const motion=!matchMedia('(prefers-reduced-motion: reduce)').matches;
  function step(time){
    const t=motion?Math.min(1,Math.max(0,(time-start)/190)):1;
    const end=timeline.scrollHeight-timeline.clientHeight;
    timeline.scrollTop=end-(end-from)*(1-t)**3;
    if(t<1 && active)jumpFrame=requestAnimationFrame(step);
    else{jumpFrame=0;syncJump();}
  }
  step(start);
};

function tokenLabel(n) {
  if(n<1000)return String(n);
  const [scale,unit]=n<999500?[1e3,'K']:n<999500000?[1e6,'M']:[1e9,'G'];
  return n>=999500000000?'>999G':Number((n/scale).toFixed(n/scale<10?1:0))+unit;
}
const phases=new Map([
  ['Preparing',t('准备中','Preparing')],['Sending',t('发送中','Sending')],
  ['Thinking',t('思考中','Thinking')],['Waiting',t('思考中','Thinking')],
  ['Answer',t('等你回复','Your reply')],['Approval',t('等待审批','Approval')],
  ['Writing',t('回复中','Writing')],['Tool',t('使用工具','Using tools')],
  ['Retry',t('重试中','Retrying')],['Stopping',t('停止中','Stopping')]
]);
function phaseTone(phase) {
  if (phase==='Stopping') return 'var(--rose)';
  if (['Tool','Preparing','Sending','Approval','Retry','Queued'].includes(phase)) return 'var(--gold)';
  return 'var(--mint)';
}
function showStats(stats) {
  const number=(n,dec,suffix='')=>typeof n==='number'&&Number.isFinite(n)&&n>=0?n.toFixed(dec)+suffix:'—';
  const used=Number.isSafeInteger(stats.usage)&&stats.usage>=0?stats.usage:null;
  const window=Number.isSafeInteger(stats.window)&&stats.window>0?stats.window:null;
  const ratio=window && used!==null?used/window:null;
  const pct=ratio===null?'':ratio>1?'>100%':ratio>.99&&ratio<1?'>99%':ratio>0&&ratio<.01?'<1%':number(ratio*100,0,'%');
  const usage=ratio===null?used?tokenLabel(used):'—':tokenLabel(used)+'/'+tokenLabel(window);
  const exact=usage==='—'?t('等待模型报告上下文用量','Waiting for model context usage'):
    t('上下文 ','Context ')+used+(window?' / '+window:'')+' tokens'+(pct?' · '+pct:'');
  const values=[
    [t('平均首字','Avg first token'),number(stats.first,2,'s')],
    [t('平均 Token/秒','Avg tokens/s'),number(stats.speed,1)],
    [t('上下文',innerWidth<366?'Ctx':'Context')+(pct?' '+pct:''),usage],
    view.busy?[phases.get(stats.phase)||t('思考中','Thinking'),number(stats.elapsed,0,'s')]:
      stats.count>0?[t('统计轮次','Samples'),stats.count+t(' 轮',' turns')]:[t('状态','Status'),t('就绪','Ready')]
  ];
  const metrics=$('#metrics');
  const key=JSON.stringify([values,exact,view.busy?stats.phase||'':'']);
  if(metrics.childElementCount && metrics.dataset.key===key)return;
  metrics.dataset.key=key;
  $('#shortContext').textContent=usage==='—'?'':usage+' · ';
  for(const [i,[label,value]] of values.entries()){
    let row=metrics.children[i];
    if(!row){
      row=el('div');
      row.append(el('small'),el('b'));
      metrics.append(row);
      if(i===2){
        row.setAttribute('role','button');
        row.tabIndex=0;
        row.onclick=()=>toast(row.title);
        row.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();row.click();}};
      }
    }
    if(row.firstChild.textContent!==label)row.firstChild.textContent=label;
    if(row.lastChild.textContent!==value)row.lastChild.textContent=value;
    if(i===2){
      row.title=exact;
      row.ariaLabel=exact;
      row.classList.toggle('meter',ratio!==null);
      row.style.setProperty('--usage',Math.min(100,Math.max(0,Math.round((ratio||0)*100)))+'%');
      row.style.setProperty('--tone',ratio>=.95?'var(--rose)':ratio>=.8?'var(--gold)':'var(--mint)');
      row.classList.toggle('dense',value.length>9);
    } else if(i===3){
      row.lastChild.style.color=view.busy?phaseTone(stats.phase):'';
    }
  }
}
function modelLabel(id) {
  return String(id||'').replace(/^cpx-(?:[a-f0-9]{32}|[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12})\/(?=.)/i,'');
}
function modelChoice(p){
  return view.choices?.find(m=>m.id===p?.model && !!m.pool===!!p.pool);
}
function showPrefs(){
  const p=prefs||view.prefs||{}, model=modelChoice(p);
  const level=p.effort||'auto';
  const enabled=!!view.choices?.length && !pending && !view.busy && view.adjustable!==false && !!pin;
  const name=modelLabel(p.model||view.model)||'Codex';
  const unsigned=view.codexSignedIn===false && !p.pool;
  $('#model span').textContent=p.pool ? t('路由 · ','Routed · ')+name : (unsigned ? name+t(' (未登录)',' (Unsigned)') : name);
  $('#effort span').textContent=levels[level]||t('推理','Effort');
  document.body.dataset.effort=Object.hasOwn(levels,level)?level:'auto';
  $('#plan').disabled=!enabled;
  $('#plan').setAttribute('aria-pressed',String(!!p.plan));
  $('#model').disabled=!enabled;
  $('#effort').disabled=!enabled||!(model?.levels?.length || model?.fast || model?.ultra);
  fastMode.disabled=!enabled || !(model?.fast||model?.ultra);
  fastMode.setAttribute('aria-pressed',String(['fast','ultra'].includes(p.tier)));
}
fastMode.onclick=()=>{
  const p=prefs||view.prefs;
  const model=modelChoice(p);
  if(!p || !model || fastMode.disabled)return;
  prefs={...p,tier:['fast','ultra'].includes(p.tier)?'default':model.fast?'fast':'ultra'};
  showPrefs();
};
// Only handle explicit user gestures. Host paths stay text on iOS. Never
// navigate the PWA to a file URI or pass a host path to another application.
function localServer(value){
  if(value.length>8192||/[\s\\\x00-\x1f]/.test(value))return false;
  const port=/^(?:localhost|127\.0\.0\.1|\[::1\]):(\d{1,5})(?=[/?#]|$)/i.exec(value)?.[1];
  return +port>0 && +port<=65535;
}
function textLink(node,caption,target){
  if(localServer(target))target='http://'+target;
  let browser,thread;
  if (/^https?:\/\//i.test(target)) {
    try { const u=new URL(target); if(!u.username&&!u.password)browser=u.href; }catch{}
  }else thread=/^codex:\/\/threads\/([a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12})$/i.exec(target)?.[1];
  const link=el(browser?'a':'button',caption,'messageLink');
  if(browser){link.href=browser;link.target='_blank';link.rel='noopener noreferrer';}
  else link.type='button';
  link.title=target;
  const inList=()=>thread && control && view?.threads?.some(row=>row.id===thread);
  const copy=async value=>{
    try{await navigator.clipboard.writeText(value);toast(t('已复制','Copied'));}
    catch{toast(t('无法访问剪贴板','Clipboard unavailable'));}
  };
  let timer,blocked=0;
  function show(e){
    if(e)e.preventDefault();
    clearTimeout(timer);
    if(!link.isConnected)return;
    blocked=performance.now()+600;
    const source=device;
    sheet(t('链接','Link'));
    $('#contents').append(el('p',target,'linkAddress'));
    if(browser)option(t('在浏览器中打开','Open in browser'),new URL(browser).host,()=>window.open(browser,'_blank','noopener,noreferrer'));
    if(inList())option(t('打开对话','Open conversation'),'',()=>{if(source===device && inList())select(device,thread);});
    if(!browser&&!thread){
      $('#contents').append(el('p',t('文件保存在电脑上，可在桌面端打开。','This file is on the host. Open it on the desktop.')));
      if(!/^[a-z]+:/i.test(target)||/^(?:[a-z]:[\\/]|file:)/i.test(target)){
        option(t('复制路径','Copy path'),'',()=>{
          let path=target.replace(/^file:\/\/(?:localhost\/|\/)?/i,'').replace(/[#?].*$/,'').replace(/:\d+(?::\d+)?$/,'');
          try{path=decodeURIComponent(path);}catch{}
          copy(path);
        });
      }
    }
    option(t('复制链接地址','Copy link address'),'',()=>copy(target));
    if(thread)option(t('复制对话 ID','Copy thread ID'),'',()=>copy(thread));
    if(caption!==target)option(t('复制显示文字','Copy label'),'',()=>copy(caption));
    option(t('复制 Markdown 链接','Copy Markdown link'),'',()=>copy('['+caption.replace(/([\\[\]])/g,'\\$1')+'](<'+target.replace(/>/g,'%3E')+'>)'));
  }
  link.oncontextmenu=show;
  link.onpointerdown=e=>{
    if(e.pointerType!=='touch'||!e.isPrimary)return;
    const x=e.clientX,y=e.clientY;
    clearTimeout(timer);
    timer=setTimeout(()=>show(),520);
    link.onpointermove=p=>{if(Math.abs(x-p.clientX)+Math.abs(y-p.clientY)>10)clearTimeout(timer);};
    link.onpointerup=link.onpointercancel=()=>{clearTimeout(timer);link.onpointermove=null;};
  };
  link.onclick=e=>{
    if(performance.now()<blocked){e.preventDefault();return;}
    if(browser)return;
    if(inList())select(device,thread);
    else show(e);
  };
  node.append(link);
}
function inlineTarget(text){
  if(text.length>4096||/[\x00-\x1f<>|*]/.test(text))return false;
  return localServer(text) || /^(?:(?:https?|file|codex):\/\/|[a-z]:[\\/])/i.test(text) ||
    !/[\s=]/.test(text) && /^(?:\.\/)?[\w\u3400-\u9fff.-]+(?:[\\/][\w\u3400-\u9fff.-]+)*\.[a-z][a-z0-9]{0,11}(?:(?:#L?|:)\d+(?:(?:-L?|:|C)\d+)?)?$/i.test(text);
}
function literalLinks(node,text) {
  if(!/[:\/\\#]/.test(text)){node.append(document.createTextNode(text));return;}
  // Scan once, retaining the exact source text, including punctuation around a link.
  const tokens=/[^\s<>"'“”‘’，。！？；：（）【】、]+/g;
  let start=0,count=0;
  for(const hit of text.matchAll(tokens)){
    if(count>=96)break;
    let target=hit[0].replace(/^[({]+/,'').replace(/[),.;!}]+$/,'');
    const at=hit.index+hit[0].indexOf(target);
    if(!target || target.length>8192)continue;
    if(!/^(?:(?:https?|file|codex):\/\/|[a-z]:[\\/])/i.test(target) &&
        !localServer(target) && !(/[/\\#:]|\.\//.test(target)&&inlineTarget(target)))continue;
    if(at>start)node.append(document.createTextNode(text.slice(start,at)));
    textLink(node,target,target);
    start=at+target.length;
    count++;
  }
  node.append(document.createTextNode(text.slice(start)));
}
function userLinks(node,text){
  if(!text.includes('](')&&!text.includes('`'))return literalLinks(node,text);
  const links=/\[([^\]\n]{1,1024})\]\((<[^>\n]{1,4096}>|[^\s()\n]{1,4096})\)|`([^`\n]{1,4096})`/g;
  let start=0;
  for(const part of text.matchAll(links)){
    if(part[3]&&!inlineTarget(part[3]))continue;
    if(part.index>start)literalLinks(node,text.slice(start,part.index));
    textLink(node,part[0],part[3]||part[2].replace(/^<|>$/g,''));
    start=part.index+part[0].length;
  }
  literalLinks(node,text.slice(start));
}
function isInlineMath(body, before, after) {
  if (!body || body.length > 300 || /^\s|\s$/.test(body)) return false;
  if (/[\n"'`;$，。、；]|&&|\|\||===/.test(body)) return false;
  if (before && /[\\$A-Za-z0-9]/.test(before)) return false;
  if (after && /[$_A-Za-z0-9]/.test(after)) return false;
  if (/^\d/.test(body) && /\s/.test(body) && !/[\\^_=+\-*/<>()]/.test(body)) return false;
  return true;
}
function renderMath(node, text, display) {
  const math = el(display ? 'div':'span','','math');
  const formula = text.replace(/^\$+|\$+$/g,'').replace(/\\int\b|\\int(?=_)/g,'∫')
    .replace(/\\frac\{([^{}]+)\}\{([^{}]+)\}/g,'$1⁄$2').replace(/\\,/g,' ')
    .replace(/\\times\b/g,'×').replace(/\\sqrt\{([^{}]+)\}/g,'√($1)');
  for (const part of formula.split(/([_^](?:\{[^{}]{1,40}\}|[A-Za-z0-9]))/g)) {
    if (/^[_^]./.test(part)) math.append(el(part[0] === '^'?'sup':'sub',part.slice(1).replace(/[{}]/g,'')));
    else math.append(document.createTextNode(part));
  }
  node.append(math);
}
// Render a small, safe subset of Markdown. Model output never becomes HTML.
function inline(node,s) {
  const re = /(\[[^\]\n]{1,1024}\]\((?:<[^>\n]{1,4096}>|(?:[^\s()\n]|\([^\s()\n]*\)){1,4096})\)|\$\$[^\n$]{1,400}\$\$|\*\*[^*\n]+\*\*|`[^`\n]+`)/g;
  const emitText = segment => {
    if (!segment.includes('$')) { literalLinks(node, segment); return; }
    let pos = 0;
    while (pos < segment.length) {
      const open = segment.indexOf('$', pos);
      if (open < 0) { literalLinks(node, segment.slice(pos)); return; }
      const close = segment.indexOf('$', open + 1);
      if (close < 0) { literalLinks(node, segment.slice(pos)); return; }
      const before = open > 0 ? segment[open - 1] : '';
      const after = close + 1 < segment.length ? segment[close + 1] : '';
      const body = segment.slice(open + 1, close);
      if (isInlineMath(body, before, after)) {
        if (open > pos) literalLinks(node, segment.slice(pos, open));
        renderMath(node, segment.slice(open, close + 1), false);
        pos = close + 1;
      } else {
        literalLinks(node, segment.slice(pos, open + 1));
        pos = open + 1;
      }
    }
  };
  for (const text of s.split(re)) {
    if(text.startsWith('[')&&text.includes('](')&&text.endsWith(')')){
      const at=text.indexOf('](');
      const target=text.slice(at+2,-1).replace(/^<|>$/g,'');
      textLink(node,text.slice(1,at).replace(/^\x60|\x60$/g,''),target);
    }else if (text.startsWith('**') && text.endsWith('**')) {
      const strong=el('strong');literalLinks(strong,text.slice(2,-2));node.append(strong);
    }
    else if (text.startsWith('`') && text.endsWith('`')) {
      const value=text.slice(1,-1),code=el('code');
      if(inlineTarget(value))textLink(code,value,value);
      else code.textContent=value;
      node.append(code);
    }
    else if (text.length>4 && text.startsWith('$$') && text.endsWith('$$')) {
      renderMath(node, text, true);
    } else emitText(text);
  }
}
function prose(node,text) {
  const lines=text.split('\n');
  function cells(line) {return line.trim().replace(/^\||\|$/g,'').split('|').map(v=>v.trim());}
  for(let i=0;i<lines.length;i++) {
    if(lines[i].includes('|') && lines[i+1]?.includes('|') && cells(lines[i+1]).every(s=>/^:?-{3,}:?$/.test(s))) {
      const table=el('table');
      const row=(s,tag) => {
        const tr=el('tr');
        for(const c of cells(s)) {const td=el(tag);inline(td,c);tr.append(td);}
        table.append(tr);
      };
      row(lines[i++],'th');
      while (lines[i+1]?.includes('|')) row(lines[++i],'td');
      node.append(table);
    } else {
      const block = /^\s*\$\$[^$\n]{1,400}\$\$\s*$/.test(lines[i]);
      if (block) {
        inline(node,lines[i].trim());
        while(i+1<lines.length && !lines[i+1].trim()) ++i;
      } else {
        inline(node,lines[i]);
        if(i+1<lines.length && !/^\s*\$\$[^$\n]{1,400}\$\$\s*$/.test(lines[i+1]))
          node.append(document.createTextNode('\n'));
      }
    }
  }
}
function copyButton(text, compact=false) {
  const label=t('复制','Copy');
  const button=el('button',compact?'':label,'copyCode');
  const reset=()=>{
    button.removeAttribute('data-copied');
    button.ariaLabel=label;
    button.replaceChildren(compact?el('i','','copyGlyph'):document.createTextNode(label));
  };
  let timer;
  reset();
  button.onclick=async()=>{
    try {
      await navigator.clipboard.writeText(text);
      if (!button.isConnected) return;
      button.textContent='✓';
      button.dataset.copied='';
      button.ariaLabel=t('已复制','Copied');
      clearTimeout(timer);
      timer=setTimeout(reset,1400);
    } catch {toast(t('无法复制，请长按选择','Select the text to copy'));}
  };
  return button;
}

function codeBlock(info, text) {
  const lang=info.trim().split(/\s+/,1)[0];
  const shell=/^(sh|shell|bash|pwsh|powershell|cmd|command)$/i.test(lang);
  const block=el('pre');
  const art=el('i','','px '+(shell?'terminal':'chip'));
  if (shell) block.dataset.shell='';
  // Keep short commands next to the copy action without measuring layout
  // during streaming. Named languages, multiline text and long flags keep
  // the full reading width and a language header.
  const compact=(shell || /^(txt|text|plaintext)?$/i.test(lang))
    && text.length<=40 && !/[\r\n]/.test(text)
    && text.replace(/\t/g,'    ').replace(/[^\x00-\x7f]/g,'xx').length<=40;
  if (compact) {
    block.className='quickCode';
    block.append(art,el('span',text),copyButton(text,true));
  } else {
    const head=el('b');
    head.append(art,el('span',lang||t('代码','Code')),copyButton(text));
    block.append(head,document.createTextNode(text));
  }
  return block;
}

function failureTitle(reason) {
  const map = {
    AUTH: t('服务未授权，请检查登录状态或密钥','Check your sign-in or API key.'),
    ACCESS: t('没有使用此服务或模型的权限','This service or model is not available to this account.'),
    LIMIT: t('已达到用量限制，请检查服务额度','Usage limit reached. Check your service allowance.'),
    RATE: t('请求过于频繁，请稍后重试','Rate limited. Try again later.'),
    BUSY: t('服务繁忙，请稍后重试','Service busy. Try again later.'),
    MODEL: t('找不到所选模型，请检查模型 ID','Model unavailable. Check the model ID.'),
    ENDPOINT: t('找不到服务地址，请检查基础地址和协议','Service unavailable. Check the base URL and API type.'),
    AUDIO: t('服务拒绝了语音请求，请选择支持原生音频输入的模型和接口。','Voice request rejected. Choose a model and endpoint supporting native audio input.'),
    INPUT: t('服务未接受本次输入，请检查模型和协议','Request rejected. Check the model and API type.'),
    LENGTH: t('已超出上下文窗口，请精简输入或新建对话','Context full. Shorten the input or start a new chat.'),
    PARTIAL: t('回复未完成，已保留收到的内容','Reply incomplete. Received content was kept.'),
    LINK: t('未能连接模型服务，请检查网络和代理','Could not connect. Check the network and proxy.'),
    UNKNOWN: t('本轮未完成，请核对服务设置后重试','This turn did not finish. Check your provider and retry.'),
  };
  return reason && map[reason] ? `[${reason}] ${map[reason]}` : t('本轮执行失败','Turn failed');
}

function format(row, node, historical=false) {
  const text = String(row.text || '');
  if(row.user){
    node.classList.add('me');
    node.replaceChildren();
    for(const f of row.files||[]){
      const name=String(f.name||f);
      const shown=cleanFileName(name);
      const voice=/^voice-(\d{1,2})s-[-a-z0-9_]+\.wav$/i.exec(shown);
      const playable=voice && clips.has(shown);
      const card=el(playable?'button':'span','','attachment'+(voice?' note':''));
      card.append(el('i','','px files'),el('span',voice?t('语音','Voice')+'   '+voice[1]+'″':shown));
      if(playable){
        card.ariaLabel=t('播放语音','Play recording')+' '+voice[1]+' s';
        card.onclick=()=>{if(clips.has(shown))playClip(clips.get(shown),card);};
      }
      node.append(card);
    }
    if(text){const bubble=el('span','','bubble');userLinks(bubble,text);node.append(bubble,copyButton(text,true));}
    return;
  }
  node.replaceChildren();
  node.classList.toggle('me', !!row.user);
  if (row.kind==='interrupted' || row.kind==='failed' || row.kind==='missing') {
    const title = row.kind==='failed' ? failureTitle(row.reason)
      : row.kind==='interrupted' ? t('本轮已中断','Turn interrupted')
      : t('本轮已结束，未收到最终回复','Turn ended without a final reply');
    node.append(el('div',title,'turnNotice '+row.kind));
    return;
  }
  const by=el('div','','by');
  by.append(el('i','','px prompt'),el('span','codex.rs'),el('i','','rule'));
  if(text)by.append(copyButton(text,true));
  node.append(by);
  if (!historical && questionPanel(row,node,text)) return;
  if(row.kind==='output'||row.kind==='diff'){
    const diff=row.kind==='diff';
    const code=el('pre','','result');
    const top=el('b',diff?t('变更','Diff'):t('输出','Output'));
    top.prepend(el('i','','px '+(diff?'fork':'monitor')));
    top.append(copyButton(text));
    code.append(top);
    if(diff){
      for (const line of text.split('\n'))code.append(el('span',line+'\n',line[0]==='+'?'plus':line[0]==='-'?'minus':''));
    }else code.append(document.createTextNode(text));
    node.append(code);
    return;
  }
  let start = 0;
  for (const match of text.matchAll(/(^|\n)(```|~~~)([^\r\n]*)\r?\n([\s\S]*?)\r?\n\2/g)) {
    prose(node,text.slice(start, match.index));
    node.append(codeBlock(match[3],match[4]));
    start = match.index + match[0].length;
  }
  prose(node,text.slice(start));
  for (const f of row.files || []) node.append(el('small','  ↗ ' + cleanFileName(String(f.name || f))));
}
function render() {
  const opening = !active;
  const bottom = opening || trackingLatest || gap()<=24;
  active = true;
  document.body.classList.remove('switching');
  document.body.classList.add('conversation');
  $('#welcome').hidden = true;
  $('#shortContext').textContent='';
  $('#metrics').dataset.key='';
  $('#heading').hidden = timeline.hidden = false;
  $('footer').hidden = !control;
  if (opening) {
    const d = drafts.get(draftKey());
    promptBox.value = d?.text || '';
    replySelection = d?.selection;
    file = d?.file;
    drafts.delete(draftKey());
  }
  const list = view.rows || [];
  const pinned=pinQuestion();
  let lastReply=list.length-1;
  while(lastReply>=0 && !list[lastReply].user)lastReply--;
  list.forEach((row,i) => {
    let node = rows.children[i];
    if (!node) {
      node = el('article');
      if (!opening && !pending) node.classList.add('enter');
      rows.append(node);
    }
    node.hidden=pinned===row;
    if(node.hidden)return;
    const hasFork = !row.user && !row.kind && !!row.turnId && row.turnId !== list[i+1]?.turnId;
    const playable=row.user && Array.isArray(row.files) && row.files.some(f=>clips.has(cleanFileName(f.name||f)));
    const historical=row.questions && (i<lastReply || alreadyAnswered(row));
    const key = JSON.stringify(row)+(hasFork?'#':'')+(playable?'!':'')+(historical?'~':'')+
      (row.questions && control ? JSON.stringify([draftKey(),view.thread]) : '');
    if (node.rowKey !== key) {
      format(row,node,historical);
      if (hasFork) {
        const b=el('button','','forkTurn');
        b.ariaLabel=t('从本轮结束处分支','Fork after this turn');
        b.title=b.ariaLabel;
        icon(b,'branch');
        b.onclick=()=>forkConversation(row.turnId);
        node.querySelector('.by').append(b);
      }
      node.rowKey = key;
    }
  });
  while (rows.childElementCount > list.length) rows.lastChild.remove();
  const displayTitle = raw => {
    if (!raw || raw === '新对话' || raw === 'New conversation' || raw === 'New chat') return t('新对话','New conversation');
    if (raw === '临时对话' || raw === 'Temporary chat') return t('临时对话','Temporary chat');
    return raw;
  };
  $('#title').textContent = displayTitle(view.title);
  $('#blank').hidden = !!list.length || !!pending || !!confirmed.childElementCount;
  $('#blankTitle').textContent=t('还没有消息','No messages yet');
  showStats(view.stats || {});
  $('#approval').hidden = !control || typeof view.approval !== 'string';
  $('#approval span').textContent = t('操作请求','Approval');
  $('#attach').hidden = (!view.uploads || !pin);
  $('#voice').hidden = $('#attach').hidden;
  if ($('#voice').hidden || !control) {
    if(recording || encoding)endRecord(true);
    if(!hold.hidden)voiceMode(false);
  }
  showPrefs();
  syncThreadChoices();
  syncHostUpdate();
  $('#progress').hidden=!view.busy || !!pinned;
  const count=Number.isSafeInteger(view.queuedCount) && view.queuedCount>0 ? view.queuedCount : 0;
  const phase=count?'Queued':(view.stats?.phase||'Thinking');
  $('#progress').style.color=phaseTone(phase);
  $('#progress span').textContent=count?t('已排队 '+count,count+' queued'):phases.get(view.stats?.phase)||t('思考中','Thinking');
  $('#create').disabled = !!branch || !connected || !control || !!pending || !view.independent;
  $('#temporary').hidden=!view.temporarySupported;
  $('#temporary').disabled=$('#create').disabled;
  if (branch) status(branch.rewind?t('正在撤回','Rewinding'):t('创建分支','Forking'),true);
  else if (connected) {
    const host=devices.find(d => d.id===device)?.label||'PC';
    const folder = currentProject();
    const unsigned = view.codexSignedIn === false && !view.prefs?.pool;
    const state = !control ? t('只读','View only')
      : view.busy ? t('工作中','Working')
      : unsigned ? t('未登录 Codex','Codex unsigned')
      : (view.prefs?.pool ? t('路由 · ','Routed · ') : '') + (modelLabel(view.model)||'Codex');
    status((folder ? folder.name+'  ·  ' : '')+host+'  ·  '+state,view.busy || unsigned);
  }
  changeDraft();
  follow(bottom);
}
function settings() {
  if (!view.choices?.length) return;
  sheet(t('模型与推理','Model & reasoning'));
  // Hold the list stable while the system picker is open. A fresh snapshot
  // can reorder choices before the native change event reaches the page.
  const choices = view.choices;
  const selected = prefs || view.prefs || {};
  const picker = el('div','','modelPicker'), select = el('select');
  select.ariaLabel = t('模型','Model');
  choices.forEach((m,i) => {
    const suffix = m.pool ? t(' · 路由',' · Routed') : (view.codexSignedIn === false ? t(' · Codex 未登录',' · Codex unsigned') : '');
    select.add(new Option(modelLabel(m.id) + suffix,i,false,
      selected.model === m.id && !!selected.pool === !!m.pool));
  });
  picker.append(select,el('i','','px chip'),el('i','','chevron'));
  const slider = el('input'), title = el('div','','effortTitle'), value = el('strong');
  slider.type = 'range'; slider.min = 0; slider.step = 1;
  slider.ariaLabel = t('推理强度','Reasoning effort');
  title.append(el('span',slider.ariaLabel),value);
  const rail = el('div','','effortRail'), ticks = el('div','','ticks');
  rail.append(ticks,slider);
  function adjust(changed) {
    const model = choices[+select.value];
    if (!model) return;
    // The host uses an empty string for automatic effort, including on
    // models that have no reasoning control. 'none' is a different choice.
    const available = ['', ...new Set((model.levels||[]).filter(Boolean))];
    const steps = available.length-1;
    title.hidden=!steps;
    fastMode.hidden=!(model.fast || model.ultra);
    slider.disabled = !steps;
    rail.hidden = !steps;
    slider.max = Math.max(steps,1);
    slider.value = Math.max(0,available.indexOf(changed ? model.saved : selected.effort));
    ticks.classList.toggle('dense', available.length > (zh ? 7 : 6));
    ticks.style.setProperty('--gaps',Math.max(1,steps));
    ticks.replaceChildren(...available.map((k,i) => {
      const label = levels[k||'auto'] || k;
      const item = el('button','','mark');
      item.type = 'button';
      item.dataset.effort = k||'auto';
      item.ariaLabel = label;
      item.append(el('span',label));
      item.onclick = () => { slider.value = i; slider.oninput(); };
      return item;
    }));
    function paint() {
      const position = +slider.value;
      const effort = available[position];
      value.textContent = levels[effort||'auto'] || effort;
      slider.setAttribute('aria-valuetext',value.textContent);
      ticks.style.setProperty('--progress',position/Math.max(1,steps)*100+'%');
      [...ticks.children].forEach((el,i) => el.setAttribute('aria-pressed',String(i===position)));
      return effort;
    }
    slider.oninput = () => {
      prefs = {...(prefs || view.prefs),model:model.id,pool:!!model.pool,effort:paint()};
      showPrefs();
    };
    if (changed) {
      prefs = {...(prefs || view.prefs),tier:model.tier||''};
      slider.oninput();
    } else paint();
  }
  select.onchange=()=>adjust(true);
  $('#contents').append(picker,title,rail,fastMode);
  adjust(false);
  option(t('完成','Done'),'✓',() => {});
}
$('#plan').onclick = () => {
  prefs = {...(prefs || view.prefs),plan:!(prefs || view.prefs)?.plan};
  showPrefs();
};
$('#model').onclick = $('#effort').onclick = settings;
// A receipt may precede its transcript snapshot. Keep the existing bubble
// mounted during that gap without locking the composer or replaying the send.
const confirmed=el('div','','confirmed');
$('#pending').before(confirmed);
if(typeof ResizeObserver!=='undefined'){
  const sizes=new ResizeObserver(()=>{if(active)follow();});
  for(const node of [timeline,rows,confirmed,$('#pending')])sizes.observe(node);
}
const clips=new Map();
const cleanFileName=name=>String(name).replace(/^[a-f\d]{32}-/i,'');
function matchesItem(row,item){
  return row.user && (row.text||'')===item.text && (item.name ?
    row.files?.some(f=>cleanFileName(f.name||f)===item.name) : !row.files?.length);
}
function seen(item) {
  let matches=0;
  for (const row of view.rows || []) if (matchesItem(row,item) && ++matches>item.matches) return true;
  return false;
}
function forgetEcho(node) {
  clearTimeout(node.expires);
  node.remove();
}
function reconcileEchoes() {
  for (const node of [...confirmed.children]) if (seen(node.receipt)) forgetEcho(node);
}
function startEcho(text,attachment) {
  $('#blank').hidden = true;
  const article = el('article','','me');
  format({user:true,text,files:attachment?[attachment.name]:[]},article);
  article.append(el('small', t('发送中','Sending')));
  $('#pending').replaceChildren(article);
  follow(true);
}
function finish(ok, message) {
  if (!pending) return;
  clearTimeout(pending.timer);
  if(ok && pending.choice)answeredQuestion=pending.choice;
  const node=$('#pending article');
  if(ok && isVoice(pending.file)){
    clips.set(pending.file.name,pending.file);
    while(clips.size>4)clips.delete(clips.keys().next().value);
  }
  if (ok && node && !seen(pending)) {
    node.querySelector('small').textContent=pending.queued ? t('已排队','Queued') : t('电脑已接收','Received');
    node.receipt={text:pending.text,name:pending.name,matches:pending.matches};
    confirmed.append(node);
    if (confirmed.childElementCount>12) forgetEcho(confirmed.firstChild);
    node.expires=setTimeout(()=>{
      forgetEcho(node);
      if (active && !pending && !view.rows?.length && !confirmed.childElementCount) $('#blank').hidden=false;
    },32000);
  }
  if (!ok) {
    if(!pending.choice && !pending.note) {
      promptBox.value = [pending.text,promptBox.value].filter(Boolean).join('\n');
      file = pending.file;
    }
    toast(message || t('未确认接收，请核对后再发送','Unconfirmed. Check the conversation before resending.'));
  }
  pending = upload = null;
  $('#pending').replaceChildren();
  if (active) render();
}
// HTTPS installs keep the session token in an HttpOnly, host-only cookie.
// The random installation selector only deduplicates password-verified logins.
// A plain HTTP loopback development relay uses its original tab-only bearer.
const persistent = location.protocol==='https:';
const signedIn=()=>!!(session.cookie || session.token);
const storage={
  get(key){try{return localStorage.getItem('pocket.'+key)||'';}catch{return '';}},
  put(key,value){try{
    if(value)localStorage.setItem('pocket.'+key,value);
    else localStorage.removeItem('pocket.'+key);
  }catch{}}
};
let installId='', loginAttempt=0, restoring=false, retryLogin, retryDelay=0;
function installation(){
  const current=installId||storage.get('install');
  if(/^[a-f0-9]{64}$/.test(current))return current;
  installId=Array.from(crypto.getRandomValues(new Uint8Array(32)),x=>x.toString(16).padStart(2,'0')).join('');
  storage.put('install',installId);
  return installId;
}
// A new browser profile can lose both its cookie and localStorage on a hard
// process stop immediately after sign-in. Commit the selector before login.
// The private CryptoKey is non-exportable and can only sign.
// Keep no password, bearer or cookie value in script-readable storage.
function startStore(update){
  if(!persistent)return Promise.resolve(null);
  return new Promise(resolve=>{
    let db,tx,done=false;
    const finish=value=>{
      if(done)return;
      done=true;
      clearTimeout(timer);
      db?.close();
      resolve(value);
    };
    const timer=setTimeout(()=>{try{tx?.abort();}catch{}finish(null);},1500);
    try{
      const open=indexedDB.open('codex.rs:pocket-start',1);
      open.onupgradeneeded=()=>open.result.createObjectStore('client');
      open.onblocked=open.onerror=()=>finish(null);
      open.onsuccess=()=>{
        db=open.result;
        if(done)return db.close();
        db.onversionchange=()=>db.close();
        try{
          try{tx=db.transaction('client','readwrite',{durability:'strict'});}
          catch{tx=db.transaction('client','readwrite');}
          const store=tx.objectStore('client'),request=store.get(0);
          let value;
          tx.oncomplete=()=>finish(value);
          tx.onabort=()=>finish(null);
          request.onsuccess=()=>{
            try{
              const previous=request.result||{};
              value=update(previous);
              if(value!==previous)store.put(value,0);
            }catch{tx.abort();}
          };
        }catch{finish(null);}
      };
    }catch{finish(null);}
  });
}
async function readInstall(){
  const row=await startStore(row=>/^[a-f0-9]{64}$/.test(row.install)?row:{install:installation()});
  if(row){
    installId=row.install;
    if(storage.get('install')!==installId)storage.put('install',installId);
    if(row.signout && !storage.get('signout'))storage.put('signout',row.signout);
  }
  return row;
}
function forgetStart(id,signout=false){
  return startStore(row=>((row.id && row.id!==id)||(row.signout && row.signout!==id))?row:
    {install:row.install||installation(),...(signout?{signout:id,privateKey:row.privateKey}:{})});
}
// This non-secret, session-only flag distinguishes a reload in the same
// browser process from a later launch which read its cookie from disk.
function writeWindow(mark=false){
  const flag='__Host-codex-rs-writing=1';
  try{
    if(mark)document.cookie=flag+'; Path=/; Secure; SameSite=Strict';
    return document.cookie.split('; ').includes(flag);
  }catch{return false;}
}
async function makeStartKey(){
  try{
    const pair=await crypto.subtle.generateKey({name:'ECDSA',namedCurve:'P-256'},false,['sign','verify']);
    const startKey=hex(new Uint8Array(await crypto.subtle.exportKey('raw',pair.publicKey)));
    if(!pair.privateKey.extractable && startKey.length===130){
      return {startKey,privateKey:pair.privateKey};
    }
  }catch{/* Cookies still work when the browser disables key persistence. */}
  return {};
}
async function saveStart(row,id,privateKey){
  const stored=await startStore(()=>({install:row.install,id,privateKey}));
  if(!stored)await forgetStart(row.id);
  else if(privateKey)writeWindow(true);
}
async function enrollPocket(body,row){
  if(!row)return rpc(body);
  const {startKey,privateKey}=await makeStartKey();
  const result=await rpc({...body,startKey});
  await saveStart(row,result.id,privateKey);
  return result;
}
async function proveStart(request,row,old={}){
  const result=await rpc(request,new AbortController(),old);
  if(!result.startChallenge || !row?.privateKey || !request.startDevice)return result;
  let signature;
  try{
    const purpose=request.op==='pocket_forget'?'forget':'start';
    const message=['codex.rs/pocket/'+purpose+'/v1',request.startDevice,row.install,result.startChallenge].join('\n');
    signature=await crypto.subtle.sign({name:'ECDSA',hash:'SHA-256'},row.privateKey,new TextEncoder().encode(message));
  }catch{throw Object.assign(Error('Key unavailable'),{status:401});}
  return rpc({...request,startProof:hex(new Uint8Array(signature))},new AbortController(),old);
}
async function resumePocket(old,row){
  const legacy=row && (!row.id || old.token)?await makeStartKey():{};
  const cold={op:'pocket_resume',previous:old.id,startKey:legacy.startKey};
  if(!old.token && row?.id && row.privateKey && !row.privateKey.extractable){
    cold.startDevice=row.id;
    cold.writing=writeWindow();
  }
  const result=await proveStart(cold,row,old);
  if(result.startPending && legacy.privateKey)await saveStart(row,result.id,legacy.privateKey);
  else if(result.startPending)writeWindow(true);
  else if(row && (row.privateKey||row.id!==result.id))await saveStart(row,result.id);
  return result;
}
function remember(){
  try {
    if(persistent || !session.token)sessionStorage.removeItem('pocket');
    else sessionStorage.setItem('pocket',JSON.stringify(session));
  }catch{}
  if(persistent && session.cookie)storage.put('device',session.id);
}
function previousSession(){
  try{return JSON.parse(sessionStorage.getItem('pocket'))||{};}catch{return {};}
}
function exclusiveAuth(run){
  return persistent && navigator.locks ? navigator.locks.request('pocket-auth',run) : run();
}
async function rpc(body, controller = new AbortController(), who = session) {
  const cancel=body.op==='pocket_forget',cold=body.op==='pocket_resume'||cancel,login=body.op==='login'||body.op==='register',reset=body.op==='resetRequest'||body.op==='resetConfirm';
  const secure=persistent && (cold || login || reset || who.cookie);
  const headers={'Content-Type':'application/json'};
  if(secure){
    headers['X-Codex-Pocket']='1';
    if(cold || login)body={...body,install:installation()};
    else if(!reset)headers['X-Codex-Device']=who.id;
    if(cold && who.token)headers.Authorization='Bearer '+who.token;
  }else if(!reset)headers.Authorization='Bearer '+(who.token||'');
  const timeout = setTimeout(() => controller.abort(), cold ? 8500 : 24000);
  try {
    const reply = await fetch('../api', {method:'POST', cache:'no-store',
      credentials:secure?'same-origin':'omit', redirect:'error', signal:controller.signal,
      headers,body:JSON.stringify({...body,web:true})});
    if (!reply.ok) {
      const text = await reply.text().catch(()=>'');
      throw Object.assign(new Error('HTTP ' + reply.status),{status:reply.status,body:text});
    }
    const data=await reply.json();
    if(secure && cold && body.startDevice && !body.startProof && /^[a-f0-9]{64}$/.test(data.startChallenge) &&
       !data.token && !data.cookie)return data;
    if(secure && cancel && data.signedOut===true && !data.token && !data.cookie)return data;
    if(secure && (login || cold) && (!data.cookie || !data.id || !data.user || data.token))
      throw new Error('Incompatible session transport');
    return data;
  } finally {clearTimeout(timeout);}
}
function selectable() {
  if (branch || pending || recording || encoding) {
    toast(t('请先结束当前任务','Finish the active task first'));
    return false;
  }
  return true;
}
// A read belongs to one selection. Long-poll heartbeats must not reset its
// deadline. Retrying requests a fresh snapshot only, never a replayed action.
const syncWait=$('#syncWait'), retrySync=$('#retrySync');
let read;
function cancelRead(){
  clearTimeout(read?.timer);
  read=undefined;
  syncWait.hidden=true;
}
function watchRead(unavailable=false, timedOut=false){
  if (!device) return;
  read ??= {id:device,thread:pin,start:Date.now(),attempts:0};
  read.unavailable=unavailable;
  read.timedOut=timedOut;
  scheduleRead(read);
}
function scheduleRead(wait){
  if (!wait || wait!==read || wait.id!==device || wait.thread!==pin) return;
  clearTimeout(wait.timer);
  if (document.hidden) return;
  const elapsed=Math.max(0,Date.now()-wait.start);
  const expired=elapsed>=25000 || wait.timedOut;
  const canRetry=wait.unavailable || expired;
  const label=expired?t('等待设备响应超时','Device response timed out'):
    wait.unavailable?t('对话暂不可用','Conversation unavailable'):t('正在同步对话','Syncing conversation');
  const message=syncWait.querySelector('span');
  if (message.textContent!==label) message.textContent=label;
  syncWait.hidden=false;
  retrySync.hidden=!canRetry;
  if (canRetry) status(t('等待重试','Waiting for retry'));
  syncWait.querySelector('.dots').hidden=canRetry;
  if (canRetry) return;
  const checkpoints=[5000,15000,25000];
  let renewed=false;
  if (elapsed>=checkpoints[wait.attempts]) {
    // A suspended tab can miss several checkpoints. Coalesce the missed reads.
    wait.attempts=elapsed>=15000?2:1;
    if (!retry && navigator.onLine && signedIn()) {
      cursor=revision=undefined;
      refresh(true);
      renewed=true;
    }
  }
  const delay=checkpoints[wait.attempts]-elapsed;
  wait.timer=setTimeout(()=>scheduleRead(wait),Math.max(1,delay));
  return renewed;
}
retrySync.textContent=t('重新同步','Retry sync');
retrySync.onclick=()=>{
  if (!read || retrySync.hidden || !signedIn() || !device || read.id!==device || read.thread!==pin) return;
  cancelRead();watchRead();
  cursor=revision=undefined;
  status(t('同步中','Connecting'),true);
  refresh(true);
};
function select(id, thread = '') {
  if (!selectable()) return;
  const threads = id===device ? view.threads : undefined;
  leave();
  if (id) {
    // Keep the conversation chrome, but never carry content across permissions.
    document.body.classList.add('conversation','switching');
    view.threads = threads;
    $('#welcome').hidden = true;
    $('#shortContext').textContent='';
    $('#metrics').dataset.key='';
    $('#title').textContent = threads?.find(row=>row.id===thread)?.title ||
      devices.find(d=>d.id===id)?.label || 'Codex Link';
    $('#progress').hidden = true;
    $('#metrics').replaceChildren();
    $('#heading').hidden = timeline.hidden = false;
    $('#blank').hidden = true;
  }
  device = id;
  pin = thread;
  retry = 0;
  revision = cursor = undefined;
  watchRead();
  refresh();
}
function themeTitle() {
  return document.documentElement.dataset.theme === 'light' ? t('深色模式','Dark mode') : t('浅色模式','Light mode');
}
function switchTheme() {
  const mode = document.documentElement.dataset.theme === 'light' ? 'dark' : 'light';
  applyTheme(mode);
  try {localStorage.setItem('theme',mode);} catch {}
}
function projectChoices() {
  if (!control || !view.independent || !Array.isArray(view.projects)) return [];
  return view.projects.slice(0,64).filter(p=>typeof p?.name==='string' && p.name &&
    typeof p.id==='string' && /^[a-f0-9]{32}$/.test(p.id));
}
function currentProject() {
  return projectChoices().find(p=>p.id===view.projectId);
}
function startChat(temporary=false) {
  if(temporary && !view.temporarySupported)return;
  const prefix=temporary?'draft-temp-':'draft-';
  if (!selectable() || !device || !control || !view.independent) return;
  const owner=device, choices=projectChoices();
  if (!choices.length) {
    // Compatibility with hosts that only know parent thread references.
    const parent=/^[a-zA-Z0-9_-]{1,56}$/.test(view.thread||'')?'_'+view.thread:'';
    select(device,prefix+uuid()+parent);
    return;
  }
  sheet(t('选择项目文件夹','Choose a project folder'));
  const search=el('input');
  search.id='projectSearch';
  search.type='search';
  search.placeholder=t('搜索项目','Find project');
  search.hidden=choices.length<6;
  $('#contents').append(search);
  const buttons=[];
  for (const folder of choices) {
    const current=folder.id===view.projectId;
    const detail=[folder.hint,current?t('当前','Current'):''].filter(Boolean).join(' · ');
    const b=option(folder.name,detail,()=>{
      if(owner!==device || !connected || !projectChoices().some(p=>p.id===folder.id)) {
        toast(t('项目已变化，请重新选择','Projects changed. Choose again.'));
        return;
      }
      select(owner,prefix+uuid()+'_p-'+folder.id);
    });
    b.classList.add('projectRow');
    b.dataset.project=folder.id;
    b.setAttribute('aria-current',String(current));
    b.prepend(el('i','','px folder'));
    buttons.push(b);
  }
  const empty=el('p',t('没有匹配的项目','No matching projects'));
  $('#contents').append(empty);
  empty.hidden=true;
  search.oninput=()=>{
    const query=search.value.trim().toLowerCase();
    for (const button of buttons) button.hidden=!button.textContent.toLowerCase().includes(query);
    empty.hidden=buttons.some(b=>!b.hidden);
  };
}
let lastHostUpdateState = '';
function hostUpdateInfo() {
  const u = view?.hostUpdate;
  if (!u || typeof u !== 'object' || !control) return null;
  const st = String(u.state || 'idle');
  const cur = u.current ? 'v' + u.current : '';
  const tgt = u.target ? 'v' + u.target : '';
  const size = Number(u.size) || 0;
  const rec = Number(u.received) || 0;
  const tot = Number(u.total) || size;
  const sz = size > 0 ? (size / 1048576).toFixed(1) + ' MiB' : '';
  if (st === 'checking') return {title: t('正在检查电脑更新…','Checking desktop update…'), detail: cur, cmd: 'cancel', enabled: true};
  if (st === 'available') return {title: t('远程更新到 ','Update PC to ') + tgt, detail: [cur, sz].filter(Boolean).join(' · '), cmd: 'install', enabled: true};
  if (st === 'downloading') {
    const pct = tot > 0 ? Math.min(100, Math.floor(rec * 100 / tot)) : 0;
    return {title: t('电脑正在下载更新 ','Downloading update ') + pct + '%', detail: tgt || cur, cmd: 'cancel', enabled: true};
  }
  if (st === 'verifying') return {title: t('电脑正在校验更新包…','Verifying update…'), detail: tgt || cur, cmd: '', enabled: false};
  if (st === 'ready') {
    if (u.blocker) return {title: t('更新就绪 · 等待重启 ','Ready · ') + tgt, detail: String(u.blocker), cmd: 'install', enabled: true};
    return {title: t('安装并重启电脑端 ','Install & restart PC ') + tgt, detail: t('已通过签名与 SHA-256 校验','Signed & verified'), cmd: 'install', enabled: true};
  }
  if (st === 'installing' || st === 'restarting') return {title: t('电脑正在安装并重启…','Desktop installing & restarting…'), detail: t('重启后将自动重连','Reconnects automatically'), cmd: '', enabled: false};
  if (st === 'current') return {title: t('远程检查电脑更新','Check desktop updates'), detail: [cur, t('已是最新','Up to date')].filter(Boolean).join(' · '), cmd: 'check', enabled: true};
  if (st === 'checkFailed' || st === 'failed') return {title: t('远程更新未完成','Desktop update failed'), detail: String(u.error || t('点此重试','Tap to retry')), cmd: 'check', enabled: true};
  return {title: t('远程检查电脑更新','Check desktop updates'), detail: cur, cmd: 'check', enabled: true};
}
async function remoteUpdate(command) {
  if (!connected || !control || !['check','install','cancel'].includes(command)) return;
  if (command === 'install') {
    const u = view?.hostUpdate || {};
    const msg = t(
      `确认远程更新这台电脑${u.target ? '到 v' + u.target : ''}？\n电脑端将校验签名与 SHA-256 并自动重启；如有运行中任务、终端或草稿，下载完成后会暂停等待空闲。`,
      `Update this computer remotely${u.target ? ' to v' + u.target : ''}?\nThe PC verifies the signature and SHA-256 before restarting. Active tasks, terminals or drafts pause restart until idle.`
    );
    if (!confirm(msg)) return;
  }
  const req = envelope('update');
  req.action.command = command;
  try {
    await rpc(req);
    toast(command === 'install' ? t('已发送远程更新指令','Remote update requested')
      : command === 'cancel' ? t('已取消远程更新','Remote update cancelled')
      : t('已发送检查更新指令','Checking for desktop updates…'));
    refresh();
  } catch (e) {
    toast(t('远程更新请求失败','Remote update request failed') + ' · ' + (e.status || 'NETWORK'));
  }
}
function syncHostUpdate() {
  const row = $('#hostUpdateRow');
  const info = hostUpdateInfo();
  if (info && view?.hostUpdate?.state) {
    const st = view.hostUpdate.state;
    if (st !== lastHostUpdateState) {
      if (lastHostUpdateState && st === 'available' && view.hostUpdate.target)
        toast(t('电脑发现新版本 v','Desktop update available: v') + view.hostUpdate.target);
      else if (lastHostUpdateState && (st === 'installing' || st === 'restarting'))
        toast(t('电脑正在安装更新并重启…','Desktop installing update & restarting…'));
      else if (lastHostUpdateState && st === 'ready' && view.hostUpdate.blocker)
        toast(String(view.hostUpdate.blocker));
      lastHostUpdateState = st;
    }
  }
  if (!row) return;
  if (!info) { row.hidden = true; return; }
  row.hidden = false;
  row.disabled = !info.enabled || !connected;
  row.querySelector('.optTitle').textContent = info.title;
  row.querySelector('small').textContent = info.detail;
  row.onclick = () => { if (info.cmd) remoteUpdate(info.cmd); };
}
function menu() {
  sheet(t('对话','Conversations'));
  const upd = hostUpdateInfo();
  if (upd) {
    const row = el('button', '', 'choice');
    row.id = 'hostUpdateRow';
    const title = el('span', upd.title, 'optTitle');
    const detail = el('small', upd.detail);
    row.append(el('i', '', 'px network'), title, detail);
    row.disabled = !upd.enabled || !connected;
    row.onclick = () => { if (upd.cmd) remoteUpdate(upd.cmd); };
    $('#contents').append(row);
  }
  if(projectChoices().length && connected && !branch && !pending) {
    const row=option(t('在项目中新建','New chat in project'),currentProject()?.name,()=>startChat());
    row.id='chooseProject';
    row.prepend(el('i','','px folder'));
  }
  if (!forkButton.hidden && !forkButton.disabled)
    option(t('分支对话','Fork conversation'),'⑂',()=>forkConversation());
  if (!forkButton.hidden && !forkButton.disabled && lastPrompt())
    option(t('撤回上一轮 · 在新分支中编辑文字','Edit last prompt in a fork'),'↶',()=>forkConversation(undefined,true));
  const search=el('input');
  search.id='threadSearch';
  search.type='search';
  search.placeholder=t('搜索对话','Search chats');
  search.oninput=syncThreadChoices;
  $('#contents').append(search);
  if (signedIn()) {
    option(t('设备','Devices'),devices.find(d => d.id === device)?.label,() => select(''));
    option(t('我的','Me'),'@'+session.user,()=>{if(selectable()){select('');home.open('me');}});
  }
  const list=el('div');
  list.id='threadChoices';
  $('#contents').append(list);
  syncThreadChoices();
  syncHostUpdate();
}
const taskNames=new Map([
  ['running',t('运行中','Running')],['review',t('待确认','Review')],
  ['queued',t('已排队','Queued')],['finished',t('已完成','Done')],
  ['failed',t('失败','Failed')]
]);
async function deleteChat(owner,id){
  if(deletion || owner!==device || !selectable() || !view.deleteSupported || !pin ||
     !view.threads?.some(r=>r.id===id && !['running','review','queued'].includes(r.state)))return;
  const request=envelope('delete');
  request.action.targetId=id;
  const item=deletion={owner,id};
  item.timer=setTimeout(()=>{
    if(deletion===item){deletion=null;toast(t('删除未确认，请刷新列表','Deletion unconfirmed. Refresh the list.'));}
  },25000);
  try{await rpc(request);refresh();}
  catch(e){if(deletion===item){clearTimeout(item.timer);deletion=null;toast(t('删除失败','Delete failed')+' · '+(e.status||'NETWORK'));}}
}
function deletionControls(button,owner,id){
  const remove=el('span',t('删除','Delete'),'deleteChat');
  remove.role='button';remove.tabIndex=0;
  remove.onclick=e=>{e.stopPropagation();deleteChat(owner,id);};
  remove.onkeydown=e=>{if(['Enter',' '].includes(e.key)){e.preventDefault();remove.click();}};
  button.append(remove);
  let start;
  button.onpointerdown=e=>{
    if(e.isPrimary && e.button===0 && e.target!==remove)start={id:e.pointerId,x:e.clientX,y:e.clientY};
  };
  const reset=()=>{start=null;button.style.removeProperty('transform');};
  button.onpointercancel=reset;
  button.onpointermove=e=>{
    if(start?.id!==e.pointerId)return;
    if(Math.abs(e.clientY-start.y)>22)return reset();
    const dx=Math.max(0,e.clientX-start.x);
    button.style.transform='translateX('+Math.min(dx,98)+'px)';
  };
  button.onpointerup=e=>{
    const swipe=start?.id===e.pointerId && e.clientX-start.x>=90 && Math.abs(e.clientY-start.y)<22;
    reset();
    if(swipe){
      button.suppressUntil=performance.now()+450;
      deleteChat(owner,id);
    }
  };
  button.addEventListener('click',e=>{if(performance.now()<button.suppressUntil){e.preventDefault();e.stopImmediatePropagation();}},true);
}
function syncThreadChoices(){
  const list=$('#threadChoices');
  if(!list)return;
  const search=$('#threadSearch'), owner=device;
  const threads=control && Array.isArray(view.threads)
    ? view.threads.filter(row=>typeof row?.id==='string' && row.id)
      .slice(0,24).sort((a,b)=>Number(!!b.pinned)-Number(!!a.pinned)) : [];
  for(const [key,draft] of drafts){
    if(!key.startsWith(owner+'/draft-') || key.startsWith(owner+'/draft-temp-'))continue;
    const id=key.slice(owner.length+1);
    if(!threads.some(r=>r.id===id))threads.unshift({id,title:draft.text?.slice(0,48)||draft.file?.name,local:true});
  }
  search.hidden=threads.length<=2 && !search.value;
  const query=search.value.trim().toLowerCase();
  const counts=new Map();
  for (const {title} of threads) counts.set(title,1+(counts.get(title)||0));
  const prior=new Map([...list.children].map(b=>[b.dataset.thread,b]));
  const shown=new Set();
  let index=0;
  for (const thread of threads) {
    const id=thread.id;
    if(shown.has(id))continue;
    shown.add(id);
    const current=id===(view.thread||pin);
    const draft=current ? !!(promptBox.value || file) : drafts.has(owner+'/'+id);
    const state=thread.state || (current && view.busy?'running':'');
    const title=typeof thread.title==='string' && thread.title || id;
    const detail=[thread.temporary?t('临时','Temp'):'',phases.get(thread.phase)||taskNames.get(state),counts.get(thread.title)>1?'#'+id.slice(-6):'',
      draft?t('草稿','Draft'):'',current?'✓':thread.pinned?'★':''].filter(Boolean).join(' · ');
    let button=prior.get(id);
    prior.delete(id);
    if(!button){
      button=option(title,'',()=>{
        if (device===owner && control) select(owner,id);
      },list);
      button.classList.add('threadRow');
      button.prepend(el('i','','px chat'));
      button.append(el('small'));
      button.dataset.thread=id;
      if(view.deleteSupported && !thread.local)deletionControls(button,owner,id);
    }
    const depth=Math.min(5,Math.max(0,Number(thread.depth)||0));
    button.style.paddingInlineStart=depth?(12+depth*14)+'px':'';
    button.classList.toggle('childThread',depth>0);
    const name=button.querySelector('span'), sub=button.querySelector('small');
    if (name.textContent!==title) name.textContent=title;
    if (sub.textContent!==detail) sub.textContent=detail;
    sub.hidden=!detail;
    if(button.dataset.state!==state)button.dataset.state=taskNames.has(state)?state:'';
    if(current)button.setAttribute('aria-current','true');
    else button.removeAttribute('aria-current');
    button.hidden=!!query && !button.textContent.toLowerCase().includes(query);
    if(list.children[index]!==button)list.insertBefore(button,list.children[index]);
    index++;
  }
  for(const old of prior.values())old.remove();
}
$('#nav').onclick = menu;
$('#create').onclick=()=>startChat();
$('#temporary').onclick=()=>startChat(true);
$('#temporary').append(el('span',t('临时','Temp')));
$('#temporary').ariaLabel=t('新建临时对话','New temporary chat');
async function completeLogout(id){
  if(!id)return;
  try{await rpc({op:'logout'},new AbortController(),{cookie:true,id});}
  catch(e){
    if(e.status!==401)throw e;
    const row=await startStore(row=>row);
    if(row?.signout===id && row.privateKey){
      try{await proveStart({op:'pocket_forget',startDevice:id},row);}
      catch(error){if(error.status!==401)throw error;}
    }
  }
  await forgetStart(id);
  if(storage.get('device')===id)storage.put('device','');
  if(storage.get('signout')===id)storage.put('signout','');
}
function logout(remote) {
  resetBranch();
  lastHostUpdateState = '';
  if(deletion){clearTimeout(deletion.timer);deletion=null;}
  const old=session;
  ++loginAttempt;
  restoring=false;
  clearTimeout(retryLogin);
  if(persistent && old.id && storage.get('device')===old.id)storage.put('device','');
  if(remote && old.cookie)storage.put('signout',old.id);
  suspendReads();
  upload?.abort();
  clearTimeout(pending?.timer);
  pending = null;
  leave();
  drafts.clear();
  devices = []; session = {}; device = pin = ''; connected = control = false;
  cursor=revision=undefined;
  retry=0;
  remember();
  $('#auth').reset();
  $('#resetForm').reset();
  $('#resetInfo').hidden=true;
  authMode='login'; resetSent=false;
  $('#invite').hidden=true;
  $('#email').hidden=true;
  if(!remote)return auth();
  const attempt=loginAttempt;
  const showAuth=()=>{if(attempt===loginAttempt && !signedIn())auth();};
  // Hide private content immediately. Complete the durable local sign-out
  // before presenting the login form, even if the network is unavailable.
  home.reset();
  $('#welcomeTitle').textContent=t('正在退出','Signing out');
  $('#subtitle').textContent='';
  status(t('正在退出','Signing out'),true);
  const end=old.cookie ? exclusiveAuth(async()=>{
    const marked=await forgetStart(old.id,true);
    if(marked?.signout===old.id)showAuth();
    await completeLogout(old.id);
  }) :rpc({op:'logout'},new AbortController(),old);
  end.catch(()=>{
    if(attempt===loginAttempt)toast(t('退出尚未确认，请联网后重试或从其他设备移除','Sign-out not confirmed. Reconnect or revoke this device in Link.'));
  }).finally(()=>{if($('#auth').hidden && $('#resetForm').hidden)showAuth();});
}
function beginSession(result){
  session=result;
  clearTimeout(retryLogin);
  retryDelay=0;
  authMode='login'; resetSent=false;
  $('#auth').reset();
  $('#resetForm').reset();
  $('#resetInfo').hidden=true;
  remember();
  refresh();
}
function restoreSession(){
  if(signedIn() || restoring || $('#login').disabled || authMode==='reset')return;
  const old=previousSession();
  if(!persistent){
    if(old.token)beginSession(old);else auth();
    return;
  }
  clearTimeout(retryLogin);
  const attempt=++loginAttempt;
  restoring=true;
  let known=!!(old.token||storage.get('device')),row;
  if(!storage.get('signout') && $('#auth').hidden && $('#resetForm').hidden){
    status(t('连接中','Connecting'),true);
    $('#welcomeTitle').textContent=t('正在连接','Connecting');
    $('#subtitle').textContent=t('恢复设备连接','Restoring your session');
  }
  exclusiveAuth(async()=>{
    if(attempt!==loginAttempt)return;
    row=await readInstall();
    if(attempt!==loginAttempt)return;
    known=known||!!row?.id;
    const pending=storage.get('signout')||row?.signout;
    if(pending){
      auth();
      await completeLogout(pending);
      return;
    }
    let result;
    try{result=await resumePocket(old,row);}
    catch(error){
      if(error.status===401 && row?.id)await forgetStart(row.id);
      throw error;
    }
    if(attempt===loginAttempt)beginSession(result);
  }).catch(e=>{
    if(attempt!==loginAttempt)return;
    if(e.status===401){
      remember();
      storage.put('device','');
      auth();
      return;
    }
    // A gateway failure, offline launch or rate limit is not revocation.
    // Never show an empty sign-in form over a known, recoverable session.
    if(!known || storage.get('signout'))auth();
    else {
      $('#welcomeTitle').textContent=t('正在重连','Reconnecting');
      $('#subtitle').textContent=t('网络恢复后自动继续','Resuming when online');
    }
    retryDelay=Math.min(15000,retryDelay*2||700);
    retryLogin=setTimeout(()=>{if(!document.hidden)restoreSession();},retryDelay);
  }).finally(()=>{if(attempt===loginAttempt)restoring=false;});
}
let authMode='login', resetSent=false, resetCooldownUntil=0, resetCooldownTimer=0;
function emailErrorText(e, fallback) {
  if(e?.status===429)return t('操作频繁，请稍后再试','Too many attempts. Try again shortly.');
  if(e?.status===503)return t('服务端尚未配置发信服务，请联系管理员重置密码','Email reset is not configured. Contact your admin.');
  if(e?.status===502)return t('验证码邮件发送失败，请稍后重试或联系管理员','Failed to send verification email. Retry later.');
  const msg=e?.body||'';
  if(msg.includes('Email already in use'))return t('此邮箱已被其他账号绑定','This email is already used by another account.');
  if(msg.includes('Email unchanged'))return t('新邮箱与当前绑定邮箱相同','That email is already bound to your account.');
  if(msg.includes('Valid email required'))return t('请输入有效的邮箱地址','Enter a valid email address.');
  if(msg.includes('Invalid or expired reset code')||msg.includes('Invalid or expired verification code'))
    return t('验证码无效、已过期或错误次数过多，请重新获取','Code is invalid, expired, or locked. Request a new code.');
  if(msg.includes('Check username and password'))return t('当前密码错误，请核对后重试','Incorrect password.');
  return fallback;
}
function updateResetCooldown() {
  clearTimeout(resetCooldownTimer);
  const left=Math.max(0,Math.ceil((resetCooldownUntil-Date.now())/1000));
  const btn=$('#sendResetCode');
  btn.disabled=left>0 || btn.dataset.busy==='1';
  btn.classList.toggle('secondary',resetSent);
  btn.textContent=btn.dataset.busy==='1'?t('发送中…','Sending…'):
    left>0?t(left+' 秒后重发','Resend ('+left+'s)'):
    resetSent?t('重新发送验证码','Resend code'):t('发送验证码','Send code');
  if(left>0)resetCooldownTimer=setTimeout(updateResetCooldown,500);
}
function auth() {
  $('#nav').disabled = $('#create').disabled = true;
  home.reset();
  const isReg=authMode==='register', isReset=authMode==='reset';
  $('#invite').hidden=!isReg;
  $('#inviteField').hidden=!isReg;
  $('#email').hidden=!isReg;
  $('#emailField').hidden=!isReg;
  $('#email').required=isReg;
  $('#invite').required=isReg;
  $('#auth').hidden=isReset;
  $('#resetForm').hidden=!isReset;
  $('#resetStep2').hidden=!resetSent;
  $('#haveResetCode').hidden=resetSent;
  $('#authActions').hidden=false;
  $('#register').hidden=false;
  $('#forgot').hidden=isReg||isReset;
  $('#welcomeTitle').textContent=isReset?t('重置账号密码','Reset your password'):
    isReg?t('创建 codex.rs 账号','Create a codex.rs account'):t('连接你的设备','Connect your devices');
  $('#subtitle').textContent=isReset?t('输入账号或绑定邮箱，通过 6 位验证码重设密码','Enter your username or bound email for a 6-digit code'):
    t('连接电脑，继续你的对话','Pick up a conversation from your desktop');
  $('#authNote').hidden=false;
  $('#authNote').textContent=isReset?t('重置密码后，该账号下所有设备都会退出登录。未绑定邮箱请联系管理员重置。',
    'Resetting signs out all devices. Contact your admin if no email is bound.'):
    t('请使用 codex.rs 账号。请勿输入 OpenAI 密码或密钥。中继服务可读取同步内容。',
    'Use your codex.rs account. Never enter an OpenAI password or key. The relay can read shared data.');
  status('Codex Link');
  $('#register').textContent=isReset||isReg?t('返回登录','Back to sign in'):t('使用邀请码注册','Register with an invite');
  $('#login').textContent=isReg?t('注册','Register'):t('登录','Sign in');
  $('#pass').autocomplete=isReg?'new-password':'current-password';
  if(isReset)updateResetCooldown();
}
$('#register').onclick = () => {
  authMode = authMode==='login' ? 'register' : 'login';
  resetSent=false; $('#resetInfo').hidden=true;
  auth();
};
$('#forgot').onclick = () => {
  authMode='reset';
  resetSent=false;
  $('#resetInfo').hidden=true;
  $('#resetForm').reset();
  if($('#user').value.trim())$('#resetAccount').value=$('#user').value.trim();
  auth();
  $('#resetAccount').focus();
};
$('#haveResetCode').onclick = () => {
  resetSent=true;
  auth();
  $('#resetCode').focus();
};
$('#sendResetCode').onclick = async () => {
  const account=$('#resetAccount').value.trim().toLowerCase();
  if(!account||account.length<3){toast(t('请输入有效的账号或邮箱','Enter a valid username or email'));$('#resetAccount').focus();return;}
  if($('#sendResetCode').disabled)return;
  $('#sendResetCode').dataset.busy='1';
  updateResetCooldown();
  try {
    await rpc({op:'resetRequest',account});
    resetSent=true;
    resetCooldownUntil=Date.now()+60000;
    $('#resetInfo').textContent=t('若该账号已绑定邮箱，6 位验证码已发送（10 分钟内有效）。未绑定邮箱请联系管理员重置。',
      'If this account has a bound email, a 6-digit code was sent (valid 10 min). Contact your admin if unbound.');
    $('#resetInfo').hidden=false;
    auth();
    $('#resetCode').focus();
  } catch(e) {
    toast(emailErrorText(e,t('验证码发送失败，请检查账号或网络','Could not send code. Check account or connection.')));
  } finally {
    delete $('#sendResetCode').dataset.busy;
    updateResetCooldown();
  }
};
$('#resetForm').onsubmit = async e => {
  e.preventDefault();
  if($('#resetSubmit').disabled)return;
  const account=$('#resetAccount').value.trim().toLowerCase();
  const code=$('#resetCode').value.trim();
  const password=$('#resetPass').value;
  const pass2=$('#resetPass2').value;
  if(!/^[0-9]{6}$/.test(code)){toast(t('请输入 6 位数字验证码','Enter the 6-digit code'));$('#resetCode').focus();return;}
  if([...password].length<6||new TextEncoder().encode(password).length>256){
    toast(t('新密码至少 6 个字符，最多 256 字节','Use 6+ characters and at most 256 bytes'));$('#resetPass').focus();return;
  }
  if(password!==pass2){toast(t('两次输入的新密码不一致','Passwords do not match'));$('#resetPass2').focus();return;}
  $('#resetSubmit').disabled=$('#register').disabled=true;
  try {
    const res=await rpc({op:'resetConfirm',account,code,password});
    authMode='login';
    resetSent=false;
    resetCooldownUntil=0;
    $('#resetForm').reset();
    $('#resetInfo').hidden=true;
    $('#auth').reset();
    if(res?.user)$('#user').value=res.user;
    auth();
    toast(t('密码已重置，请使用新密码登录','Password reset. Sign in with your new password.'));
    $('#pass').focus();
  } catch(e) {
    toast(emailErrorText(e,t('重置失败，请核对验证码后重试','Reset failed. Check the code and try again.')));
  } finally {$('#resetSubmit').disabled=$('#register').disabled=false;}
};
$('#auth').onsubmit = async e => {
  e.preventDefault();
  if($('#login').disabled || signedIn())return;
  const isReg=authMode==='register';
  const email=$('#email').value.trim().toLowerCase();
  if(isReg && !/^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(email)){
    toast(t('请输入有效的绑定邮箱','Enter a valid email address'));$('#email').focus();return;
  }
  const attempt=++loginAttempt;
  restoring=false;
  clearTimeout(retryLogin);
  $('#login').disabled = $('#register').disabled = $('#forgot').disabled = true;
  try {
    const body={op:isReg ? 'register' : 'login',user:$('#user').value.trim(),
      password:$('#pass').value,label:$('#deviceName').value.trim()||'iPhone',invite:$('#invite').value.trim()};
    if(isReg)body.email=email;
    const result=await exclusiveAuth(async()=>{
      if(!persistent)return rpc(body);
      const row=await readInstall();
      await completeLogout(storage.get('signout')||row?.signout);
      if(attempt===loginAttempt)return enrollPocket(body,row);
    });
    if(attempt!==loginAttempt)return;
    authMode='login';
    beginSession(result);
    if(persistent)navigator.storage?.persist?.().catch(()=>{});
  } catch(e) {
    if(attempt===loginAttempt)toast(emailErrorText(e,t('登录失败，请检查账号或网络','Check your account or connection')));
  } finally {$('#login').disabled = $('#register').disabled = $('#forgot').disabled = false;}
};
function suspendReads() {
  ++generation;
  clearTimeout(read?.timer);
  clearTimeout(timer);
  poll?.abort();
}
function refresh(reread=false) {
  ++generation;
  clearTimeout(timer);
  poll?.abort();
  if (document.hidden || navigationTimer || !signedIn()) return;
  $('#nav').disabled = false;
  $('#welcome').classList.add('signed');
  $('#authNote').hidden=$('#auth').hidden=$('#resetForm').hidden=$('#authActions').hidden=$('#register').hidden=true;
  if(!device)home.paint();
  $('#create').disabled = !!branch || !active || !control || !!pending || !view.independent;
  if (!active && !connected && retrySync.hidden) {
    status(t('同步中','Connecting'),true);
    $('#subtitle').textContent=t('同步中','Connecting');
  }
  pollOnce(generation,reread===true);
}
async function pollOnce(g,reread=false) {
  if (g!==generation || document.hidden || navigationTimer) return;
  poll = new AbortController();
  try {
    const request={op:'sync',device,pin,lifetime,cursor,revision,ack:home.ack()};
    if(reread && pin)request.refresh=true;
    const r = await rpc(request,poll);
    if (g !== generation) return;
    const reconnected = !connected;
    retry = 0; connected = true;
    devices = r.devices || []; cursor = r.cursor; revision = r.revision;
    home.receive(r);
    const d = devices.find(d => d.id === device);
    control = d?.level === 2;
    if (device && (!d?.online || !d.connected || (pin && !control) ||
        (active && !control && !$('footer').hidden))) {
      if (pending) {upload?.abort(); finish(false);}
      closeSheet();
      leave();
      pin = device = '';
      cursor = revision = undefined;
      toast(t('设备离线或权限有变','Device offline or permission changed'));
    }
    // Only retain local drafts while their host still grants control.
    for (const key of drafts.keys()) {
      if (!devices.some(host => host.connected && host.level === 2 && key.startsWith(host.id+'/'))) drafts.delete(key);
    }
    if (active && control && device && pin && r.device===device && r.pin===pin && pending?.committed) {
      const early=pending.file ? r.delivery?.uploadAck : r.delivery?.messageAck;
      if (early?.id===pending.id && typeof early.accepted==='boolean') finish(early.accepted);
    }
    if (!device) {
      status('Codex Link');
      home.paint();
    } else if (r.pin === pin && r.device === device && r.view) {
      const next = r.view;
      if(deletion && deletion.owner===device && next.deleteAck?.id===deletion.id){
        const {id}=deletion;
        clearTimeout(deletion.timer);deletion=null;
        if(next.deleteAck.ok){
          drafts.delete(device+'/'+id);
          if(pin===id){
            promptBox.value='';file=null;closeSheet();
            return select(device,'draft-'+uuid());
          }
        } else toast(t('删除失败','Delete failed')+' · '+next.deleteAck.code);
      }
      if (next.independent && control && !pin && next.thread) return select(device,next.thread);
      // A matching envelope can still contain an old public view. Keep the
      // previous transcript read-only and explicitly request a fresh snapshot.
      if(pin && !pin.startsWith('draft-') && !next.loading && !next.unavailable && next.thread!==pin) {
        connected=false; cursor=revision=undefined; retry=300;
        status(t('重新校验会话','Verifying conversation'),true); changeDraft();
        watchRead();
      } else if (next.unavailable || next.loading || !next.rows) {
        revision=undefined;
        watchRead(!!next.unavailable,!!next.timedOut);
        if (active) {connected=false; changeDraft();}
        if (!active) {
          $('#subtitle').textContent = next.unavailable ? t('对话不可用','Conversation unavailable') : t('正在同步对话','Syncing conversation');
          view.threads = next.threads;
          syncThreadChoices();
          const title=Array.isArray(next.threads) && next.threads.find(row=>row?.id===pin)?.title;
          if(title)$('#title').textContent=title;
          $('#create').disabled = !control || !next.independent;
        }
        if (next.unavailable) {
          connected = false; changeDraft(); status(t('暂不可用','Unavailable'));
        }
      } else {
        if (view.thread && view.thread !== next.thread && !pin && active) leave();
        cancelRead();
        view = next;
        if (branch && view.forkAck?.id===branch.id && branch.device===device && branch.source===pin && view.thread===pin) {
          const target = view.forkAck.thread, restore=branch.restore;
          resetBranch();
  lastHostUpdateState = '';
          if (control && view.forkAck.accepted===true && typeof target==='string' && target!==pin && /^[\w-]{1,96}$/.test(target) && !target.startsWith('draft-')) {
            if(restore && !drafts.has(device+'/'+target))keepDraft(device+'/'+target,{text:restore});
            return select(device,target);
          }
          toast(t('分支未创建，原对话已保留','Fork rejected. Original kept.'));
        }
        reconcileEchoes();
        const ack = pending?.file ? view.uploadAck : view.messageAck;
        if (pending?.committed && ack?.id === pending.id) finish(ack.accepted === true);
        if (pending && pending.committed && seen(pending)) {
          // Transcript and receipt travel independently. A text match can hide
          // the optimistic copy, but only the exact id can acknowledge a send.
          if (pending.receipt) $('#pending').replaceChildren();
          else finish(true);
        }
        if (!pending && pin.startsWith('draft-') && view.thread) {
          if (active) {
            keepDraft(device + '/' + view.thread,{text:promptBox.value,file});
            promptBox.value='';file=null;
          }
          return select(device,view.thread);
        }
        render();
      }
    } else if (device && (reconnected || r.device!==device || r.pin!==pin)) {
      // An unchanged heartbeat is not proof of a fresh grant or thread.
      connected=false; cursor=revision=undefined; retry=300;
      if(active){status(t('校验连接','Verifying access'),true);changeDraft();}
    }
  } catch(e) {
    if (g !== generation) return;
    if (e.status === 401) return logout(false);
    connected = false; cursor = revision = undefined;
    status(t('重连中','Reconnecting'),true);
    if(!active){home.paint();$('#subtitle').textContent=t('网络中断，重连中','Offline, reconnecting');}
    changeDraft();
    retry = Math.min(12000, retry * 2 || 600);
  }
  if (g === generation) timer = setTimeout(() => pollOnce(g),retry || (pending?.committed?5:50));
}
function envelope(kind,text='') {
  const {thread,turn,approval,scope} = view;
  const action = {kind,text,thread,turn,approval,scope};
  if (kind === 'message' && pin && view.prefs) action.preferences = prefs || view.prefs;
  return {op:'send',device,pin,action};
}
function resetBranch(message) {
  if (!branch) return;
  clearTimeout(branch.timer);
  branch.controller?.abort();
  branch=null;
  forkButton.removeAttribute('aria-busy');
  if (message) {
    toast(message);
    if (active) render();
  }
}
function lastPrompt() {
  if(!view.rewindTurnId)return;
  const rows=view.rows||[];
  for(let i=rows.length-1;i>=0;i--) {
    const row=rows[i];
    if(!row.user)continue;
    if(row.turnId===view.rewindTurnId && !row.truncated && row.text?.trim())return row;
    return;
  }
}
async function forkConversation(afterTurnId,rewind=false) {
  const prior=rewind ? lastPrompt() : null;
  if(rewind && (afterTurnId || !prior))return;
  if (branch || !active || !control || !connected || !view.thread || !view.forkSupported || view.busy ||
      (!pin || pin!==view.thread) || !selectable()) return;
  const item=branch={id:uuid(),source:view.thread,device,rewind,controller:new AbortController()};
  const action={thread:view.thread,forkId:item.id,afterTurnId};
  if(prior){item.restore=prior.text;action.beforeTurnId=prior.turnId;}
  forkButton.setAttribute('aria-busy','true');
  $('#create').disabled=true;
  changeDraft();
  status(rewind?t('正在撤回','Rewinding'):t('创建分支','Forking'),true);
  const fail=()=>{if (branch===item) resetBranch(t('分支未确认，请查看对话列表','Fork unconfirmed. Check history.'));};
  item.timer=setTimeout(fail,30000);
  try {
    await rpc({op:'send',device,pin,action:{kind:'fork',scope:view.scope,turn:view.turn,...action}},item.controller);
    if (branch===item) refresh();
  } catch {fail();}
}
async function command(kind) {
  if (!connected || !active || !control) return;
  const body = envelope(kind);
  if (kind !== 'deny' && !confirm(kind === 'allow' ? view.request || t('允许此操作？','Allow this action?') : t('停止当前任务？','Stop this task?'))) return;
  try {await rpc(body);}
  catch {toast(t('操作未确认','Action unconfirmed'));}
}
// Never reinterpret a tap that began before a live update as a new action.
// For example a Steer button can become Send when a turn finishes.
function bindAction(selector, mode, run) {
  const button=$(selector);
  let pressed;
  const stamp=()=>JSON.stringify([generation,device,pin,view.thread,view.scope,view.turn,view.approval,mode()]);
  button.onpointerdown=()=>{pressed=stamp();};
  button.onpointercancel=()=>{pressed=undefined;};
  button.onkeydown=e=>{if(e.key==='Enter' || e.key===' ')pressed=stamp();};
  button.onclick=()=>{
    const before=pressed;
    pressed=undefined;
    if(button.hidden || button.disabled)return;
    if(before && before!==stamp())return toast(t('任务已变化，请重新确认','Task changed. Check and try again.'));
    run(mode());
  };
}
bindAction('#allow',()=> 'allow',command);
bindAction('#deny',()=> 'deny',command);
bindAction('#send',primaryMode,send);
function encode(bytes) {
  let contents = '';
  for(let i=0;i<bytes.length;i+=8192) contents += String.fromCharCode(...bytes.subarray(i,i+8192));
  return btoa(contents);
}
function canComplete(item,body) {
  return pending===item && connected && active && control && view.uploads && body.pin===pin &&
    body.device===device && body.action.thread===view.thread && body.action.scope===view.scope &&
    body.action.turn===view.turn && (item.mode==='send' ? !view.busy : canFollow(item.mode));
}
async function transfer(item,body) {
  const f = item.file;
  const ref = {device:body.device,pin:body.pin,id:item.id};
  const bytes = new Uint8Array(await f.arrayBuffer());
  const digest = await crypto.subtle.digest('SHA-256',bytes);
  try {
    for (let i=0;i<f.size;i+=245760) {
      if (!canComplete(item,body)) throw new Error();
      const chunk = bytes.subarray(i,i+245760);
      const r = await rpc({...ref,op:'upload',offset:i,total:f.size,data:encode(chunk)},upload);
      if (r.offset !== i + chunk.length || r.complete !== (r.offset === f.size) || pending !== item) throw new Error();
      $('#pending small').textContent = Math.floor(r.offset * 100 / f.size) + '%';
    }
    if (!canComplete(item,body)) throw new Error();
    body.action.attachment = {id:item.id,size:f.size,name:f.name,sha256:hex(new Uint8Array(digest))};
  } catch(e) {
    rpc({...ref,op:'discard'}).catch(() => {});
    throw e;
  }
}
let lastSend=-Infinity;
async function send(mode=primaryMode(),choice=null,note=null) {
  if (choice && (mode!=='steer' || !replyEnabled() || liveQuestion()?.questionId!==choice.id))return;
  if ((!choice && !note && $('#send').disabled) || pending || !active || !connected || !control || branch) return;
  if (mode==='stop') return performance.now()-lastSend>=300 && primaryMode()==='stop' && command('stop');
  if (mode==='blocked')return;
  if (mode==='send' ? view.busy : !canFollow(mode)) return;
  if (!choice && !note && (!(promptBox.value.trim() || file) || (file && (!view.uploads || !pin))))return;
  stopSound();
  const text = note?'':choice?choice.text:promptBox.value.trim();
  const attachment=choice?null:note||file;
  const body = envelope('message',text);
  if(choice){
    delete body.action.preferences;
    body.action.answerTo=choice.id;
    body.action.picks=choice.picks;
  }
  const identity={text,name:attachment?.name};
  const item = pending = {...identity,note:!!note,file:attachment,choice:choice && {id:choice.id,turn:view.turn,thread:view.thread},id:uuid(),receipt:!!attachment || !!view.messageAckSupported,
    mode,queued:mode==='queue',
    matches:(view.rows || []).filter(x=>matchesItem(x,identity)).length +
      [...confirmed.children].filter(n=>n.receipt.text===text && n.receipt.name===identity.name).length};
  if (mode!=='send') {
    body.action[mode] = true;
    delete body.action.preferences;
  }
  if (item.receipt && !attachment) body.action.messageId = item.id;
  lastSend=performance.now();
  startEcho(text,attachment);
  if(!choice && !note){file = null; promptBox.value = '';}
  changeDraft();
  const expire = () => {if (pending === item) finish(false);};
  try {
    upload = new AbortController();
    if (item.file) await transfer(item,body);
    if (pending !== item) return;
    item.committed = true;
    item.timer = setTimeout(expire,32000);
    await rpc(body,upload);
  } catch(error) {
    // A missing POST response is ambiguous. The host can still confirm the
    // exact send on the independent poll. Do not reconstruct a second copy.
    if (item.committed && item.receipt && pending===item &&
        (!error.status || error.status===408 || error.status>=500)) {
      cursor=revision=undefined;
      refresh();
    } else expire();
  }
}
promptBox.onkeydown = e => {
  if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !e.isComposing) {
    e.preventDefault();
    if (['send','steer'].includes(primaryMode())) send();
  }
};
let pickedFor;
function pick(selector) {
  pickedFor = {key:draftKey()};
  $(selector).click();
}
$('#attach').onclick = () => {
  if (pending) return;
  stopSound();sheet(t('附件','Attach'));
  option(t('拍照或录像','Camera'),'›',() => {
    sheet(t('拍摄','Camera'));
    option(t('拍照','Photo'),'＋',()=>pick('#camera'));
    option(t('录像','Video'),'●',()=>pick('#video'));
  });
  option(t('文件','File'),'＋',()=>pick('#picker'));
};
$('#file button[data-icon]').onclick = () => {
  stopSound();
  file = null; changeDraft();
};
$('#video').onchange = $('#camera').onchange = $('#picker').onchange = e => {
  const f = e.target.files[0];
  e.target.value = '';
  const before=pickedFor;
  pickedFor=null;
  if (!f || pending || file || !active || !control || !pin || !view.uploads ||
      (before && before.key !== draftKey())) return;
  if (!f.size || f.size > 48 * 1024 * 1024) return toast(t('请选择不超过 48 MB 的非空文件','Choose a nonempty file up to 48 MB'));
  file = f; changeDraft();
};
$('#allow').textContent = t('审核','Review');
$('#deny').textContent = t('拒绝','Deny');
$('#user').placeholder = t('输入 codex.rs 账号','Enter your codex.rs username');
$('#pass').placeholder = t('至少 6 位','6+ characters');
$('#invite').placeholder = t('邀请码','Invite code');
promptBox.placeholder = t('给 Codex 发消息','Message Codex');
let recording, encoding, sound, audioURL, playing, voiceEpoch=0;
const hold=$('#hold'), badge=$('#recordBadge');
function isVoice(f) {return !!f && (f.kind==='voice' || f.seconds>0 && f.type?.startsWith('audio/'));}
function stopSound() {
  playing?.classList.remove('playing');
  playing=null;
  if(sound){sound.onended=sound.onerror=null;sound.pause();sound=null;}
  if (audioURL) URL.revokeObjectURL(audioURL);
  audioURL=null;
  $('#listen').textContent='▶';
  $('#listen').ariaLabel=t('试听','Preview');
}
$('#listen').onclick=()=>{if(file)playClip(file,$('#listen'));};
function playClip(clip,button){
  const same=button===playing;
  stopSound();
  if(same || recording || encoding)return;
  audioURL=URL.createObjectURL(clip);
  const player=sound=new Audio(audioURL);
  playing=button;
  button.classList.add('playing');
  if(button===$('#listen')){
    button.textContent='Ⅱ';
    button.ariaLabel=t('暂停','Pause');
  }
  player.onended=stopSound;
  const fail=()=>{if(sound===player){stopSound();toast(t('试听失败','Cannot play recording'));}};
  player.onerror=fail;
  player.play().catch(fail);
};
function voiceMode(voice) {
  hold.hidden=!voice;
  promptBox.hidden=voice;
  updateQuestionButtons();
  icon($('#voice'),voice?'keys':'mic');
  $('#composer').classList.toggle('talking',voice);
  $('#voice').ariaLabel=voice?t('键盘','Keyboard'):t('语音','Voice');
  if (voice) {promptBox.blur();hold.textContent=t('按住说话','Hold to talk');}
}
$('#voice').onclick=()=>{
  if(hold.hidden && !(navigator.mediaDevices?.getUserMedia && window.MediaRecorder)){
    sheet(t('无法使用麦克风','Microphone unavailable'));
    $('#contents').append(el('p',t('请用 Safari 打开并允许录音，也可直接附加音频文件。','Open in Safari and allow recording, or attach an audio file.')));
    option(t('文件','File'),'＋',()=>pick('#picker'));
    return;
  }
  endRecord(true);
  voiceMode(hold.hidden);
  if (hold.hidden) promptBox.focus();
};
function currentClip(r) {
  return r.epoch===voiceEpoch && !r.cancel && !document.hidden && control && active &&
    pin && view.uploads && r.thread===draftKey() && !pending && !file;
}
function dismissEncoding(){
  if(!encoding)return;
  clearTimeout(encoding.deadline);
  encoding.worker?.terminate();
  encoding=null;
  if(!recording)hold.textContent=t('按住说话','Hold to talk');
}
function clipError(r){
  if(encoding!==r)return;
  dismissEncoding();
  if(currentClip(r))toast(t('录音太短或听不到声音，请重试','No usable audio. Try recording again.'));
}
async function completeClip(r,parts) {
  if(encoding!==r)return;
  if(!currentClip(r)){dismissEncoding();return;}
  try {
    const raw=new Blob(parts,{type:r.recorder.mimeType || parts[0]?.type});
    if(!raw.size || raw.size>48*1024*1024)throw new Error();
    const bytes=await raw.arrayBuffer();
    if(encoding!==r)return;
    // A recorder may already produce 16 kHz mono WAV. In this case we
    // can skip Web Audio and let the same worker validate the container.
    const wav=/^audio\/(?:x-)?wav(?:$|;)/i.test(raw.type) && bytes.byteLength>=44 &&
      new DataView(bytes).getUint32(24,true)===16000 && new DataView(bytes).getUint16(22,true)===1;
    if(wav)return encodeClip(r,bytes,(bytes.byteLength-44)/2);
    const offline=new OfflineAudioContext(1,1,16000);
    let decoded=await offline.decodeAudioData(bytes);
    if(encoding!==r)return;
    if(decoded.sampleRate!==16000 || decoded.length<3200 || decoded.duration>92)throw new Error();
    const length=Math.min(decoded.length,90*16000);
    if(decoded.numberOfChannels>1){
      const mixer=new OfflineAudioContext(1,length,16000);
      const source=mixer.createBufferSource();
      source.buffer=decoded;source.connect(mixer.destination);source.start(0);
      decoded=await mixer.startRendering();
    }
    if(encoding!==r)return;
    const samples=new Float32Array(length);
    decoded.copyFromChannel(samples,0);
    encodeClip(r,samples,length);
  } catch {clipError(r);}
}
function encodeClip(r,samples,length) {
  try {
    const worker=r.worker=new Worker('./voice.js');
    worker.onerror=()=>clipError(r);
    worker.onmessage=e=>{
      if(encoding!==r)return;
      if(!e.data || e.data.byteLength!==44+length*2)return clipError(r);
      dismissEncoding();
      if(!currentClip(r))return;
      const seconds=Math.ceil(length/16000);
      const note=new File([e.data],'voice-'+seconds+'s-'+uuid().slice(0,10)+'.wav',{type:'audio/wav'});
      note.seconds=seconds;
      const mode=!view.busy?'send':canFollow('steer')?'steer':canFollow('queue')?'queue':null;
      if(!mode)return toast(t('当前无法发送语音','Voice unavailable in this chat'));
      send(mode,null,note);
    };
    worker.postMessage(samples,[samples.buffer||samples]);
  } catch {clipError(r);}
}
function endRecord(cancel) {
  if(cancel){++voiceEpoch;dismissEncoding();}
  const r=recording;
  if(!r) return;
  recording=null;
  clearTimeout(r.timer);clearInterval(r.tick);
  badge.hidden=true;badge.className=hold.className='';
  hold.textContent=t('按住说话','Hold to talk');
  r.cancel=cancel;
  try {
    if(r.recorder?.state==='recording'){
      r.released=!cancel;
      if(!cancel){
        encoding=r;
        hold.textContent=t('处理中…','Processing…');
        r.deadline=setTimeout(()=>clipError(r),10000);
      }
      r.recorder.stop();
    }
  } catch {clipError(r);}
  finally {r.stream?.getTracks().forEach(track=>track.stop());}
}
hold.oncontextmenu=e=>e.preventDefault();
hold.onpointerdown=async e=>{
  if(!connected || !control || !active || document.hidden || branch || recording || file || pending ||
      !pin || !view.uploads || !e.isPrimary || e.button!==0) return;
  e.preventDefault(); hold.setPointerCapture(e.pointerId);
  stopSound(); dismissEncoding();
  const r=recording={y:e.clientY,thread:draftKey(),id:e.pointerId,epoch:++voiceEpoch};
  hold.textContent=t('正在打开麦克风…','Opening microphone…');
  r.timer=setTimeout(()=>{if(recording===r) endRecord(true);},30000);
  try {
    const stream=await navigator.mediaDevices.getUserMedia({audio:{autoGainControl:true,noiseSuppression:true,echoCancellation:true,channelCount:1}});
    if(recording!==r) {stream.getTracks().forEach(track=>track.stop());return;}
    r.stream=stream;
    const interrupt=()=>{
      if(recording===r){
        endRecord(true);
        toast(t('录音中断，已取消','Recording interrupted and discarded'));
      } else if(encoding===r)clipError(r);
    };
    for(const track of stream.getTracks()) {
      track.addEventListener?.('ended',interrupt,{once:true});
      track.addEventListener?.('mute',interrupt,{once:true});
    }
    const rec=r.recorder=new MediaRecorder(stream);
    const parts=[];
    rec.ondataavailable=evt=>{if(!r.cancel && evt.data.size)parts.push(evt.data);};
    rec.onstop=()=>{if(r.released)completeClip(r,parts);else interrupt();};
    rec.onerror=interrupt;
    rec.start();r.started=performance.now();
    clearTimeout(r.timer);
    r.timer=setTimeout(()=>{if(recording===r){endRecord(true);toast(t("录音超过 90 秒，已取消","Recording cancelled at 90 seconds"));}},90000);
    const tick=()=>badge.querySelector('span').textContent=Math.min(90,Math.ceil((performance.now()-r.started)/1000))+' s / 90 s';
    tick();r.tick=setInterval(tick,500);
    badge.hidden=false;
    hold.classList.add('record');
    hold.textContent=recordHint(hold.classList.contains('cancel'));
  } catch {
    if (recording!==r) return;
    endRecord(true);
    toast(t('请检查麦克风权限','Check microphone access'));
  }
};
function recordHint(cancel){
  return cancel?t('松开取消','Release to cancel'):t('松开发送 · 上滑取消','Release to send · Slide up to cancel');
}
hold.onpointermove=e=>{
  if(!recording || e.pointerId!==recording.id) return;
  const cancel=recording.y-e.clientY>46;
  if(hold.classList.contains('cancel')===cancel)return;
  badge.classList.toggle('cancel',cancel);
  hold.classList.toggle('cancel',cancel);
  hold.textContent=recordHint(cancel);
};
hold.onpointerup=e=>{if(recording?.id===e.pointerId) endRecord(recording.y-e.clientY>46);};
hold.onpointercancel=hold.onlostpointercapture=e=>{if(recording?.id===e.pointerId) endRecord(true);};
// A standalone WebKit viewport can retain a smaller visual rectangle after
// resuming or dismissing the keyboard. The fixed layout viewport owns the
// idle screen. Temporarily follow the visual rectangle only while typing.
let lastViewport='', viewportFrame=0, settleTimer;
function viewport(){
  const root=document.documentElement, main=$('main'), vv=window.visualViewport;
  if(vv && Math.abs(vv.scale-1)>.01)return;
  const editing=document.activeElement?.matches('textarea,input:not([type=file]):not([type=range]),[contenteditable=true]');
  const keyboard=!!(editing && vv && innerHeight-vv.height>90);
  const height=keyboard?Math.round(vv.height):innerHeight;
  const offset=keyboard?Math.max(0,Math.round(vv.offsetTop)):0;
  const key=[height,innerWidth,offset,keyboard].join('/');
  if(key===lastViewport)return;
  lastViewport=key;
  const stick=active && (trackingLatest || gap()<=24);
  if(keyboard){
    root.style.setProperty('--height',height+'px');
    root.style.setProperty('--offset',offset+'px');
  }else{
    root.style.removeProperty('--height');
    root.style.removeProperty('--offset');
  }
  root.classList.toggle('typing',keyboard);
  main.classList.toggle('ime',keyboard);
  main.classList.toggle('compact',height<430);
  main.classList.toggle('short',height<295);
  if(active){
    measuredWidth=-1;
    changeDraft();
    follow(stick);
  }
}
function queueViewport(){
  if(!viewportFrame)viewportFrame=requestAnimationFrame(()=>{viewportFrame=0;viewport();});
}
function settleViewport(){
  queueViewport();
  clearTimeout(settleTimer);
  settleTimer=setTimeout(queueViewport,360);
}
window.visualViewport?.addEventListener('resize',queueViewport);
window.visualViewport?.addEventListener('scroll',queueViewport);
for(const name of ['resize','pageshow','orientationchange'])window.addEventListener(name,settleViewport);
for(const name of ['focusin','focusout','visibilitychange'])document.addEventListener(name,settleViewport);
viewport();
{
  if('serviceWorker' in navigator) {
    navigator.serviceWorker.register('./sw.js',{updateViaCache:'none'}).catch(()=>{});
    // A new worker can take control without interrupting a conversation.
    // Only auto-refresh an untouched, signed-out shell.
    navigator.serviceWorker.addEventListener('controllerchange',()=>{
      if(!signedIn() && !restoring && !$('#login').disabled && !$('#auth').hidden && $('#resetForm').hidden &&
         !$('#user').value && !$('#email').value && !$('#pass').value && !$('#invite').value && $('#shade').hidden)
        navigator.serviceWorker.controller?.postMessage({checkBuild:pocketBuild});
    });
    navigator.serviceWorker.addEventListener('message',e=>{
      if(e.source===navigator.serviceWorker.controller && e.data?.newBuild && e.data.newBuild!==pocketBuild &&
         !signedIn() && !restoring && !$('#login').disabled && !$('#auth').hidden && $('#resetForm').hidden &&
         !$('#user').value && !$('#email').value && !$('#pass').value && !$('#invite').value && $('#shade').hidden)location.reload();
    });
  }
  restoreSession();
  window.addEventListener('storage',e=>{
    if(!persistent || (e.key && e.key!=='pocket.device'))return;
    const current=storage.get('device');
    if(session.cookie && session.id!==current)logout(false);
    if(current && !signedIn() && !document.hidden)restoreSession();
  });
  // A page restored from Safari's back-forward cache may have missed
  // revocation, a completed turn or the end of an in-flight voice clip.
  const pause=()=>{
    endRecord(true);stopSound();
    if(!signedIn())return;
    suspendReads();
    connected=false;cursor=revision=undefined;
    if(active){changeDraft();status(t('等待连接','Waiting to connect'));}
  };
  const resume=()=>{
    if(document.hidden)return;
    if(!signedIn()){
      if(persistent && (storage.get('device')||storage.get('signout')||retryDelay))restoreSession();
      return;
    }
    connected=false;cursor=revision=undefined;
    if(active){changeDraft();status(t('校验连接','Verifying access'),true);}
    if (!scheduleRead(read)) refresh();
  };
  document.addEventListener('visibilitychange',()=>document.hidden?pause():resume());
  // WebKit can still fire a poll timer after navigation begins, while the
  // document is visible but no longer allowed to fetch. Invalidate reads
  // early. An interrupted navigation must not leave a live page suspended.
  window.addEventListener('beforeunload',()=>{
    if(!signedIn())return;
    suspendReads();
    clearTimeout(navigationTimer);
    navigationTimer=setTimeout(()=>{navigationTimer=undefined;resume();},2000);
  });
  window.addEventListener('pagehide',()=>{
    clearTimeout(navigationTimer);
    navigationTimer=undefined;
    pause();
  });
  window.addEventListener('pageshow',e=>{if(e.persisted)resume();});
  window.addEventListener('offline',pause);
  window.addEventListener('online',resume);
}
