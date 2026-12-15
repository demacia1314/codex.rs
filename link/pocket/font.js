'use strict';
// Keep the appearance preference separate from attachments and from the
// public shell cache. This database contains at most one local font.
(()=>{
  const key='pocket-face:'+location.pathname;
  let selected, revision=0;
  async function storage(action, value){
    const db=await new Promise((resolve,reject)=>{
      const req=indexedDB.open(key,1);
      req.onupgradeneeded=()=>req.result.createObjectStore('face');
      req.onsuccess=()=>resolve(req.result);
      req.onerror=req.onblocked=()=>reject(Error());
    });
    try{
      return await new Promise((resolve,reject)=>{
        const tx=db.transaction('face',action==='read'?'readonly':'readwrite');
        const store=tx.objectStore('face');
        const request=action==='read'?store.get(0):action==='put'?store.put(value,0):store.clear();
        tx.oncomplete=()=>resolve(request.result);
        tx.onabort=tx.onerror=()=>reject(Error());
      });
    }finally{db.close();}
  }
  function prepare(bytes){
    return new Promise((resolve,reject)=>{
      const job=new Worker('typeface.js');
      const finish=v=>{
        clearTimeout(timer);job.terminate();
        if(v instanceof ArrayBuffer)resolve(v);else reject(Error());
      };
      const timer=setTimeout(()=>finish(),15000);
      job.onmessage=e=>finish(e.data);
      job.onerror=()=>finish();
      job.postMessage(bytes,[bytes]);
    });
  }
  function apply(next){
    const atEnd=active&&gap()<10;
    if(selected)document.fonts.delete(selected);
    selected=next;
    if(next)document.fonts.add(next);
    document.documentElement.classList.toggle('custom-face',!!next);
    measuredDraft=undefined;
    changeDraft();
    if(atEnd)requestAnimationFrame(()=>{if(active)timeline.scrollTop=timeline.scrollHeight;});
  }
  async function load(bytes,id,save){
    if(!(bytes instanceof ArrayBuffer) || !bytes.byteLength || bytes.byteLength>32*1024*1024)throw Error();
    const f=await new FontFace('Pocket YaHei',bytes).load();
    if(id!==revision)return;
    let saved=false;
    if(save)try{
      await storage('put',bytes);
      localStorage.setItem(key,'on');
      saved=true;
    }catch{/* Private browsing can restrict persistence. */}
    if(id!==revision)return;
    apply(f);
    if(save)toast(saved?t('已在本机使用所选字体','Local typeface applied'):
      t('当前页面已应用，浏览器未保存字体','Typeface applied for this visit only'));
  }
  const btn=$('#chooseFont'), picker=$('#fontPicker');
  btn.ariaLabel=t('界面字体','Typeface');
  btn.onclick=()=>{
    sheet(t('界面字体','Typeface'));
    $('#contents').append(el('p',t('可选择本机的微软雅黑（msyh.ttc）。字体只保存在这台设备。','Select a local copy of Microsoft YaHei (msyh.ttc). It stays on this device.')));
    option(t('导入字体','Import typeface'),'TTF · TTC',()=>picker.click()).id='importFont';
    option(t('恢复默认','Use default'),'Aa',async()=>{
      const id=++revision;
      try{
        localStorage.removeItem(key);
        await storage('remove');
      }catch{
        if(id===revision)toast(t('浏览器未能清除已存字体','Could not clear the stored font'));
      }
      if(id===revision)apply(null);
    }).id='restoreFont';
  };
  picker.onchange=async()=>{
    const f=picker.files?.[0];picker.value='';
    if(!f)return;
    const id=++revision;
    try{
      if(f.size>32*1024*1024||!f.size)throw Error();
      const bytes=await prepare(await f.arrayBuffer());
      if(id===revision)await load(bytes,id,true);
    }catch{
      if(id===revision)toast(t('请选择 32 MiB 内有效的 TTF 或 TTC 字体','Choose a valid TTF or TTC up to 32 MiB'));
    }
  };
  try{
    if(localStorage.getItem(key)==='on')storage('read').then(bytes=>load(bytes,0,false))
      .catch(()=>{if(revision===0)localStorage.removeItem(key);});
  }catch{/* Local storage is optional. */}
})();
