"use strict";

const styles = /* OFFLINE_STYLES */ [];
const cacheName = "stackwatch-offline-v2-" + (styles[0] || "default");
const offlinePage = "/offline";

self.addEventListener("install", (event) => {
    event.waitUntil((async () => {
        const cache = await caches.open(cacheName);
        await cache.addAll([offlinePage, ...styles].map(
            (path) => new Request(path, { credentials: "omit" })
        ));
        await self.skipWaiting();
    })());
});

self.addEventListener("activate", (event) => {
    event.waitUntil((async () => {
        for (const key of await caches.keys()) {
            if (key.startsWith("stackwatch-offline-") && key !== cacheName) {
                await caches.delete(key);
            }
        }
        await self.clients.claim();
    })());
});

self.addEventListener("fetch", (event) => {
    const { request } = event;
    const url = new URL(request.url);
    if (request.method !== "GET" || url.origin !== self.location.origin) return;
    if (!url.search && styles.includes(url.pathname)) {
        event.respondWith((async () => (await caches.match(url.pathname, { cacheName })) || fetch(request))());
        return;
    }
    if (request.mode !== "navigate") return;
    event.respondWith((async () => {
        try {
            return await fetch(request);
        } catch {
            const page = await caches.match(offlinePage, { cacheName });
            return page || Response.error();
        }
    })());
});
