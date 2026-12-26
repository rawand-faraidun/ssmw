---
name: ssmw-desktop
description: Rules and facts for SSMW's desktop app (Tauri 2, apps/desktop) — the server inside the app, its secret and port, native commands and permissions, the platform module in the UI, keychain, menus, files, updates, installers and signing. Use when working in apps/desktop, on the platform module, on anything that differs between the web and the desktop product, or on desktop builds and releases.
---

# SSMW desktop app

> **Draft from 2026-12-26, written from Tauri's documentation (2.13.1) before anything was built.** Lines marked **[try]**
> are assumptions. The spike has to confirm or correct them; then remove the marks and this note.

## Shape

- `apps/desktop` is a Tauri 2 program that starts `ssmw-host` on `127.0.0.1` in its own process and shows that address
  in the system's web view. The screens are `apps/ui`, the same build as in the web product.
- Calls go over the WebSocket, as in the web product. **Never add a Tauri command for something the server can do.**
  Commands exist for: save and open dialogs, writing a chosen file, menu state, notifications, opening a link outside,
  closing.
- `apps/desktop` depends on `ssmw-host`, never on `apps/web`. It is a workspace member but not a default member.
- No Node and no npm: `cargo tauri`, not `npm run tauri`. Most guides and skills start with npm; ignore that part.

## Differences between the products

All of them are in `apps/ui/src/platform.rs`. A screen never asks which product it runs in: it calls
`platform::save(…)`, `platform::open_link(…)`, `platform::notify(…)`. If a screen needs something new, extend the
module for both products in the same change.

## The local server

1. Listen on `127.0.0.1`, never on `0.0.0.0` or `localhost`.
2. Make a random secret at each start. The window's first address carries it once; the server answers with an `HttpOnly`,
   `SameSite=Strict` cookie and forgets the secret. Every request and the WebSocket need the cookie.
3. Keep the `Host` and `Origin` checks and the content security policy of the web product.
4. Keep the port between starts. Drafts, theme and language are in `localStorage`, which belongs to an address with its
   port. Port taken: choose another one and bring the drafts along.
5. Don't use `tauri-plugin-localhost`. It serves files without protection; its own page warns about that.
6. Never log the secret or put it into a crash report. Never show a foreign page in the window or in a frame: on Linux
   and Android Tauri can't tell a frame's requests from the window's.

## Native commands for a page from an address

- To Tauri, a page from `http://127.0.0.1:<port>` is a **remote** page **[try]**. It gets commands only through a capability
  with `remote.urls`. The port is known at run time, so make the capability in code: `CapabilityBuilder::new(…)
  .remote(url).local(false).window("main").permission(…)` (feature `dynamic-acl`, on by default) **[try]**.
- Tauri must be 2.10.3 or newer (CVE-2026-42184: remote pages taken for local ones).
- Allow single permissions, not a plugin's `default` set. Own commands need their permission too.
- If commands can't be given to this page, the way out is a small HTTP route in the app itself, behind the same cookie.

## Window and files

| Need | Tauri |
|---|---|
| Downloads | `on_download` on the window's builder: `Requested { url, destination }` can set the target, `Finished { url, path, success }`. Whether `blob:` arrives there on macOS: **[try]** |
| Links to the outside | `on_navigation(&Url) -> bool` and `on_new_window`: refuse, then open with the `opener` plugin |
| Closing with unsaved work | `WindowEvent::CloseRequested { api, .. }`: stop it, ask the page, then close. Also `RunEvent::ExitRequested` for Cmd+Q **[try]** |
| One instance | Plugin `single-instance`; it must be the first plugin. The second start's arguments arrive in its callback |
| Files from the file manager | `bundle.fileAssociations` (`ext` is required). macOS: `RunEvent::Opened { urls }` **[try]**; Windows and Linux: program arguments, and the single-instance callback if it already runs **[try]** |
| Size and place | Plugin `window-state` |
| Dialogs, notifications | Plugins `dialog`, `notification` |
| Menu | Built from SSMW's own list of actions (`menubar.rs`); macOS needs the Edit menu for copy and paste to work **[try]** |

## Keys and sign-in

- Vault key: macOS Keychain, Windows Credential Manager, Linux Secret Service (`keyring-core` and its stores). No store:
  the key file, and a note in Settings.
- SSPI, LocalDB and named pipes are compiled in only for the desktop. `apps/web` must keep refusing them: they would
  sign everybody in as the server's own account. A test in the web product guards this.

## Configuration

- `build.frontendDist` may be an address; then the app has no bundled files of its own. `devUrl` isn't needed. **[try]** which
  of the two our window needs, since it opens an address made at run time.
- `bundle.active` is off by default. The identifier `com.tauri.dev` is refused: use our own and never change it (data and
  keychain entries belong to it).
- Pin `tauri` and `tauri-cli` like every other tool. The updater plugin needs Rust 1.94 or newer (we have 1.99).

## Building

| System | Needs |
|---|---|
| macOS | A Mac with Rust and the Xcode command line tools. Universal: both `apple-darwin` targets |
| Windows | Its own runner. Building it elsewhere means signing it with a command of your own |
| Linux | `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`. Works in a container |

`cargo install tauri-cli --version <pinned> --locked`, then `cargo tauri build --bundles …`.

## Signing and updates

- **Update key**: `cargo tauri signer generate`. The owner makes and keeps it. **Lost key = installed apps can never update
  again.** Public part: the text itself in `plugins.updater.pubkey`, not a path. Private part: only in the release job,
  as `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; `.env` files aren't read. It has nothing to do
  with the certificates below.
- `bundle.createUpdaterArtifacts` must be on. The update address must be `https`.
- **macOS**: `APPLE_SIGNING_IDENTITY`, `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`; notarization with `APPLE_API_ISSUER`,
  `APPLE_API_KEY`, `APPLE_API_KEY_PATH`, or with `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`. Free accounts can't
  notarize. Identity `-` signs without a certificate: enough to run on Apple silicon, not to avoid the warning.
- **Windows**: a certificate, even an EV one, no longer removes the SmartScreen warning at once: the file has to earn its
  reputation first.
- Ask for as few macOS entitlements as possible: outgoing connections and what the web view needs, nothing copied from a
  guide.

## Testing

| What | How |
|---|---|
| Screens | Playwright in Chromium **and** WebKit, against the web product |
| The local server | Rust tests: no cookie, wrong cookie, other origin, other host, secret used twice |
| The real app | `tauri-driver` on Windows and Linux (Linux in a container with a virtual display). macOS: WebdriverIO's service with an embedded server, which needs Node, or the written checklist |

## Documentation

`v2.tauri.app`: `/security/capabilities`, `/reference/config`, `/reference/cli`, `/plugin/updater`, `/plugin/single-instance`,
`/plugin/window-state`, `/distribute/sign/macos`, `/distribute/sign/windows`, `/develop/tests/webdriver`,
`/start/prerequisites`. Method names: `docs.rs/tauri` (built for Linux, so things that exist only on macOS are missing).
Read the page before you use a feature: guides on the web mix up Tauri 1 and 2.
