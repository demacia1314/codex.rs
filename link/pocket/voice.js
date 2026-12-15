'use strict';
// Input is untrusted until validated. The main page decodes and resamples
// with Web Audio. Keep PCM metering and WAV encoding outside the UI thread.
const rate = 16000;
const limit = 90 * rate;
function encode(data) {
  if (!(data instanceof Float32Array) || data.length < rate/5 || data.length > limit) return null;
  const wav = new ArrayBuffer(44 + data.length * 2);
  const out = new DataView(wav);
  function tag(at, text) {
    for (let i=0;i<text.length;i++) out.setUint8(at+i,text.charCodeAt(i));
  }
  tag(0,'RIFF'); out.setUint32(4,wav.byteLength-8,true);tag(8,'WAVEfmt ');
  out.setUint32(16,16,true);out.setUint16(20,1,true);out.setUint16(22,1,true);
  out.setUint32(24,rate,true);out.setUint32(28,rate*2,true);
  out.setUint16(32,2,true);out.setUint16(34,16,true);
  tag(36,'data');out.setUint32(40,data.length*2,true);

  // Same 20 ms windows, click rejection, gain ceiling and soft knee as
  // VoiceGain on Android. Silence stays silent. Never boost a single click.
  const peaks=[];
  let peak=0;
  for(let i=0;i<data.length;i++){
    if(!Number.isFinite(data[i]))return null;
    const v=Math.max(-32768,Math.min(32767,Math.round(data[i]*32768)));
    out.setInt16(44+i*2,v,true);
    peak=Math.max(peak,Math.abs(v));
    if((i+1)%320===0 || i+1===data.length){
      if(peak>=8)peaks.push(peak);
      peak=0;
    }
  }
  if(!peaks.length)return null;
  peaks.sort((a,b)=>a-b);
  const count=peaks.length;
  peak=peaks[count-1];
  if(count>=10){
    const typical=peaks[count-1-Math.max(1,Math.floor(count/20))];
    if(typical>=16 && peak>5*typical)peak=typical;
  }
  if(peak<26000){
    const target=Math.min(peak*512,26000);
    for(let i=44;i<wav.byteLength;i+=2){
      let v=Math.trunc(out.getInt16(i,true)*target/peak);
      if(Math.abs(v)>26000)v=Math.sign(v)*(32000-Math.trunc(36000000/(Math.abs(v)-20000)));
      out.setInt16(i,v,true);
    }
  }
  return wav;
}
function monoWav(raw){
  if(raw.byteLength<44 || raw.byteLength>44+limit*2 || raw.byteLength%2)return null;
  const view=new DataView(raw);
  if(view.getUint32(0)!==0x52494646 || view.getUint32(4,true)!==raw.byteLength-8 ||
     view.getUint32(8)!==0x57415645 || view.getUint32(12)!==0x666d7420 ||
     view.getUint32(16,true)!==16 || view.getUint16(20,true)!==1 ||
     view.getUint16(22,true)!==1 || view.getUint32(24,true)!==rate ||
     view.getUint32(28,true)!==rate*2 || view.getUint16(32,true)!==2 ||
     view.getUint16(34,true)!==16 || view.getUint32(36)!==0x64617461 ||
     view.getUint32(40,true)!==raw.byteLength-44)return null;
  const samples=new Float32Array((raw.byteLength-44)/2);
  for(let i=0;i<samples.length;i++)samples[i]=view.getInt16(44+i*2,true)/32768;
  return samples;
}
self.onmessage=e=>{
  const wav=encode(e.data instanceof ArrayBuffer?monoWav(e.data):e.data);
  self.postMessage(wav,wav?[wav]:[]);
};
