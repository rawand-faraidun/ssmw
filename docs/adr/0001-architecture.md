# ADR-0001: Modular monorepo with hexagonal architecture

- Status: accepted · 2026-11-05

## Context
SSMW spans a Rust server, a Rust/WebAssembly browser app and many SQL Server features. Logic such as protocol
types, T-SQL lexing and plan parsing is needed on both sides; drivers and storage should be replaceable.

## Decision
One Cargo workspace. Core crates (`domain`, `protocol`, `tsql`, `showplan`, `scripting`) are pure and build for
wasm. `application` holds use cases and ports (traits). Adapters implement ports. Apps are composition roots.
DDD bounded contexts give module boundaries; no event sourcing/CQRS frameworks. `cargo xtask arch-check` enforces
the dependency rule.

## Consequences
Shared code without duplication; adapters testable with fakes; a little more ceremony (ports) for I/O-heavy code.
