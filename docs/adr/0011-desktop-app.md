# ADR-0011: A desktop app from the same repository

- Status: accepted, not built yet · 2026-12-26
- Builds on: ADR-0001 (architecture), ADR-0004 (protocol), ADR-0010 (no Node)

## Context
SSMW runs as a server that people open in a browser. For one person on one computer that is a detour: a container or a
program to start, an address to open, and shortcuts the browser keeps for itself. A desktop app would remove it, and
could do what a server can't, such as signing in to SQL Server as the Windows user. The web product stays as it is.

## Decision
- **Two products, one repository.** `apps/web` is the web product (the `ssmw` binary), `apps/desktop` the desktop app,
  and `apps/ui` the screens both show. Until the folders are moved, the first is `apps/server` and the last `apps/web`.
- **The code that starts SSMW becomes a crate**, `ssmw-host`: the wiring, the vault key, the audit trail and the embedded
  UI. Both products use it, and neither depends on the other.
- **Tauri 2** shows the screens in the system's web view. The server runs inside the app, on `127.0.0.1`, and the screens
  talk to it over the same WebSocket protocol. Native commands are only for native things: file dialogs, menus,
  notifications.
- **A secret made at each start** protects that local server: the window trades it for an `HttpOnly` cookie, and nothing
  is answered without it. Other programs and users of the computer must not reach the saved servers.
- **The port is chosen once and kept**, because the browser's storage, which holds the drafts of unsaved queries, belongs
  to an address with its port.
- **The vault key is kept in the system's keychain** where there is one.
- **Signing in to SQL Server as the current Windows user exists only on the desktop.** On a server it would sign
  everybody in as the account SSMW runs under.
- Both products have one version and one release.

## To prove first
Before the app is built, a throwaway window answers these for macOS, Windows and Linux, and the answers are added here:
whether all screens work in each system's web view; how files are saved (WebKit's embedded view is reported not to
download `blob:` addresses, which SSMW's exports use); which keys reach SSMW; how closing with unsaved work behaves; and
how big, fast and hungry the app is.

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
