# Browser ↔ server protocol

Defined in `crates/ssmw-protocol`. One WebSocket at `/ws`, binary frames encoded with
[`postcard`](https://docs.rs/postcard) (serde, varint, compact). Text frames are ignored.

## Handshake

1. The browser connects; the server checks the `Origin` header (must equal `SSMW_PUBLIC_URL`, or the `Host` header
   when no public URL is set) and refuses the upgrade with `403` otherwise.
2. The browser sends `ClientFrame::Hello { protocol, build, resume }`. `resume` is the token of its previous
   `Welcome` when this is a reconnect, otherwise empty.
3. The server answers `ServerFrame::Welcome { protocol, server, resume, resumed }` when both the protocol version
   **and the build** match its own. `resume` is a fresh single-use token for the next reconnect; `resumed` says
   whether the SQL Server connections of the lost socket are back (see *Reconnecting*). Otherwise — a tab left open across an upgrade — it answers `Rejected { reason, reload: true }` and
   closes; the browser reloads once to fetch the UI this server serves (a second reload within a minute is
   suppressed and the reason shown instead).
4. Any other frame before `Hello` gets `Rejected` and the socket closes.

## Keeping the socket alive

- The server sends a WebSocket ping every 20 s; browsers answer on their own. A socket that neither said anything
  nor took a frame for 60 s is closed.
- Every 30 s the socket re-checks its session. When it is gone (sign-out, expiry, the user disabled or changed) the
  server sends `Rejected { reload: true }` and closes; the page starts over at the sign-in screen. A socket that is
  open but idle does not push the session's idle timeout back.
- The page listens too: after 9 s of silence it sends a `Ping` call, and after 25 s without any frame it gives up
  on the socket and reconnects (a dead network often doesn't close a socket for minutes).

## Reconnecting

- A socket that ends without `ClientFrame::Bye` leaves its tab's SQL Server connections **parked** for
  `SSMW_SESSION_GRACE` (default 300 s). Reads it was running are stopped; a running script goes on.
- A new socket of the same user that sends the token in `Hello` gets `resumed: true`: every connection and query id
  the page holds is valid again, with open transactions and temp tables as they were. A token works once, and only
  for the user and sign-in session it was issued to. If the old socket still looks alive to the server, it is closed in favour of the
  new one.
- `resumed: false` on a reconnect means the connections are gone (grace period over, server restarted): the page
  forgets its ids and says so.
- After a resume a query window asks `QueryCall::State { query }` whether its script is still running; `QueryCall::Stop`
  stops one the page no longer has a call id for.
- `ClientFrame::Bye` (sent when the page is closed, reloaded or signed out) closes the tab's connections at once.

## Calls

`Call` has one variant per bounded context, each carrying that context's own enum (`crates/ssmw-protocol/src/calls.rs`):
`Catalog` (saved servers, connecting), `Query` (query windows, history), `Explorer` (tree, properties, definitions,
completion metadata), `Backup`, `Diagnostics` (Activity Monitor, Query Store, reports), `Agent` and `Server`
(configuration, logs, file system). The server dispatches each context in one function with an exhaustive match, so
a new call can't be forgotten or land in the wrong place. In the browser a call is written as its context's variant:
`api.call(BackupCall::Report { connection })`.

`ClientFrame::Call { id, call }` → exactly one `ServerFrame::Reply { id, result }`. A running script's progress
arrives before its reply as `ServerFrame::Event { id, event }` frames tagged with the call id.

A page's form (Login, Job, Database Properties, …) comes as `Packed<T>`: the value postcard-encoded on its own inside
the reply, which the page decodes with `open()`. The decoder then lives in the page's lazy wasm chunk rather than in
the first-load wasm, which otherwise carries a decoder for every reply.

`ClientFrame::Cancel { id }` stops a running script (TDS attention) and any **read** (`Call::read_only`): the read
is dropped and its session closed, which ends it on SQL Server; its reply is an error of kind `Cancelled`. Calls that
change something — kill a session, start a job, force a plan, create a credential — are not abandoned once started,
neither by `Cancel` nor when the browser goes away: they run to their end. Every call SSMW makes on its own behalf
ends with `Timeout` after its deadline (30 s, or 300 s for calls that read a lot).

In the browser each screen's reads are tied to it: closing the screen cancels them, and replies to the same kind of
read are handed to the screen in the order it asked (`apps/ui/src/ordering.rs`). The server answers reads in
parallel, so without this an older, slower answer could overwrite a newer one.

## Compatibility rules

- Postcard encodes enum variants by index, so a browser and a server from different builds must not talk: the
  handshake's build check guarantees they don't. Calls and replies may therefore change freely between builds.
- The handshake frames themselves (`Hello`, `Welcome`, `Rejected`) are read across builds: bump `PROTOCOL_VERSION`
  when one of them changes, and keep their variant order (pinned by a test).
- Frames are limited to `MAX_FRAME_LEN` (16 MiB); large data is streamed as many frames.
- Round-trip and variant-index tests in `ssmw-protocol` guard the encoding.
