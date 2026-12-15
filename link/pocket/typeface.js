'use strict';
// Prepare one face from a local TrueType collection. Safari's FontFace
// support for a standalone sfnt is more consistent than for a TTC. All
// offsets in a TTC are relative to the beginning of the collection.
self.onmessage=({data})=>{
  try{
    const limit=32*1024*1024;
    if(!(data instanceof ArrayBuffer) || data.byteLength>limit || data.byteLength<64)throw Error();
    const dv=new DataView(data);
    const U32=i=>dv.getUint32(i);
    const collection=U32(0)===0x74746366;
    const offset=collection?U32(12):0;
    if(collection && (!U32(8)||offset<16))throw Error();
    if(![0x00010000,0x4f54544f].includes(U32(offset)))throw Error();
    const count=dv.getUint16(offset+4);
    if(!count||count>256)throw Error();
    const directory=12+count*16;
    let length=directory, head;
    const tags=new Set(), tables=[];
    for(let i=0;i<count;i++){
      const at=12+16*i, entry=offset+at;
      const tag=U32(entry), src=U32(entry+8), n=U32(entry+12);
      if(tags.has(tag)||src+n>dv.byteLength||length+n>limit)throw Error();
      tags.add(tag);
      if(tag===0x68656164){
        if(n<54||U32(src+12)!==0x5f0f3cf5)throw Error();
        head=length;
      }
      tables.push({at,src,n,dest:length});
      length+=(n+3)&~3;
    }
    if(!head||!tags.has(0x636d6170)||!tags.has(0x6e616d65))throw Error();
    if(!collection){
      self.postMessage(data,[data]);return;
    }
    const bytes=new Uint8Array(length),bits=new DataView(bytes.buffer);
    bytes.set(new Uint8Array(data,offset,directory));
    for(const {at,src,n,dest} of tables){
      bits.setUint32(at+8,dest);
      bytes.set(new Uint8Array(data,src,n),dest);
    }
    bits.setUint32(head+8,0);
    let sum=0;
    for(let i=0;i<length;i+=4)sum=(sum+bits.getUint32(i))>>>0;
    bits.setUint32(head+8,(0xb1b0afba-sum)>>>0);
    self.postMessage(bytes.buffer,[bytes.buffer]);
  }catch{self.postMessage(null);}
};
