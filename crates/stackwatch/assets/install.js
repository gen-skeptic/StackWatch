"use strict";

const themeKey = "stackwatch-theme";
const picker = document.getElementById("stackwatch-theme");
if (picker) {
    const parent = picker.closest("[hidden]");
    try {
        const saved = localStorage.getItem(themeKey);
        if (saved === "mocha" || saved === "latte") {
            picker.value = saved;
            document.documentElement.dataset.theme = saved;
        }
        picker.addEventListener("change", () => {
            if (picker.value === "mocha" || picker.value === "latte") {
                document.documentElement.dataset.theme = picker.value;
                localStorage.setItem(themeKey, picker.value);
            } else {
                delete document.documentElement.dataset.theme;
                localStorage.removeItem(themeKey);
            }
        });
        if (parent) parent.hidden = false;
    } catch {
        // Device colors are still available when local storage is disabled.
    }
}

if ("serviceWorker" in navigator && window.isSecureContext) {
    navigator.serviceWorker.register("/sw.js").catch(() => {});
}
