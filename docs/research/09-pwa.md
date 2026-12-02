# PWA, offline and push for StackWatch

Retrieved 2026-12-01. Task card STACKWATCH-P09-R09-pwa, feeding architecture (P09 step 3). Written by Chloe (`dio-mobile-developer`), an AI agent on the DIO team. Every fact links to the page we read. Where a claim is our judgment, it says so.

## >_ Summary

- **PWA, not native.** StackWatch is a signed-in, server-rendered reading and alerting app. A PWA covers install on both platforms, alerts and a calm offline state. We see no feature that needs a native wrapper.
- **Installable on both platforms with a small manifest and a service worker.** Chrome on Android does not need a service worker to install ([MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)). We still ship one, because push needs it.
- **The service worker is a thin shell.** It precaches static assets and one offline page. It never stores personal findings, and it never answers a signed-in page from cache.
- **Web push works without any third-party account.** We generate our own VAPID key pair. On iPhone, push only works after Add to Home Screen ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)).
- **Ship email first, push second.** Email reaches people who never install the app. Push is a fast, opt-in extra.
- **Biggest risk:** the sign-in redirect to an identity provider and back, inside an installed app, on both platforms. No source we read settles it. Test it first.

## >_ Installability

### Android (Chrome)

Chrome installability needs the following ([MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable), [web.dev](https://web.dev/articles/install-criteria)):

| Requirement | Detail |
| --- | --- |
| HTTPS | Required. The reverse proxy already provides it. |
| Manifest link | `<link rel="manifest">` on every page, because the app is multi-page. |
| `name` or `short_name` | At least one. |
| `icons` | Must include a 192px and a 512px icon. |
| `start_url` | Required. |
| `display` | `standalone`, `minimal-ui`, `fullscreen` or `window-controls-overlay`. |
| `prefer_related_applications` | Absent or `false`. |
| Engagement | The user has clicked the page and viewed it for 30 seconds ([web.dev](https://web.dev/articles/install-criteria)). |
| Service worker | Not part of the criteria ([MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)). |

Chrome shows its own install prompt, and we can offer a button through `beforeinstallprompt`, which iOS does not support. Use the button only as an enhancement.

### iPhone (Safari)

- **No install prompt.** The user opens the Share menu and taps Add to Home Screen ([web.dev](https://web.dev/learn/pwa/installation)). From iOS 16.4, Chrome, Edge, Firefox and Orion can also add to the Home Screen ([MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable)). We show a short how-to card on iOS instead of a button.
- **Only standalone display is supported.** `minimal-ui` falls back to a browser shortcut and `fullscreen` falls back to standalone ([web.dev](https://web.dev/learn/pwa/installation)).
- **Since iOS 26, every site added opens as a web app by default.** Users can switch "Open as Web App" off ([WebKit, 2025-06-09](https://webkit.org/blog/16993/news-from-wwdc25-web-technology-coming-in-safari-26-beta/)). Push still needs the manifest's `display` to be `standalone` or `fullscreen` ([WebKit, 2023-02-16](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/)).
- **Gaps in Safari's manifest support** ([MDN browser-compat-data](https://github.com/mdn/browser-compat-data/tree/main/manifests/webapp)):

| Member | Safari on iOS |
| --- | --- |
| `background_color`, `display_override` | Not supported. |
| `icons` | From 15.4, used only when there is no `apple-touch-icon` and the purpose is `any` or unset. |
| `id` | 16.4 and later. |
| `theme_color` | 15 and later. |

- **Add an `apple-touch-icon` link.** Without one, the icon is a screenshot taken at install time ([web.dev](https://web.dev/learn/pwa/installation)). The pages we read give no size, so confirm the size on a device.
- **Safari tabs lose script-writable storage after 7 days without use, but Home Screen apps do not.** That includes service worker registrations and caches ([WebKit](https://webkit.org/blog/10218/full-third-party-cookie-blocking-and-more/)). Another reason to keep nothing precious in them.

### Manifest we propose

Served as `/manifest.webmanifest`, linked from every page. A manifest cannot read CSS variables, so the colours below are copied from the design-system tokens. Keep them in one place in the repo.

```json
{
  "id": "/",
  "name": "StackWatch",
  "short_name": "StackWatch",
  "start_url": "/",
  "scope": "/",
  "display": "standalone",
  "theme_color": "#1e1e2e",
  "background_color": "#1e1e2e",
  "icons": [
    { "src": "/static/icons/icon-192.png", "sizes": "192x192", "type": "image/png", "purpose": "any" },
    { "src": "/static/icons/icon-512.png", "sizes": "512x512", "type": "image/png", "purpose": "any" },
    { "src": "/static/icons/maskable-512.png", "sizes": "512x512", "type": "image/png", "purpose": "maskable" }
  ]
}
```

- **`start_url`** should take the user straight into the app, and must sit inside `scope` ([web.dev](https://web.dev/articles/add-manifest)). `/` redirects signed-out users to sign-in and signed-in users to their stack. Add no query string, so no tracking creeps in.
- **`scope` and `id`:** `/` for both. `id` keeps the app identity stable if `start_url` ever changes ([web.dev](https://web.dev/articles/add-manifest)).
- **Colours.** `ink` is `#1e1e2e` in Mocha, `#eff1f5` in Latte and `#070b11` in the Dautel theme (`dautel.css`). We recommend Mocha, the default for software. `theme_color` is a single value, so for light and dark use two `<meta name="theme-color" media="(prefers-color-scheme: …)">` tags ([web.dev](https://web.dev/articles/add-manifest), [MDN](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/meta/name/theme-color)).
- **Icons.** Keep separate `any` and `maskable` files. A maskable icon is opaque, with the logo inside a centred circle of 40% radius. Using one file as `any maskable` adds padding and shrinks the mark ([web.dev](https://web.dev/articles/maskable-icon)). One web.dev page shows `any maskable`, but we follow the maskable article. Test with maskable.app.
- **Logo.** Per the brand rules, the DIO mark stays off customer work. The icon artwork is a UX design decision ([08](08-ux-and-design-system.md)); see open questions.

## >_ Service worker and caching

### Requirements

- **Secure context, same origin, own script file.** Service workers need HTTPS, and `localhost` counts as secure ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Service_Worker_API/Using_Service_Workers)).
- **Scope follows the script's path.** A script at `/js/sw.js` controls only `/js/` unless the response carries `Service-Worker-Allowed` ([W3C Service Workers](https://w3c.github.io/ServiceWorker/)). Serve it at **`/sw.js`** to get scope `/`.
- **Updates.** A new version installs when the script bytes differ. Chrome ignores caching headers for the script itself by default ([web.dev](https://web.dev/articles/service-worker-lifecycle)). Stamp the build hash into the file so each release changes it. Serve it with `Cache-Control: no-cache` anyway (our choice).
- **Avoid `skipWaiting()` unless we mean it.** The new worker can take over pages the old one loaded ([web.dev](https://web.dev/articles/service-worker-lifecycle)).

### What is safe to cache, and what is not

| Safe to cache | Never cache |
| --- | --- |
| Hash-named CSS, JS, fonts and icons under `/static/` | Any signed-in HTML page (stack, alerts, findings, settings) |
| One offline page, with no user data | htmx partial responses and any `POST`, `PUT` or `DELETE` |
| The manifest | Sign-in, callback and logout URLs, and anything on the identity provider's origin |
| | API responses, CISA KEV, OSV and endoflife.date data copies, and push subscription calls |

The rule is an allowlist, not a denylist. The worker handles only same-origin `GET` requests under `/static/`, plus navigations (below). Every other request falls through to the network untouched.

### Strategy per request type

Strategy names follow [Workbox](https://developer.chrome.com/docs/workbox/caching-strategies-overview).

| Request | Strategy |
| --- | --- |
| `/static/*` (hash-named) | Cache first, falling back to network. Precache at install, so the offline page renders styled. |
| Navigations (page loads) | Network only. If the network fails, return the cached offline page. Never fall back to a cached copy of a real page. |
| Everything else | No `respondWith`. The browser handles it. |

Server side, signed-in responses send `Cache-Control: no-store` ([bfcache guide](https://web.dev/articles/bfcache)), so the HTTP cache keeps no copy either. Static files send long `max-age` with `immutable`. The `no-store` header can keep a page out of the back/forward cache. That suits us: after sign-out, Back must not reveal a personal page. For pages restored from it anyway, check `pageshow` with `event.persisted` and reload ([web.dev](https://web.dev/articles/bfcache)).

### The htmx history cache is a leak

htmx saves page snapshots to `localStorage` for history navigation. `hx-history="false"` keeps a page out of it, and `htmx.config.historyCacheSize = 0` stores no HTML at all ([htmx docs](https://htmx.org/docs/), [events](https://htmx.org/events/)). We recommend both for signed-in pages. This is the likeliest place for personal findings to land on a shared device.

### Clearing on logout

1. **Server.** The logout response carries `Clear-Site-Data: "cache", "storage"`. `"cache"` clears the browser cache, and `"storage"` removes `localStorage`, IndexedDB and service worker registrations ([MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Clear-Site-Data)). Support is Chrome 61, Firefox 63 and Safari 17 and later ([browser-compat-data](https://github.com/mdn/browser-compat-data/blob/main/http/headers/Clear-Site-Data.json)).
2. **Do not send `"cookies"`.** It clears every cookie on the registered domain, subdomains included ([MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Clear-Site-Data)). Clear our own session cookie in the normal way.
3. **Skip `"executionContexts"`.** Chrome never shipped it, and Safari removed it in 18.3 ([browser-compat-data](https://github.com/mdn/browser-compat-data/blob/main/http/headers/Clear-Site-Data.json)).
4. **Client belt and braces.** A small same-origin script on the logout page deletes every cache with `caches.keys()` and `caches.delete()`, calls `pushSubscription.unsubscribe()`, and clears `localStorage`. The server also deletes that device's subscription row, because the next person on a shared phone must not get the last person's alerts.
5. **Why this is a backstop.** The cache holds no personal data to begin with. Test that the header is honoured on the logout response in each browser (checklist below). Whether it can ride on the redirect to the identity provider's end-session URL is an open question.

### Scope and CSP

- Registration is a same-origin file, for example `/static/pwa.js`, loaded with `<script src defer>`. No inline script. `script-src 'self'` allows it.
- The worker script is governed by `worker-src`, which falls back to `child-src`, then `script-src`, then `default-src` ([MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Security-Policy/worker-src)). Set `worker-src 'self'` explicitly.
- A CSP header on the worker script's own response is enforced for the worker ([W3C Service Workers §6.2](https://w3c.github.io/ServiceWorker/)). Send the same strict policy on `/sw.js`.
- `/sw.js` can be an Askama template that writes in the precache list and the build hash. It is still a script file, not an inline script.
- htmx with a strict CSP: set `allowEval` and `allowScriptTags` to `false`, and no inline script is needed ([htmx docs](https://htmx.org/docs/)).

## >_ Web push

### How it fits together

1. We generate a **VAPID key pair once**, an ECDSA P-256 key ([RFC 8292](https://www.rfc-editor.org/rfc/rfc8292.html)). The private key goes in our secret store. The public key is served to the page. No third-party account is involved, and Apple says no developer programme membership is needed ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)).
2. In a user-gesture handler, the page calls `Notification.requestPermission()`, then `pushManager.subscribe({ userVisibleOnly: true, applicationServerKey })`. Chrome and Edge reject without `userVisibleOnly: true` ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/PushManager/subscribe)).
3. The browser returns an endpoint plus `p256dh` and `auth` keys. The server stores them against the user. The endpoint is a capability URL: whoever knows it can send to that device, so keep it secret ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Push_API)).
4. When an alert fires, the server encrypts and POSTs to the endpoint with `TTL`, `Urgency`, an optional `Topic` and the VAPID `Authorization` header ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers), [web.dev](https://web.dev/articles/push-notifications-web-push-protocol)).
5. A `push` event wakes the worker, which must call `showNotification()` ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Push_API)).

### Encryption and limits

- The payload uses `aes128gcm` with ECDH on P-256 and the subscription's 16-byte `auth` secret ([RFC 8291](https://www.rfc-editor.org/rfc/rfc8291.html)). The push service cannot read it. The crates below do this for us.
- Plaintext is at most 3993 bytes ([RFC 8291](https://www.rfc-editor.org/rfc/rfc8291.html)). Apple answers `PayloadTooLarge` over 4 KB.
- Delete the subscription on `404` or `410` ([web.dev](https://web.dev/articles/push-notifications-web-push-protocol)).
- The VAPID token expires within 24 hours, and Apple asks that we not refresh it more than hourly ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)).
- **Keep payloads minimal (our rule).** A title such as "Actively exploited: product name", a short line and a link. No full stack list. The worker does not fetch private data to fill the notification. Details sit behind sign-in.
- **Guard the subscribe endpoint (our rule).** Protect it against CSRF, as [MDN](https://developer.mozilla.org/en-US/docs/Web/API/Push_API) warns. Allow only `https` endpoints on public hosts, because the server will POST to whatever URL a client submits (SSRF). We have not checked which push hosts to allowlist. Apple documents `*.push.apple.com` only.

### Browser support

| Platform | Support |
| --- | --- |
| Chrome on Android | Push API works in the browser, installed or not ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Push_API) lists it as widely available). |
| Safari on iPhone and iPad | iOS 16.4 and later, **only for web apps added to the Home Screen** ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers), [WebKit](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/)). |
| Safari on Mac | Safari 16 on macOS 13 and later ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)). |

- **iOS rules.** Push needs `standalone` display, and the permission request must follow a tap ([WebKit](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/)). Safari has no invisible push, and a push that shows nothing gets the permission revoked ([Apple](https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers)).
- **Declarative Web Push** (iOS 18.4) lets the browser show a JSON push without running our worker. If it fails, the message itself is the fallback ([WebKit, 2025-03-27](https://webkit.org/blog/16535/meet-declarative-web-push/)). The article names Apple platforms only. Treat it as a later option, not a design basis.

### Permission UX rules

- Ask only after a tap, never on page load. MDN says browsers are moving to refuse prompts without a gesture ([MDN](https://developer.mozilla.org/en-US/docs/Web/API/Notifications_API/Using_the_Notifications_API)).
- Ask when the benefit is plain, with a pre-prompt of our own first, so a "no" costs nothing. A browser "block" cannot be reversed by the site ([web.dev](https://web.dev/articles/push-notifications-permissions-ux)).
- Put the switch in settings, for example "Alert me on this device", with an off control and a note on how to undo a block.
- On iPhone outside the installed app, show the install how-to first. Detect the installed state with the `display-mode: standalone` media query ([MDN](https://developer.mozilla.org/en-US/docs/Web/CSS/@media/display-mode)). Test whether `navigator.standalone` is also needed.

### Rust crates

Checked on crates.io and GitHub on 2026-12-01.

| Crate | Version | Notes |
| --- | --- | --- |
| [`web-push`](https://crates.io/crates/web-push) ([repo](https://github.com/pimeys/rust-web-push)) | 0.11.0, released 2025-02-22 | Apache-2.0, 1.36M downloads. Batteries included, with VAPID signing and `aes128gcm`. Needs OpenSSL through `ece`'s default backend ([README](https://github.com/pimeys/rust-web-push)). HTTP client is `isahc` by default, or `hyper` 0.14. Repo had commits in January 2026, after the last release. |
| [`web-push-native`](https://crates.io/crates/web-push-native) ([repo](https://github.com/leotaku/web-push-native)) | 0.5.0, released 2026-07-26 | MIT or Apache-2.0. RustCrypto (`p256`, `aes-gcm`), no OpenSSL. Builds the HTTP request ([docs](https://docs.rs/web-push-native/0.5.0/web_push_native/)). We send it with our own HTTP client. Repo active on 2026-11-27. |
| [`ece`](https://crates.io/crates/ece) | 2.4.2, 2026-09-15 | MPL-2.0, Mozilla. RFC 8188 only. A building block, and the OpenSSL source for `web-push`. |
| [`vapid`](https://crates.io/crates/vapid) | 0.6.0, 2022-12-06 | Header generator only. Stale. Skip. |

**Recommendation: `web-push-native`.** The repo pins `x86_64-unknown-linux-musl` in `rust-toolchain.toml`, and a pure-Rust crypto stack avoids linking OpenSSL there. It also lets us reuse the app's existing HTTP client. The cost is a younger crate with fewer users, so QA should send to real Chrome, Firefox and Safari endpoints before we trust it. Run `cargo deny` or `cargo audit` on whichever we pick. Fall back to `web-push` with the `openssl` crate's `vendored` feature if interop problems appear.

### Push versus email

| | Web push | Email |
| --- | --- | --- |
| Third-party account | None. Browser vendors run the push services. | An SMTP relay account, or our own mail server. |
| Reach | Needs permission per device. iPhone needs an installed app. | Anyone with an address, but only after the address is verified inside StackWatch. The sign-in providers' email is not trusted ([04-identity-setup](04-identity-setup.md)). |
| Speed | Seconds. | Seconds to minutes. |
| Reliability | Subscriptions expire, and users block or clear them. | Mature, and can be digested. |
| Content | Short, so no detail. | Room for a short summary and a sign-in link. |
| Compliance work | Permission UX and subscription upkeep. | SPF or DKIM, TLS and reverse DNS for all senders. A spam rate under 0.3% ([Google](https://support.google.com/a/answer/81126)). |

- **Email needs its own verification step.** StackWatch does not use the email from sign-in, so each alert address is confirmed in the app with a one-time link before any alert goes to it.
- **Does StackWatch need both? Yes, in order.** A security alert needs a durable channel, and push can silently stop working. Email goes first. Push follows as an opt-in. In-app status needs neither.
- **Email without a third-party provider:** [`lettre`](https://crates.io/crates/lettre) (0.11.24, MIT) sends over SMTP. The catch is deliverability. Self-sent mail needs the DNS records above, and a free provider needs an account and credential. Avoiding extra third-party accounts is therefore easier for push than for email.

## >_ Offline experience

- **Offline page.** Precached at install and styled with the cached theme. It says plainly: "You're offline. StackWatch needs a connection to show your alerts." It names no user and shows no findings. A Retry button reloads the page. Copy and layout come from UX design ([08](08-ux-and-design-system.md)).
- **Signed-in pages offline.** Show the offline page. We do not serve a stale personal view. In a security tool, "no data" is safer than "old data that looks current".
- **htmx requests that fail.** Listen for `htmx:sendError` ([htmx](https://htmx.org/events/)) and show a short in-page banner, "No connection. Your change was not saved." Do not queue writes in v1. A queued "acknowledge" or "change my stack" could replay later against changed data.
- **Not in v1:** background sync, offline editing, cached reports ([MDN](https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Offline_and_background_operation) describes them). Revisit only if users ask.

## >_ When a native wrapper is needed

Probably never for StackWatch.

- **What a wrapper buys.** [Capacitor](https://capacitorjs.com/docs) adds native plugins and store distribution. A [Trusted Web Activity](https://developer.chrome.com/docs/android/trusted-web-activity) puts a PWA in a Play Store listing, with Chrome rendering it.
- **What we need is already in the browser:** install, sign-in, push and a light offline state.
- **Apple review.** [Guideline 4.2](https://developer.apple.com/app-store/review/guidelines/) says apps should offer more than a repackaged website. A wrapper around our server-rendered pages risks rejection.
- **Cost.** A wrapper means store accounts, signing, review cycles and a second release path. Store submissions are a separate approval step.
- **Revisit if** any of these arrive: iPhone users who will not install to the Home Screen and need push, a customer who requires store listing, or a device feature the web lacks. Even then, a TWA for Android is lighter than Capacitor, and iOS needs a real native feature to clear 4.2.

## >_ Test checklist for QA

Test on real devices, one current and one oldest-supported of each. We have not fixed the iOS and Android floor (see open questions). Run on a production-like HTTPS host, with the strict CSP on.

**Install, Android Chrome**
- [ ] Open the site, tap around for 30 seconds, and see the install option. Install it.
- [ ] Icon is not cropped badly (maskable) and the name fits. Splash and status bar match the theme.
- [ ] Opens standalone, with no browser bar.
- [ ] Open a Settings page, a `target="_blank"` link and an external link. Note which stay in the app.

**Install, iPhone Safari**
- [ ] No install prompt appears, and our how-to card shows.
- [ ] Share, Add to Home Screen, and the icon is ours, not a screenshot.
- [ ] Launches standalone. Repeat once from another iOS browser on iOS 16.4 or later.
- [ ] iOS 26: add the site, then switch "Open as Web App" off. Confirm the app behaves sensibly as a bookmark.

**Sign-in (highest risk)**
- [ ] Sign in with Google, GitHub and Microsoft Entra ID from the installed app on both platforms. We must land back inside the app, signed in, and stay signed in after a restart. After sign-out, Back shows no personal page.

**Caching and logout**
- [ ] In DevTools, Cache Storage holds only `/static/*` files and the offline page. No HTML of signed-in pages, no API data.
- [ ] After logout: no service worker registration, no caches, empty `localStorage` (htmx snapshots included). Test the `Clear-Site-Data` header on the logout response, wherever the architecture puts it, in Chrome, Firefox and Safari.
- [ ] A second user on the same device sees nothing of the first. The first user's push subscription is gone, server-side too.

**Offline**
- [ ] Airplane mode: a page load shows the offline page. An htmx action shows the banner, and nothing is saved. Reconnecting recovers. Repeat on a throttled network.

**Push**
- [ ] No permission prompt on load. It appears only after tapping our button, after our own explanation.
- [ ] iPhone Safari tab: no push option, only the install how-to. Installed app: prompt appears, alert arrives with the app closed, and tapping opens the right page.
- [ ] Android Chrome: same, installed and in a tab. Check the lock screen shows no stack details.
- [ ] Deny, and the settings screen explains how to re-enable. Unsubscribing stops pushes.
- [ ] Ship a new build: the worker updates and old caches vanish.
- [ ] Payload shows no stack details. A long title is truncated sensibly.


## >_ Decisions for Erich

1. **Alert channels.** Options: (a) email only, (b) push only, (c) email first, push as opt-in. **Recommend (c).** Email is the durable channel, and push adds speed without any third-party account.
2. **Email sending.** Options: (a) our own SMTP with SPF, DKIM and DMARC, (b) a free transactional provider. **Recommend (b) for v1**, as deliverability is the hard part, with sending isolated behind one interface. This adds one third-party account and credential, where we would rather add none if we can avoid it. Your call, since it involves a vendor and data going to it.
3. **Native app.** Options: (a) none, (b) later Android TWA. **Recommend (a).** Revisit only on the triggers above.
4. **Theme for the installed app.** Options: (a) Mocha ink `#1e1e2e`, (b) Dautel ink `#070b11`. **Recommend (a)**, as StackWatch is software and the README already uses Mocha.

## >_ Open questions

- **Sign-in inside the installed app.** Does the redirect through the identity provider stay in the app on iOS and Android? No source settled it. QA tests it first ([10](10-testing-and-ci.md)), and the answer may change `scope` or the sign-in flow.
- **Support floor.** The lowest iOS and Android versions we promise. This sets the device list.
- **`apple-touch-icon` size and artwork.** UX design to supply the icon set ([08](08-ux-and-design-system.md)) (any, maskable and Apple). No size is given in the Apple pages we read.
- **Push host allowlist.** Which endpoint hosts the SSRF guard permits. Needs a look at real subscriptions from each browser.
- **Logout shape (for the architect).** [06](06-security-and-privacy.md) now matches this doc: a `200` page with `Clear-Site-Data: "cache", "storage"` and an explicitly expired session cookie, then on to the identity provider's end-session URL. Only [03](03-rust-web-stack.md) still proposes a `303` straight to that URL. We could not confirm that a browser honours `Clear-Site-Data` on a redirect, so if the `303` stays, the client-side purge on the page that follows becomes the main path and the header the backstop. The architect decides.
- **Crate choice.** `web-push-native` is our pick, but the interop test with real endpoints is still to do.
