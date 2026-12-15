'use strict';
// Keep the single local typeface chosen by an older installation. New
// installations need neither a font database nor an import worker.
(async()=>{
  const key='pocket-face:'+location.pathname;
  let bytes;
  try{
    if(localStorage.getItem(key)!=='on')return;
    const db=await new Promise((resolve,reject)=>{
      const req=indexedDB.open(key,1);
      req.onupgradeneeded=()=>req.transaction.abort();
      req.onsuccess=()=>resolve(req.result);
      req.onerror=()=>reject(Error());
    });
    try{
      bytes=await new Promise((resolve,reject)=>{
        const tx=db.transaction('face','readonly');
        const read=tx.objectStore('face').get(0);
        tx.oncomplete=()=>resolve(read.result);
        tx.onabort=tx.onerror=()=>reject(Error());
      });
    }finally{db.close();}
  }catch{return;} // Temporary storage failures must not erase a preference.
  let face;
  try{
    if(!(bytes instanceof ArrayBuffer) || !bytes.byteLength || bytes.byteLength>32*1024*1024)throw Error();
    face=await new FontFace('Pocket YaHei',bytes).load();
  }catch{
    try{localStorage.removeItem(key);}catch{}
    return;
  }
  const atEnd=active&&gap()<10;
  document.fonts.add(face);
  document.documentElement.classList.add('custom-face');
  measuredDraft=undefined;
  changeDraft();
  if(atEnd)requestAnimationFrame(()=>{if(active)timeline.scrollTop=timeline.scrollHeight;});
})();
