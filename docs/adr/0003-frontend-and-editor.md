# ADR-0003: Leptos CSR frontend with a CodeMirror 6 editor island

- Status: accepted · 2026-11-05 · the Node tooling is gone since ADR-0010

## Context
The UI must be fast with large grids/trees and small to download. The query editor needs IntelliSense, signature
help, hover, lint squiggles, folding, regex search and multi-cursor.

## Decision
Leptos 0.8, client-side rendered, built with Trunk (`opt-level = "z"`, LTO, `wasm-opt -Oz`; since ADR-0008 the wasm is built and split into lazy chunks by `cargo xtask wasm`). CodeMirror 6
(MSSQL dialect) as a small TypeScript island bundled by esbuild; all smart logic runs in Rust (wasm). The editor is
used only through an `EditorHandle` interface so a Monaco implementation could be added later as an opt-in.

## Consequences
Initial measurement: app wasm ≈ 41 KB br, editor island ≈ 124 KB br (Monaco would be 2–4 MB). esbuild
and Biome are part of the build, Playwright of the tests.
