// Network-only pass-through Service Worker for PWA installability.
// Never caches /api/*, /ws, or unhashed ESM/CSS modules so live bridge updates are always fresh.

self.addEventListener('install', () => {
  self.skipWaiting();
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

self.addEventListener('fetch', (event) => {
  const req = event.request;
  if (req.method !== 'GET') return;

  const url = new URL(req.url);
  if (url.origin !== self.location.origin) return;
  if (url.pathname === '/ws' || url.pathname.startsWith('/api/')) return;

  event.respondWith(fetch(req));
});
