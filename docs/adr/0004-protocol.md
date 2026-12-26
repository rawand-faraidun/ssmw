# ADR-0004: One WebSocket with postcard-encoded frames

- Status: accepted · 2026-11-05

## Context
Interactive features (query streaming, monitors, progress) need server push, cancellation and backpressure.
JSON would add a parser to the wasm bundle and inflate result sets.

## Decision
A single `/ws` WebSocket per tab with binary `postcard` frames defined in `ssmw-protocol` and shared by both sides.
HTTP only for static assets, health, and file transfer. `bitcode` will be benchmarked against postcard for row
batches in M2 and adopted only if it wins end to end.

## Consequences
Compact frames and tiny decoding code; variant order is part of the wire format (see docs/protocol.md).

## Addendum (M0 spike, 2026-11-05)
Columnar batch of 10,000 rows × 5 columns (2 × i64, i32, 2 × text):

| Encoding | Size | Brotli q1 | Encode | Decode |
|---|---|---|---|---|
| postcard | 427 KB | 140 KB | 0.31 ms | 0.22 ms |
| bitcode | 509 KB | 140 KB | 0.04 ms | 0.01 ms |

Both are far below network and rendering costs; postcard is 16 % smaller on an uncompressed WebSocket and already
in use, so it stays. Revisit only if profiling shows decoding on the hot path.
