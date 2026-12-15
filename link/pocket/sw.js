// Only the public shell may enter Cache Storage. API responses never do.
const root = new URL('./', self.location.href);
const prefix = 'pocket:' + root.pathname + ':';
const version = prefix + '0.9.1-10';
const files = ['./', 'app.js', 'home.js', 'app.css', 'voice.js', 'typeface.js', 'font.js', 'pixels.svg', 'theme.js', 'manifest.webmanifest', 'icon.png', 'touch.png']
  .map(path => new URL(path, root).href);
self.addEventListener('install', e => e.waitUntil(
  caches.open(version).then(c => c.addAll(files.map(url=>new Request(url,{cache:'reload'}))))
    .then(()=>self.skipWaiting())));
self.addEventListener('activate', e => e.waitUntil((async()=>{
  await self.clients.claim();
  const keys=await caches.keys();
  await Promise.all(keys.filter(k=>k.startsWith(prefix) && k!==version).map(k=>caches.delete(k)));
})()));
self.addEventListener('message',e=>{
  if(e.data?.checkBuild && prefix+e.data.checkBuild!==version)
    e.source?.postMessage({newBuild:version.slice(prefix.length)});
});
const api=new URL('../api',root).href;
self.addEventListener('fetch', e => {
  // The final visit from an older shell may outlive its original worker.
  // Forward the original body once, without reading or saving its contents.
  const r=e.request;
  if(root.protocol==='https:' && r.method==='POST' && r.url===api &&
     r.credentials==='omit' && r.headers.has('Authorization') && !r.headers.has('X-Codex-Pocket')){
    const headers=new Headers(r.headers);
    headers.set('X-Codex-Pocket','upgrade');
    e.respondWith(fetch(new Request(r,{headers,credentials:'same-origin',redirect:'error',cache:'no-store'})));
    return;
  }
  if (e.request.method === 'GET' && files.includes(e.request.url))
    e.respondWith(caches.open(version).then(c => c.match(e.request)).then(r => r || fetch(e.request)));
});
