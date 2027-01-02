# ADR-0011: A desktop app from the same repository

- Status: accepted · 2026-12-26
- Builds on: ADR-0001 (architecture), ADR-0004 (protocol), ADR-0010 (no Node)

## Context
SSMW runs as a server that people open in a browser. For one person on one computer that is a detour: a container or a
program to start, an address to open, and shortcuts the browser keeps for itself. A desktop app would remove it, and
could do what a server can't, such as signing in to SQL Server as the Windows user. The web product stays as it is.

## Decision
- **Two products, one repository.** `apps/web` is the web product (the `ssmw` binary), `apps/desktop` the desktop app,
  and `apps/ui` the screens both show.
- **The code that starts SSMW becomes a crate**, `ssmw-host`: the wiring, the vault key, the audit trail and the embedded
  UI. Both products use it, and neither depends on the other.
- **Tauri 2** shows the screens in the system's web view. The server runs inside the app, on `127.0.0.1`, and the screens
  talk to it over the same WebSocket protocol. Native commands are only for native things: file dialogs, menus,
  notifications.
- **A secret made at each start** protects that local server: the window trades it for an `HttpOnly` cookie, and nothing
  is answered without it. Other programs and users of the computer must not reach the saved servers.
- **The port is a free one, another at each start.** The web view forgets everything when the app ends; the app itself
  keeps what the page stores (drafts of unsaved queries, theme, panes) in its data folder and gives it back at the start.
  So nothing depends on an address, and no port has to be free tomorrow.
- **The vault key is kept in the system's keychain** where there is one.
- **Signing in to SQL Server as the current Windows user exists only on the desktop.** On a server it would sign
  everybody in as the account SSMW runs under.
- Both products have one version and one release.

## Proven
A script inside the page drives the real app (`cargo xtask desktop smoke`), without a driver, Node or a permission of the
system. On macOS 26 (WKWebView) and Debian 13 (WebKitGTK) it showed:

| Question | macOS | Linux |
|---|---|---|
| Screens, a server, queries, right to left | work | work |
| Native commands for a page from `http://127.0.0.1:<port>` | work, allowed at run time for this address only | the same |
| Saving and opening files | the app writes them; the web view's own downloads leave without the cookie | the same way |
| Keys | SSMS's own reach the page, Ctrl+N and Ctrl+Tab too. A menu bar entry takes a key without ⌘ away from the page | all reach the page |
| Copy and paste | in the menu bar, not tried by the script: the clipboard is the user's | work |
| Closing with a transaction open | asks | asks |
| A second start | written, not tried | shows the window that is open |
| Key for saved passwords | written for the keychain, tried only with a file | kept in GNOME's keyring |
| First page after the start | 0.2 s, 0.9 s the first time | not measured |
| Memory of the app's own process, no server open | 120 MB | not measured alone |
| Installer | `.dmg` 10 MB | `.deb` 14 MB, AppImage 97 MB (brings its web view along) |

**Go** for macOS and Linux. Windows (WebView2, the engine of Edge) builds from the same code and is tried on its first
build there; nothing found so far speaks against it.

## Consequences
- A change to a feature reaches both products at once, and has to work in WebKit as well as in Chromium.
- The Docker image and the server binaries don't contain any of the desktop's code.
- macOS builds need a Mac, and installers without a paid certificate make macOS and Windows warn at the first start.

## Alternatives rejected
- **A second repository that refers to this one**: a change to a call touches the server, the protocol and the screens
  together, so every one of them would become two changes and two releases.
- **Electron**: brings a whole browser and Node.
- **An installable web page (PWA)**: still needs a server running somewhere, and gets none of the native sign-in.
- **A Tauri command for each call** in place of the WebSocket: a second transport to keep and test, for no gain.
