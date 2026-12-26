---
name: ssmw-feature-slice
description: End-to-end recipe for adding an SSMW feature — domain type, protocol message, use case, adapter, WebSocket handler, Leptos feature module, tests and docs, in that order. Use when implementing any user-visible feature or a new browser↔server call.
---

# Adding a feature slice

Work inside-out; each step compiles and has tests before the next.

1. **Spec** — if behaviour mirrors SSMS/Workbench, get a short spec first (`ssms-parity-analyst` agent). Note what we deliberately do differently.
2. **Domain** (`ssmw-domain`) — types with invariants enforced by constructors (`TryFrom`, newtypes). Unit tests.
3. **T-SQL** — if the feature runs SQL: catalog query `.sql` file (see `ssmw-catalog-queries`) or a pure generator in `ssmw-scripting` returning `Script`. Snapshot tests with `insta`.
4. **Protocol** (`ssmw-protocol`) — add a `Call` variant + `Reply` (and `Push` variants if streaming). Calls and replies may change between builds (the handshake checks the build); bump `PROTOCOL_VERSION` only when a handshake frame changes (`docs/protocol.md`). A reply only a lazy page reads (a form) carries `Packed<T>` and the page calls `.open()`, so its decoder stays out of the first-load wasm. Round-trip test (`round_trip`, or `round_trip_packed` for packed replies).
5. **Use case** (`ssmw-application`) — struct with injected ports, one public `execute`/`run` method, authorization check first (role + read-only mode). Tests with fakes.
6. **Adapter** — implement any new port method; conformance test against real SQL Server (`crates/ssmw-adapter-mssql/tests`).
7. **Transport** (`ssmw-adapter-http`) — route the `Call` in the RPC dispatcher; long work runs in a task that pushes progress and respects cancellation.
8. **UI** (`apps/ui/src/features/<area>/`) — one file per screen, loaded through a `#[lazy]` function in `apps/ui/src/lazy.rs` unless it is on the first screen; a document tab gets a `DocKind`. Reuse `ssmw-ui-kit`. Keyboard shortcut + command palette entry. Every dialog that changes the server has **Script** and **Run**.
9. **E2E** — the area's Playwright file, in Chromium and WebKit.
10. **Desktop** — try it in the desktop app: dialogs, shortcuts, files, notifications. What differs goes through `platform` (`ssmw-desktop`).
11. **Docs** — user-facing docs page or section; ADR if a decision was made; tick progress (`ssmw-progress`).

Checks before done: `cargo xtask check`, size budget unchanged or justified, `security-reviewer` for anything touching auth/credentials/files/network, `tsql-reviewer` for new SQL.
