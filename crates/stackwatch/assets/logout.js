async function finishSignOut() {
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
