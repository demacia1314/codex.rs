'use strict';

// Native Link's four home tabs. Only mobile presence is published.
// Notes are text, never commands. The PWA cannot expose a device screen.
function createHome() {
  const list=$('#starts'), tabs=$('#homeTabs'), title=$('#welcomeTitle'), statusLine=$('#subtitle');
  const labels={chats:t('聊天','Chat'),devices:t('设备','Devices'),friends:t('好友','Friends'),me:t('我的','Me')};
  let tab='devices', signature='', friends=[], links=[], notes=[], receipts=[], accountEmail='', publishing, changing;
  const seen=new Set();
  const online=()=>devices.filter(d=>d.online).length;
  const states=d=>!d.online?t('离线','Offline'):d.busy||d.working?t('运行中','Working'):t('在线','Online');
  const self=d=>d.id===session.id;
  const own=d=>d.user===session.user;
  // Legacy presence did not keep a form factor after disconnect. A name can
  // inform an offline icon only. It never controls routing or permissions.
  const phoneIcon=d=>d.mobile||(!d.online && /^(?:iPhone|iPad|Android|手机)(?:\s|$)/i.test(d.label));
  const shade=()=>$('#contents');
  const sub=s=>list.append(el('h2',s,'groupLabel'));
  const explain=s=>list.append(el('p',s,'detail'));
  const space=()=>list.append(el('div','','gap'));
  for(const b of tabs.querySelectorAll('button')){
    b.querySelector('span').textContent=labels[b.dataset.tab];
    b.onclick=()=>open(b.dataset.tab);
  }
  const action=(label,detail,go,icon='')=>{
    const button=option(label,detail,go);
    if(icon)button.prepend(el('i','','px '+icon));
    return button;
  };
  function entry(icon,label,detail,badge,go,lit=false) {
    const button=el('button','','roster');
    button.type='button';
    button.disabled=!go;
    const text=el('span');
    text.append(el('b',label),el('small',detail));
    button.append(el('i','','px '+icon),text);
    if(badge)button.append(el('small',badge,'badge'+(lit?' lit':'')));
    if(go){
      button.append(el('i','','chevron'));
      button.onclick=go;
    }
    list.append(button);
    return button;
  }
  function confirm(name,detail,cta,go,danger=false){
    sheet(name);
    shade().append(el('p',detail));
    const act=action(cta,'',go);
    act.classList.add(danger?'warn':'primary');act.id='applyAction';
    action(t('取消','Cancel'),'',()=>{});
  }
  function input(name, hint, initial, limit, cta, fn){
    sheet(name);
    const form=el('form','','homeInput'), field=el('input'), submit=el('button',cta,'primary');
    field.maxLength=limit;field.placeholder=hint;field.ariaLabel=name;
    field.spellcheck=false;
    field.autocomplete='off';field.autocapitalize='none';
    field.value=initial;
    field.required=true;submit.type='submit';
    form.onsubmit=e=>{
      e.preventDefault();
      if(!field.value.trim())return;
      if(fn(field.value.trim())!==false)closeSheet();
    };
    form.append(field,submit);shade().append(form);field.focus({preventScroll:true});
  }
  async function update(body) {
    if(!connected || !signedIn() || changing || document.hidden) {
      toast(t('连接或操作尚未完成','Wait for the connection or pending change'));return;
    }
    const current=session.id, request=new AbortController();
    changing=request;
    list.setAttribute('aria-busy','true');
    try{
      await rpc(body,request);
      if(current!==session.id)return;
      if(body.op==='rename_device' && body.device===session.id) {
        session.label=body.label;
        remember();
      }
      if(body.op==='providers')toast(t('已发起同账号设备同步','Provider sync started across your devices.'));
      if(body.op==='send')toast(t('留言已提交','Note submitted'));
      cursor=undefined;
      refresh();
    }catch(e){
      if(current!==session.id)return;
      if(e.status===401)return logout(false);
      toast(e.status===409?t('请求不可用，请检查账号或设备状态','Request unavailable. Check the user or device.'):
        t('操作未确认，请核对状态','Change not confirmed. Check the current status.'));
      if(!document.hidden){cursor=undefined;refresh();}
    }finally{
      if(changing===request){changing=null;list.removeAttribute('aria-busy');}
    }
  }
  function connection(d){
    const level=d.level===2?d.mobile?t('留言','Notes'):t('可操作','Control'):t('仅查看','View only');
    const name=d.label+' · @'+d.user;
    if(!d.connected){
      if(d.waiting)return confirm(name,t('取消本次连接请求？','Cancel the connection request?'),
        t('取消请求','Withdraw'),()=>update({op:'leave',device:d.id}),true);
      return confirm(name,t('申请连接，等待对方同意。有效期最长 30 分钟。','Ask to connect for up to 30 minutes. Approval required.'),
        t('请求连接','Request')+' · '+level,()=>update({op:'connect',device:d.id}));
    }
    if(!d.mobile && own(d))return select(d.id);
    sheet(name);
    if(d.online && !d.mobile)action(t('打开对话','Open chat'),level,()=>select(d.id),'monitor');
    if(d.mobile && d.level===2 && d.online)action(t('发送留言','Send a note'),'',
      ()=>input(name,t('最多 1200 字符','Up to 1200 characters'),'',1200,t('发送','Send'),
        text=>update({op:'send',device:d.id,pin:'',action:{kind:'note',text}})),'write');
    if(!own(d))action(t('断开连接','Disconnect'),'',()=>update({op:'leave',device:d.id}));
  }
  function showDevice(d){
    const same=self(d), mobile=same||phoneIcon(d), friend=!own(d);
    const badge=same?states(d):!d.online?t('离线','Offline'):d.waiting?t('等待确认','Waiting'):
      !d.connected?t('申请','Request'):d.busy?t('工作中','Working'):mobile?t('留言','Note'):
      d.level===2?t('对话','Chat'):t('查看','View');
    const detail=same?t('本机','This iPhone')+'  ·  @'+session.user:
      friend?(d.level===2?mobile?t('留言','Notes'):t('可操作','Control'):t('仅查看','View only'))+'  ·  @'+d.user:
      (mobile?t('手机','Phone'):t('电脑','Desktop'))+'  ·  '+states(d);
    const go=same?()=>open('me'):d.online||d.waiting?()=>connection(d):null;
    const button=entry(mobile?'phone':d.online&&d.connected?'monitor':'network',d.label,detail,badge,go,!!d.connected&&d.online);
    button.dataset.device=d.id;
    button.classList.toggle('busy',!!d.busy || d.waiting===true);
  }
  function loginStamp(d){
    if(!d.linkedAt)return t('登录时间未知','Sign-in date unavailable');
    return new Date(d.linkedAt*1000).toLocaleString(zh?'zh-CN':'en-GB',
      {month:'short',day:'numeric',year:'numeric',hour:'2-digit',minute:'2-digit'});
  }
  function manageOffline(group){
    const label=group[0].label;
    sheet(label+' · '+t('离线设备','Offline devices'));
    shade().append(el('p',t('核对登录时间和设备编号，勾选要退出的设备。','Check sign-in times and IDs. Select devices to sign out.')));
    const picked=new Set();
    const next=el('button','','choice warn');
    next.id='reviewOffline';
    const change=()=>{
      next.disabled=!picked.size;
      next.textContent=t('移除所选设备','Remove selected')+' · '+picked.size;
    };
    for(const d of group){
      const button=el('button','','choice offlinePick');
      button.setAttribute('aria-pressed','false');
      const check=el('b','+');
      button.append(check,el('span','#'+d.id.slice(-6)),el('small',loginStamp(d)));
      button.onclick=()=>{
        if(picked.has(d.id))picked.delete(d.id);else picked.add(d.id);
        const checked=picked.has(d.id);
        check.textContent=checked?'✓':'+';
        button.setAttribute('aria-pressed',String(checked));
        change();
      };
      shade().append(button);
    }
    change();
    next.onclick=()=>{
      const devices=[...picked];
      if(!devices.length)return;
      const ids=devices.map(id=>'#'+id.slice(-6)).join('  ');
      confirm(label,t('以下设备将退出登录。若有设备已上线，本次操作将取消。','These devices will sign out. If any come online the entire request is cancelled.')+' '+ids,
        t('确认移除','Remove')+' · '+devices.length,()=>update({op:'revoke_offline',devices,label}),true);
    };
    shade().append(next);
  }
  function ownRows(mine,show){
    const groups=new Map(), active=new Set();
    for(const d of mine){
      if(self(d)||d.online){
        active.add(d.label);
        show(d);
      }else{
        if(!groups.has(d.label))groups.set(d.label,[]);
        groups.get(d.label).push(d);
      }
    }
    for(const [label,group] of groups){
      if(group.length===1 && !active.has(label)){show(group[0]);continue;}
      group.sort((a,b)=>(b.linkedAt||0)-(a.linkedAt||0));
      entry(group.some(phoneIcon)?'phone':'network',label,t('同名离线设备 · 点按管理','Offline devices · Manage'),
        String(group.length),()=>manageOffline(group)).classList.add('offlineGroup');
    }
  }
  // The PWA opens chats on an authorized host. Never claim that an iPhone
  // exposes a local Core, and re-check access on the actual connection.
  const chatHosts=()=>devices.filter(d=>!self(d)&&!phoneIcon(d)&&d.online && (own(d)||d.level>0));
  function renderChats(){
    const hosts=chatHosts();
    if(!hosts.length){
      const empty=el('div','','emptyChats');
      const link=el('button',t('查看设备','Show devices'));
      link.onclick=()=>open('devices');
      empty.append(el('i','','px terminal'),el('b',t('还没有在线的电脑','No desktops online')),link);
      list.append(empty);
      return;
    }
    for(const d of hosts){
      entry('terminal',d.label,own(d)?t('我的电脑','My desktop'):'@'+d.user,
          d.busy?t('工作中','Working'):t('打开','Open'),()=>d.connected ? select(d.id) : connection(d),true);
    }
  }
  // The PWA can initiate a transfer, but is never a key recipient.
  // Cross-device provider import is retired. Provider configuration is synced
  // through the authenticated cloud settings channel instead of peer transfer.
  const providerPeers=()=>[];
  function providers(){
    const peers=providerPeers();
    if(peers.length<2)return toast(t('需要两台在线的电脑或安卓设备','Two online desktops or Android devices are required.'));
    sheet(t('导入模型服务','Import providers'));
    const form=el('form','','providerForm');
    function menu(caption){
      const label=el('label',caption),select=el('select');
      for(const peer of peers)select.add(new Option(peer.label+'  ·  #'+peer.id.slice(-6),peer.id));
      label.append(select);form.append(label);
      return select;
    }
    const source=menu(t('从','From')),dest=menu(t('导入到','To'));
    dest.selectedIndex=1;
    for(const [a,b] of [[source,dest],[dest,source]])a.onchange=()=>{
      if(a.value===b.value)b.value=peers.find(d=>d.id!==a.value).id;
    };
    let replace=true;
    const modes=el('div'),submit=el('button',t('立即导入','Import now'),'primary');
    for(const value of [true,false]){
      const button=el('button',value?t('覆盖','Replace'):t('追加','Append'));
      button.type='button';
      button.setAttribute('aria-pressed',String(value));
      button.onclick=()=>{
        replace=value;
        for(const item of modes.children)item.setAttribute('aria-pressed',String(item===button));
      };
      modes.append(button);
    }
    const here=session.id;
    form.append(modes,el('small',t('同账号设备直接加密同步，无需双端确认。密钥不会传给此网页。','Syncs directly between your signed-in devices. Keys stay off this page.')),submit);
    form.onsubmit=e=>{
      e.preventDefault();
      const ids=new Set(providerPeers().map(d=>d.id));
      if(here!==session.id || !ids.has(source.value) || !ids.has(dest.value) || source.value===dest.value){
        closeSheet();return toast(t('设备已变化，请重新选择','Devices changed. Choose again.'));
      }
      closeSheet();
      update({op:'providers',kind:'suggest',transfer:uuid(),device:dest.value,peer:source.value,replace});
    };
    shade().append(form);
  }
  function renderDevices(){
    const mine=devices.filter(own), shared=devices.filter(d=>!own(d));
    if(links.length){
      sub(t('设备连接','Connections'));
      for(const d of links){
        entry('phone',d.label,'@'+d.user,d.allowed?t('已连接','Active'):t('待确认','Review'),()=>{
          sheet(d.label+' · @'+d.user);
          if(!d.allowed)action(t('允许留言，最长 30 分钟','Allow notes for up to 30 min'),'',()=>
            update({op:'permit',device:d.id,request:d.request,level:d.level}),'shield');
          action(d.allowed?t('断开','Disconnect'):t('拒绝','Decline'),'',()=>
            update({op:'disconnect',device:d.id,request:d.request}));
        });
      }
    }
    if(providerPeers().length>=2){
      entry('chip',t('导入模型服务','Import providers'),t('在我的设备间传输','Between my devices'),'',providers,true).id='providerImport';
    }
    sub(t('我的设备','My devices'));
    ownRows([...mine.filter(d=>!self(d)),...mine.filter(self)],showDevice);
    if(!mine.some(d=>!self(d)&&!phoneIcon(d)))
      explain(t('在电脑端登录同一 codex.rs 账号','Use the same codex.rs account on your computer'));
    if(shared.length) {
      sub(t('好友共享','Shared by friends'));
      explain(t('每次连接都需确认，最长 30 分钟。','Each connection needs approval and lasts up to 30 minutes.'));
      shared.forEach(showDevice);
    }
    if(notes.length){
      sub(t('最近留言','Recent notes'));
      for(const note of notes)entry('chat','@'+note.from,note.text,'',()=>{
        sheet('@'+note.from);shade().append(el('p',note.text,'noteText'));
      });
    }
  }
  function friendActions(f){
    const user=f.user, who='@'+user;
    sheet(who);
    if(!f.accepted && f.incoming)action(t('接受邀请','Accept request'),'',()=>update({op:'accept',user}),'chat');
    if(f.accepted) {
      const shared=f.level>0;
      const name=shared?t('关闭本机留言','Disable notes'):t('允许申请给本机留言','Allow note requests');
      action(name,'',()=>confirm(who,shared?t('现有连接将断开。','Existing connections will close.'):
        t('每次连接仍要你确认。仅可发送文字留言。','You must approve each connection. Text notes only.'),name,
        ()=>update({op:'grant',user,level:shared?0:2}),shared),'shield');
    }
    const label=f.accepted?t('删除好友','Remove friend'):f.incoming?t('拒绝申请','Decline'):t('撤回申请','Withdraw');
    action(label,'',()=>confirm(who,f.accepted?t('同时撤销彼此的设备共享。','All mutual device sharing will stop.'):label,
      label,()=>update({op:'remove',user}),true)).classList.add('warn');
  }
  function renderFriends(){
    const label=t('添加好友','Add friend');
    entry('write',label,t('通过 codex.rs 账号添加','Use a codex.rs username'),'+',()=>
      input(label,t('账号','Username'),'',32,t('发送申请','Send request'),v=>{
        const user=v.toLowerCase();
        if(!/^[a-z0-9_-]{3,32}$/.test(user)||user===session.user||friends.some(f=>f.user===user)){
          toast(t('请检查账号或已有申请','Check the username or existing requests'));return false;
        }
        update({op:'request',user});
      }),true);
    for(const accepted of [false,true]){
      const group=friends.filter(f=>!!f.accepted===accepted);
      if(!group.length)continue;
      sub(accepted?t('好友','Friends'):t('好友申请','Requests'));
      for(const f of group)entry('chat','@'+f.user,
        !accepted?f.incoming?t('请求添加你','Wants to connect'):t('已发送申请','Request sent'):
        f.level>0?t('允许申请留言','Note requests on'):t('未共享本机','Private'),
        accepted?states(f):f.incoming?t('处理','Review'):t('等待中','Waiting'),
        ()=>friendActions(f),!!f.online||(!accepted&&f.incoming));
    }
    if(!friends.length)explain(t('还没有好友','No friends yet'));
  }
  function manageDevice(d){
    sheet(d.label);
    shade().append(el('p','#'+d.id.slice(-6)+' · '+loginStamp(d)));
    const name=t('修改设备名','Rename device');
    action(name,'',()=>input(name,d.label,d.label,40,t('保存','Save'),value=>{
      if(new TextEncoder().encode(value).length>72 || /[\0-\x1f\x7f\u202a-\u202e\u2066-\u2069]/.test(value)){
        toast(t('名字过长或含控制符','Use a shorter name without control characters'));return false;
      }
      if(value!==d.label)update({op:'rename_device',device:d.id,label:value});
    }),'write');
    if(!self(d)){
      const revoke=t('移除设备','Revoke device');
      action(revoke,'',()=>confirm(d.label,t('该设备将退出登录，连接立即中断。','Sign out this device and end its connections.'),
        revoke,()=>update({op:'revoke',device:d.id}),true)).classList.add('warn');
    }
  }
  async function checkShellUpdate(){
    const current=session.id;
    try {
      const worker=await navigator.serviceWorker?.getRegistration();
      if(!worker)throw new Error();
      await worker.update();
      const pendingUpdate=worker.installing||worker.waiting;
      if(pendingUpdate){
        await new Promise((resolve,reject)=>{
          const wait=setTimeout(reject,15000);
          pendingUpdate.addEventListener('statechange',()=>{
            if(['activated','redundant'].includes(pendingUpdate.state)){
              clearTimeout(wait);
              if(pendingUpdate.state==='activated')resolve();else reject();
            }
          });
        });
      }
      const match=(await caches.keys()).some(k=>k==='pocket:'+new URL('./',location.href).pathname+':'+pocketBuild);
      if(current!==session.id || device || !$('#shade').hidden)return;
      if(match)return toast(t('已是最新版本','Up to date')+' · '+pocketBuild);
      confirm(t('有新版本','Update ready'),t('重新打开会清除未发送的草稿。','Reloading clears unsent drafts.'),t('重新打开','Reload'),()=>location.reload());
    }catch{toast(t('暂时无法确认版本','Could not check for updates'));}
  }
  function openEmailSheet() {
    sheet(accountEmail ? t('更换绑定邮箱','Change recovery email') : t('绑定恢复邮箱','Bind recovery email'));
    const form=el('form','','emailSheet');
    const mailWrap=el('label',t('新邮箱地址','New email'));
    const mailInput=el('input'); mailInput.type='email'; mailInput.required=true;
    mailInput.maxLength=254; mailInput.autocapitalize='none'; mailInput.spellcheck=false;
    mailInput.placeholder='name@example.com'; mailInput.value=accountEmail;
    mailWrap.append(mailInput);
    const passWrap=el('label',t('当前账号密码','Current password'));
    const passInput=el('input'); passInput.type='password'; passInput.required=true;
    passInput.maxLength=256; passInput.autocomplete='current-password';
    passInput.placeholder=t('输入当前密码验证身份','Verify your current password');
    passWrap.append(passInput);
    const sendBtn=el('button',t('发送验证码','Send code'),'secondary');
    sendBtn.type='button';
    const info=el('p','','authInfo'); info.hidden=true;
    const codeWrap=el('label',t('邮箱验证码（6 位数字）','6-digit verification code'));
    codeWrap.hidden=true;
    const codeInput=el('input'); codeInput.inputMode='numeric'; codeInput.maxLength=6;
    codeInput.autocomplete='one-time-code'; codeInput.placeholder='123456';
    codeWrap.append(codeInput);
    const saveBtn=el('button',t('确认绑定','Save email'),'primary');
    saveBtn.type='submit'; saveBtn.hidden=true;
    let cooldown=0, timerId=0, sent=false;
    const tickCooldown=()=>{
      clearTimeout(timerId);
      const left=Math.max(0,Math.ceil((cooldown-Date.now())/1000));
      sendBtn.disabled=left>0||sendBtn.dataset.busy==='1';
      sendBtn.textContent=sendBtn.dataset.busy==='1'?t('发送中…','Sending…'):
        left>0?t(left+' 秒后重发','Resend ('+left+'s)'):
        sent?t('重新发送验证码','Resend code'):t('发送验证码','Send code');
      if(left>0 && form.isConnected)timerId=setTimeout(tickCooldown,500);
    };
    sendBtn.onclick=async()=>{
      const email=mailInput.value.trim().toLowerCase(), password=passInput.value;
      if(!/^[^\s@]+@[^\s@]+\.[^\s@]{2,}$/.test(email)){toast(t('请输入有效的邮箱地址','Enter a valid email address'));mailInput.focus();return;}
      if(!password){toast(t('请输入当前密码','Enter your current password'));passInput.focus();return;}
      sendBtn.dataset.busy='1'; tickCooldown();
      try {
        await rpc({op:'emailCode',email,password});
        sent=true; cooldown=Date.now()+60000;
        info.textContent=t('6 位验证码已发送至新邮箱（10 分钟内有效）','A 6-digit code was sent to the new email (valid 10 min).');
        info.hidden=false; codeWrap.hidden=false; saveBtn.hidden=false;
        codeInput.focus();
      } catch(e) {
        toast(emailErrorText(e,t('验证码发送失败，请检查密码或网络','Failed to send code. Check password or network.')));
      } finally {delete sendBtn.dataset.busy; tickCooldown();}
    };
    form.onsubmit=async e=>{
      e.preventDefault();
      if(!sent||saveBtn.disabled)return;
      const email=mailInput.value.trim().toLowerCase(), code=codeInput.value.trim();
      if(!/^[0-9]{6}$/.test(code)){toast(t('请输入 6 位数字验证码','Enter the 6-digit code'));codeInput.focus();return;}
      saveBtn.disabled=true;
      try {
        const res=await rpc({op:'setEmail',email,code});
        accountEmail=res?.email||email;
        closeSheet();
        signature=''; paint();
        toast(t('绑定邮箱已更新','Recovery email updated'));
      } catch(e) {
        toast(emailErrorText(e,t('绑定失败，请核对验证码','Verification failed. Check the code.')));
      } finally {saveBtn.disabled=false;}
    };
    form.append(mailWrap,passWrap,sendBtn,info,codeWrap,saveBtn);
    shade().append(form);
    mailInput.focus({preventScroll:true});
  }
  function renderMe(){
    entry('avatar','@'+session.user,t('codex.rs 账号','codex.rs account'),t('复制','Copy'),async()=>{
      try{await navigator.clipboard.writeText(session.user);toast(t('账号已复制','Username copied'));}
      catch{toast('@'+session.user);}
    },true);
    entry('network',t('绑定邮箱','Recovery email'),
      accountEmail || t('未绑定 · 绑定后可找回密码','Not set · Bind for password recovery'),
      accountEmail ? t('更换','Change') : t('绑定','Bind'),
      connected ? openEmailSheet : null, !!accountEmail);
    sub(t('我的设备','My devices'));
    ownRows(devices.filter(own),d=>entry(self(d)||phoneIcon(d)?'phone':'monitor',d.label,self(d)?t('本机','This iPhone'):states(d),
        '#'+d.id.slice(-6),()=>manageDevice(d)));
    sub(t('偏好','Preferences'));
    if(!$('#install').hidden)entry('phone',$('#install').textContent,'Safari','',()=>$('#install').click());
    entry('chip',themeTitle(),t('保存在本机','On this device'),'◐',()=>{switchTheme();signature='';paint();});
    entry('terminal',t('检查应用更新','Check for updates'),'iOS PWA · '+pocketBuild,'',checkShellUpdate);
    if(location.origin==='https://ios.codex.rs.demacia1314.icu')
      entry('monitor',t('其他设备下载','Get the app'),'Windows · Android','↗',()=>window.open('/downloads/','_blank','noopener,noreferrer'));
    space();
    entry('shield',t('退出登录','Sign out'),t('将清除本机未发出的草稿','Clears unsent drafts on this device'),'',
      ()=>confirm('@'+session.user,t('退出后需重新登录。','Sign in again to reconnect.'),t('退出登录','Sign out'),()=>logout(true),true)).classList.add('warn');
  }
  function open(next){
    if(!(next in labels)||!signedIn()||device)return;
    closeSheet();
    if(tab!==next){
      tab=next;$('#welcome').scrollTop=0;
      list.getAnimations?.().forEach(a=>a.cancel());
      if(!matchMedia('(prefers-reduced-motion: reduce)').matches)
        list.animate?.([{opacity:.7,transform:'translateY(5px)'},{opacity:1,transform:'translateY(0)'}],{duration:170,easing:'ease-out'});
    }
    paint();
  }
  function paint(){
    if(!signedIn()||device)return;
    $('#welcome').classList.add('signed');tabs.hidden=false;
    $('#presence').textContent=connected?t('在线','Connected'):t('连接中','Connecting');
    for(const b of tabs.querySelectorAll('button')){
      b.setAttribute('aria-pressed',String(tab===b.dataset.tab));
      b.classList.toggle('unread',b.dataset.tab==='friends'&&friends.some(f=>!f.accepted&&f.incoming));
    }
    title.textContent=labels[tab];
    const summary=tab==='chats'?t('选择电脑继续对话','Choose a desktop to continue'):tab==='devices'?online()+t(' 台在线',' online')+'  ·  '+devices.filter(d=>d.busy).length+t(' 台工作中',' working'):
      tab==='friends'?friends.filter(f=>f.accepted).length+t(' 位好友',' friends'):'@'+session.user;
    statusLine.textContent=connected?summary:t('网络中断，重连中','Offline, reconnecting');
    const next=JSON.stringify([tab,devices,friends,links,notes.length,notes[0]?.id,accountEmail,document.documentElement.dataset.theme]);
    if(signature===next && list.childElementCount)return;
    signature=next;
    list.replaceChildren();
    if(tab==='chats')renderChats();
    else if(tab==='devices')renderDevices();
    else if(tab==='friends')renderFriends();
    else renderMe();
  }
  function receive(data){
    friends=data.friends||[];
    links=data.links||[];
    if(typeof data.email==='string')accountEmail=data.email;
    else if(data.email===null)accountEmail='';
    receipts=[];
    for(const msg of data.actions||[]){
      if(!msg?.receipt)continue;
      receipts.push(msg.receipt);
      if(seen.has(msg.receipt))continue;
      seen.add(msg.receipt);
      if(seen.size>96)seen.delete(seen.values().next().value);
      if(msg.action?.kind!=='note'||typeof msg.action.text!=='string')continue;
      notes.unshift({id:msg.receipt,from:msg.from,text:Array.from(msg.action.text).slice(0,1200).join('')});
      if(notes.length>12)notes.pop();
      toast('@'+msg.from+t(' 发来了留言',' sent a note'));
    }
    if(data.needsPublish && !publishing && signedIn()){
      const req=publishing=new AbortController();
      rpc({op:'publish',view:{mobile:true,title:'iPhone'}},req)
        .catch(()=>{}).finally(()=>{if(publishing===req)publishing=null;});
    }
  }
  function reset(){
    publishing?.abort();changing?.abort();
    publishing=changing=null;
    list.removeAttribute('aria-busy');
    tab='devices';friends=[];links=[];notes=[];receipts=[];accountEmail='';seen.clear();signature='';
    $('#welcome').classList.remove('signed');
    tabs.hidden=true;list.replaceChildren();
  }
  return {receive,paint,reset,open,ack:()=>receipts};
}
