---
name: ssmw-desktop
description: Rules and facts for SSMW's desktop app (Tauri 2, apps/desktop) — the server inside the app, its secret and port, native commands and permissions, the platform module in the UI, keychain, menus, files, updates, installers and signing. Use when working in apps/desktop, on the platform module, on anything that differs between the web and the desktop product, or on desktop builds and releases.
---

# SSMW desktop app

What is written here was tried on macOS (WKWebView) and Linux (WebKitGTK), except lines marked **[try]**. Windows
(WebView2) has only been compiled so far. Results: `docs/adr/0011-desktop-app.md`.

## Shape

- `apps/desktop` is a Tauri 2 program that starts `ssmw-host` on `127.0.0.1` in its own process and shows that address
  in the system's web view. The screens are `apps/ui`, the same build as in the web product.
- Calls go over the WebSocket, as in the web product. **Never add a Tauri command for something the server can do.**
- `apps/desktop` depends on `ssmw-host`, never on `apps/web`. It is a workspace member but not a default member.
- No Node and no npm. Most guides start with npm; ignore that part.

| File | What |
|---|---|
| `src/window.rs` | The window, the permission for the page's commands, links to the outside, size and place |
| `src/commands.rs` | What the page may ask for. A new one also goes into `build.rs` (`COMMANDS`) and `main.rs` |
| `src/page.js` | `window.ssmwApp`, put into the page before it runs |
| `src/files.rs`, `dialogs.rs` | Files the user chose, by number |
| `src/kept.rs` | What the page stored, in `page.json` |
| `src/menu.rs` | The menu bar of macOS, from the lists the page sends |
| `src/closing.rs`, `vault_key.rs`, `log_file.rs` | Closing, keychain, log |
| `src/smoke.rs`, `smoke_keys.rs`, `tests/*.js` | The smoke test (feature `smoke`, never in a release) |

## Differences between the products

All of them are in `apps/ui/src/platform.rs` and `features/shell/shortcuts.rs`. A screen never asks which product it runs in: it calls
`platform::save(…)`, `platform::open_link(…)`, `platform::notify(…)`. If a screen needs something new, extend the
module for both products in the same change. Texts must be true in both: don't write "in this browser".

## The local server

1. Listen on `127.0.0.1`, never on `0.0.0.0` or `localhost`. The port is a free one, another at each start.
2. A secret at each start (`crates/ssmw-adapter-http/src/door.rs`): the window's first address carries a ticket that
   works once and buys an `HttpOnly`, `SameSite=Strict` cookie. Every request and the WebSocket need the cookie, the
   right `Host`, and the socket the right `Origin`.
3. The web view is `incognito`: it forgets everything. What the page keeps goes through `platform::keep`, which also
   tells the app.
4. The content security policy is the web product's, plus `ipc:` in the app only.
5. Don't use `tauri-plugin-localhost`: it serves files without protection.
6. Never log the secret. Never show a foreign page in the window or in a frame: on Linux Tauri can't tell a frame's
   requests from the window's.

## Traps

- To Tauri, our page is a **remote** page. Its commands are allowed at run time with a capability for this window and
  address (`dynamic-acl`). Allow single permissions, never a plugin's `default` set.
- **Downloads of the web view go out without the cookie on macOS.** `on_download` refuses all of them; the page fetches and
  the app writes (`page.js`, `download`).
- **Tauri's notification plugin breaks the page**: its script asks for permissions the page doesn't have. `notify-rust` is
  used directly.
- **A key in the menu bar of macOS never reaches the page, unless it has ⌘.** So only keys with ⌘ are shown there
  (`shortcuts::accelerator`). With ⌘ the page gets it first and the menu what is left.
- **macOS's own Quit ends the app without asking.** Ours is an ordinary entry that asks (`closing::request`).
- Without Cut, Copy and Paste in the menu bar they don't work in the page.
- Shift+Tab has another name on Linux: look at `ev.code()`.
- `xvfb-run` hangs as the first process of a container: end the command with `; exit $?`.
- The dmg script tells Finder how to lay out the window, and macOS asks for permission. `CI=true` leaves that out.
- Nothing may raise a permission question of macOS while testing (screen recording, System Events, accessibility).

## Files opened from the file manager

`bundle.fileAssociations` (`ext` is required). macOS: `RunEvent::Opened { urls }` **[try]**; Windows and Linux: program
arguments, and the single-instance callback if it already runs **[try]**.

## Keys and sign-in

- Vault key: macOS Keychain, Windows Credential Manager, Linux Secret Service (`keyring-core` and its stores), only in
  release builds without `--data-dir`. No store: the key file.
- SSPI, LocalDB and named pipes are compiled in only for the desktop. `apps/web` must keep refusing them: they would
  sign everybody in as the server's own account. A test in the web product guards this.

## Building and trying

| What | How |
|---|---|
| Run it | `cargo xtask desktop dev -- --data-dir <folder>` |
| Lints and tests | `cargo xtask desktop check` |
| The real app | `cargo xtask desktop smoke` (on this Mac: `build/tools/desktop.sh smoke`; Linux: in the dev image, `docs/development.md`) |
| Installers | `cargo xtask desktop build` → `target/release/bundle` |
| Windows, only compiling | In the dev image: `mingw-w64`, target `x86_64-pc-windows-gnu`, `cargo clippy --target …` |

The identifier `io.github.rawand-faraidun.ssmw` never changes: data and keychain entries belong to it. `tauri` and
`tauri-cli` (`xtask/src/desktop.rs`) have the same version. Linux libraries: `.devcontainer/Dockerfile`.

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

## Documentation

`v2.tauri.app`: `/security/capabilities`, `/reference/config`, `/reference/cli`, `/plugin/updater`, `/plugin/single-instance`,
`/plugin/window-state`, `/distribute/sign/macos`, `/distribute/sign/windows`, `/develop/tests/webdriver`,
`/start/prerequisites`. Method names: `docs.rs/tauri` (built for Linux, so things that exist only on macOS are missing).
Read the page before you use a feature: guides on the web mix up Tauri 1 and 2.
