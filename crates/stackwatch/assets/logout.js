async function finishSignOut() {
    try {
        if ("serviceWorker" in navigator) {
            const registrations = await navigator.serviceWorker.getRegistrations();
            await Promise.allSettled(registrations.map((registration) => registration.unregister()));
        }
    } catch {
        // The response also asks the browser to clear storage.
    }

    try {
        window.localStorage.clear();
    } catch {
        // The response also asks the browser to clear storage.
    }

    try {
        const keys = await window.caches.keys();
        await Promise.allSettled(keys.map((key) => window.caches.delete(key)));
    } catch {
        // Cache Storage may be unavailable in a restricted browser context.
    }

    const continuation = document.getElementById("continue-sign-out");
    if (continuation) {
        window.location.replace(continuation.href);
    }
}

void finishSignOut();
