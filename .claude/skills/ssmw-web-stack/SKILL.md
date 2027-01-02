---
name: ssmw-web-stack
description: Correct, current patterns for SSMW's web stack — Axum 0.8 (routing, state, extractors, WebSockets, Tower layers) on the server and Leptos 0.8 client-side rendering (signals, components, stores, effects, wasm-bindgen interop with the CodeMirror island) in the browser. Use when writing or reviewing code in ssmw-adapter-http, ssmw-host, ssmw-ui-kit or apps/ui.
---

# SSMW web stack (Axum 0.8 + Leptos 0.8 CSR)

## Axum 0.8 (server)

- Path params use `{name}` / `{*rest}` syntax (not `:name`).
- Extractors: implement `FromRequestParts` / `FromRequest` with **native `async fn` in traits** — no `#[async_trait]` (removed in 0.8). Body extractor (`Json`, `Bytes`, `Multipart`) must be the last argument.
- State: one `AppState` (cheap `Clone`, `Arc` inside) built in `ssmw-host`; sub-state via `FromRef`. Handlers call **use cases**, never adapters directly.
- Errors: an `ApiError` implementing `IntoResponse`; never leak driver/internal messages; log with a request id.
- WebSocket: `WebSocketUpgrade` → check `Origin` against `SSMW_PUBLIC_URL` **before** `on_upgrade`, require an authenticated session, cap message size (`max_message_size`), then split into reader/writer tasks. Writer drains a **bounded** `mpsc` (backpressure); reader decodes `postcard` `ClientFrame`s and dispatches. Use `tokio_util::sync::CancellationToken` per connection and per call; `TaskTracker` for graceful shutdown.
- Layers (outer → inner): request-id → trace → timeout (HTTP only, not WS) → security headers/CSP → compression (skip pre-compressed assets) → auth.
- **No CORS layer**: the UI is same-origin. Never `CorsLayer::permissive()`/`Any`.
- `axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(signal)`.
- Blocking work (SQLite, Argon2, compression) → `tokio::task::spawn_blocking`.

## Leptos 0.8 CSR (browser)

- Entry: `leptos::mount::mount_to_body(App)`; built by `cargo xtask wasm` (Trunk's pre-build hook, `apps/ui/Trunk.toml`; page in `apps/ui/www/`). Screens not on the first paint go behind `#[lazy]` in `apps/ui/src/lazy.rs` (own wasm chunk, ADR-0008), crate type `cdylib` + `rlib`, feature `csr`.
- Signals are **`Copy`** (arena-allocated) — move them into closures freely; no clone dance. `signal()` → `(ReadSignal, WriteSignal)`, `RwSignal::new`, `Memo::new`, `Effect::new`, `StoredValue` for non-reactive data, `reactive_stores::Store` for nested state (tabs, explorer tree).
- Reading: `.get()` clones, `.with(|v| …)`/`.read()` borrow (prefer for big values), `.get_untracked()` outside reactive contexts. Writing: `.set`, `.update`, `.write()`.
- Components: `#[component] fn Name(#[prop(into)] title: Signal<String>, children: Children) -> impl IntoView`. Use `Signal<T>` props (`#[prop(into)]`) so callers can pass constants, signals or closures.
- Control flow: `<Show>`, `<For each key children>` (stable keys!), `move || match … { … }.into_any()` for heterogeneous branches. Avoid `<For>` for the results grid — the virtual grid renders a fixed window of rows from WASM buffers.
- Async: `leptos::task::spawn_local`; RPC calls return futures from `features/*/api.rs`; `LocalResource` for browser-only async data (not `Resource`, which is SSR-oriented).
- Events: `on:click=move |ev| …`; global shortcuts via one keymap service in `ssmw-ui-kit`, not per-component `keydown` listeners.
- Performance: one signal per *viewport*, never per grid cell; batch updates; avoid `Effect` chains that write signals (use `Memo`).
- Interop with the CodeMirror island: `#[wasm_bindgen(module = "/js/editor/dist/editor.js")] extern "C" { … }` exposing the `EditorHandle` (create, setText, getText, selections, setDiagnostics, registerProviders). Callbacks from JS into Rust use `Closure::<dyn FnMut(..)>` kept alive in a `StoredValue`, dropped when the editor unmounts (`on_cleanup`).
- `web-sys`: enable only the features used (listed in `apps/ui/Cargo.toml`).
- Formatting: `leptosfmt` formats `view!` macros (runs via rust-analyzer override and `cargo xtask fmt`).
