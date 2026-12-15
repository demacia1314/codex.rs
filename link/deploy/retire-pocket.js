// Serve at the exact OLD service-worker URL. Redirecting the worker script
// itself strands cache-first installations. No cookies or app data are moved.
'use strict';
const scope = new URL(self.registration.scope);
const prefix = 'pocket:' + scope.pathname + ':';
self.addEventListener('install',event=>event.waitUntil(self.skipWaiting()));
self.addEventListener('activate',event=>event.waitUntil((async()=>{
  await self.clients.claim();
  const keys = await caches.keys();
  await Promise.all(keys.filter(k=>k.startsWith(prefix)).map(k=>caches.delete(k)));
  await self.registration.unregister();
})()));
