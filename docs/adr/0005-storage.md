# ADR-0005: SQLite for SSMW's own data

- Status: accepted · 2026-11-05

## Context
SSMW stores users, saved servers and logins, query history (searchable), snippets and settings, and must run
without external services.

## Decision
SQLite through `rusqlite` (bundled) in `SSMW_DATA_DIR`, with embedded migrations and FTS5 for history search;
blocking calls run on `spawn_blocking`.

## Consequences
Single-file backup of app state; relational queries and search; the bundled C library compiles fine for musl.
