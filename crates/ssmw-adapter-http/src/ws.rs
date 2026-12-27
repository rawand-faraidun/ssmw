//! `/ws`: the browser's single protocol connection. Requires the same origin and a signed-in session.
//!
//! The socket is kept alive with WebSocket pings (idle sockets are cut by reverse proxies, and a cut socket ends
//! every SQL connection of the tab), dropped when the browser has gone silent, and re-checks its session so that
//! signing out or disabling a user also ends the connections that user holds.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use ssmw_application::connections::Workspace;
use ssmw_domain::identity::User;
use ssmw_domain::query::{QueryEvent, ServerMessage};
use ssmw_protocol::{
	ApiError, ClientFrame, ErrorKind, MAX_FRAME_LEN, PROTOCOL_VERSION, ServerFrame, ServerInfo, decode, encode,
};
use tokio::sync::{Semaphore, mpsc};
use tokio::time::{Instant, MissedTickBehavior, interval_at};
use tokio_util::sync::CancellationToken;

use crate::AppState;
use crate::auth::{current_user, origin_allowed, session_token};
use crate::dispatch::{CallContext, dispatch};
use crate::parking::Owner;

/// Cancellation of the calls a socket is running, and whether each only reads (those stop with the socket even
/// when its workspace is kept for a reconnect; a running script goes on).
type Running = Arc<Mutex<HashMap<ssmw_protocol::CallId, (CancellationToken, bool)>>>;

/// Frames queued for one socket before the writer applies backpressure. Two lanes: replies (small, one per call)
/// always go out first; a running script's events (row batches of up to 256 KB) queue in their own lane, whose
/// limit is what slows a script down to what the browser takes.
const OUTBOX: usize = 64;
/// Calls one socket may run at the same time.
const MAX_IN_FLIGHT: usize = 16;

/// Timings of the socket's housekeeping.
#[derive(Debug, Clone, Copy)]
pub struct Keepalive {
	/// A ping goes out this often (well under the idle timeouts of common reverse proxies: nginx 60 s).
	pub ping_every: Duration,
	/// A socket that neither sent anything (not even a pong) nor took anything for this long is gone.
	pub silence_limit: Duration,
	/// How often the socket confirms that its session still exists.
	pub recheck_every: Duration,
}

impl Default for Keepalive {
	fn default() -> Self {
		Self {
			ping_every: Duration::from_secs(20),
			silence_limit: Duration::from_secs(60),
			recheck_every: Duration::from_secs(30),
		}
	}
}

pub(crate) async fn upgrade(State(state): State<Arc<AppState>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
	if !origin_allowed(&headers, state.config.public_origin.as_deref()) {
		tracing::warn!("websocket upgrade refused: origin not allowed");
		return StatusCode::FORBIDDEN.into_response();
	}
	let user = match current_user(&state, &headers).await {
		Ok(Some(user)) => user,
		Ok(None) => return StatusCode::UNAUTHORIZED.into_response(),
		Err(err) => return err.into_response(),
	};
	// Who may take this socket's workspace over after it: this user, in this sign-in session.
	let owner = Owner {
		user: user.id,
		// Behind a sign-in proxy there is no SSMW session (a cookie left from SSMW's own sign-in means nothing).
		session: (state.auth.mode() != ssmw_application::auth::AuthMode::Proxy)
			.then(|| session_token(&headers))
			.flatten(),
	};
	let guard = state.config.stop.guard();
	ws.max_message_size(MAX_FRAME_LEN).on_upgrade(move |socket| async move {
		run(state, user, owner, socket).await;
		drop(guard);
	})
}

/// Milliseconds since `since`, for the "last frame written" clock shared with the writer task.
fn millis_since(since: Instant) -> u64 {
	u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The socket's writer: pings, then replies, then a script's events — so expanding a tree node answers at once
/// even while a big result streams. Records when it last handed a frame over.
async fn write<S: futures_util::Sink<Message> + Unpin>(
	mut sink: S,
	mut lanes: Lanes,
	mut ping_rx: mpsc::Receiver<()>,
	written: Arc<AtomicU64>,
	started: Instant,
) {
	loop {
		let message = tokio::select! {
			biased;
			Some(()) = ping_rx.recv() => Some(Message::Ping(Vec::new().into())),
			Some(frame) = lanes.replies.recv() => frame_message(&frame),
			Some(frame) = lanes.events.recv() => frame_message(&frame),
			else => break,
		};
		let Some(message) = message else { continue };
		let data = matches!(message, Message::Binary(_));
		if sink.send(message).await.is_err() {
			break;
		}
		if data {
			written.store(millis_since(started), Ordering::Relaxed);
		}
	}
}

/// A socket's two outbox lanes.
fn outbox() -> (Outbox, Lanes) {
	let (replies_tx, replies) = mpsc::channel::<ServerFrame>(OUTBOX);
	let (events_tx, events) = mpsc::channel::<ServerFrame>(OUTBOX);
	(
		Outbox {
			replies: replies_tx,
			events: events_tx,
		},
		Lanes { replies, events },
	)
}

/// The sending ends of a socket's two outbox lanes.
struct Outbox {
	replies: mpsc::Sender<ServerFrame>,
	events: mpsc::Sender<ServerFrame>,
}

/// The receiving ends of a socket's two outbox lanes.
struct Lanes {
	replies: mpsc::Receiver<ServerFrame>,
	events: mpsc::Receiver<ServerFrame>,
}

/// A frame as a WebSocket message; `None` when it can't be sent at all.
fn frame_message(frame: &ServerFrame) -> Option<Message> {
	let bytes = match encode(frame) {
		Ok(bytes) => bytes,
		Err(err) => {
			tracing::warn!(%err, "server frame not sent");
			// Say so instead of silently losing rows.
			encode(&unsendable(frame)?).ok()?
		}
	};
	Some(Message::Binary(bytes.into()))
}

async fn run(state: Arc<AppState>, user: User, owner: Owner, socket: WebSocket) {
	tracing::debug!(user = %user.username.as_str(), "websocket connected");
	// Set by the handshake: a fresh workspace, or the one a lost socket of this user left behind.
	let mut workspace: Option<Arc<Workspace>> = None;
	// The token this socket's workspace can be claimed with, and what fires when another socket claims it.
	let mut resume = String::new();
	let mut release = CancellationToken::new();
	// The page said it is leaving, or its session ended: nothing is kept for a reconnect.
	let mut leaving = false;
	let (sink, mut stream) = socket.split();
	let (outbox, lanes) = outbox();
	let (ping_tx, ping_rx) = mpsc::channel::<()>(1);
	let in_flight = Arc::new(Semaphore::new(MAX_IN_FLIGHT));
	let running: Running = Arc::default();
	let keepalive = state.config.keepalive;
	let started = Instant::now();
	// When the writer last handed a frame to the socket: a browser that is slowly taking a large result is alive
	// even though it says nothing.
	let written = Arc::new(AtomicU64::new(0));

	let mut writer = tokio::spawn(write(sink, lanes, ping_rx, Arc::clone(&written), started));

	let mut ping = interval_at(Instant::now() + keepalive.ping_every, keepalive.ping_every);
	ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
	let mut recheck = interval_at(Instant::now() + keepalive.recheck_every, keepalive.recheck_every);
	recheck.set_missed_tick_behavior(MissedTickBehavior::Delay);
	let mut heard = Instant::now();
	// Whether the browser asked for anything since the last session check.
	let mut active = false;
	let mut greeted = false;
	loop {
		let message = tokio::select! {
			message = stream.next() => { let Some(Ok(message)) = message else { break }; message }
			// The page reconnected on a new socket and wants its workspace: this socket is dead to it.
			() = release.cancelled() => {
				tracing::debug!(user = %user.username.as_str(), "websocket superseded by a reconnect");
				break;
			}
			// SSMW stops: there will be nothing to come back to.
			() = state.config.stop.begun() => { leaving = true; break; }
			_ = ping.tick() => {
				if silent(heard, started, &written, keepalive.silence_limit) {
					tracing::debug!(user = %user.username.as_str(), "websocket silent; closing");
					break;
				}
				// Full means one is already waiting to go out.
				let _ = ping_tx.try_send(());
				continue;
			}
			_ = recheck.tick() => {
				if !session_holds(&state, &user, owner.session.as_deref(), active, &outbox.replies).await {
					leaving = true;
					break;
				}
				active = false;
				continue;
			}
		};
		heard = Instant::now();
		let Message::Binary(bytes) = message else {
			if matches!(message, Message::Close(_)) {
				break;
			}
			// Pongs (and pings, which the socket answers itself) only prove the browser is there.
			continue;
		};
		let frame = match decode::<ClientFrame>(&bytes) {
			Ok(frame) => frame,
			Err(err) => {
				tracing::debug!(%err, "dropping malformed frame");
				break;
			}
		};
		match handshake(&state.config.server_info, &mut greeted, frame) {
			Step::Reply(reply, close) => {
				if outbox.replies.send(reply).await.is_err() || close {
					break;
				}
			}
			Step::Hello(claim) => {
				let (welcome, held) = greet(&state, &owner, &user, claim).await;
				(resume, release) = (held.resume, held.release);
				workspace = Some(held.workspace);
				if outbox.replies.send(welcome).await.is_err() {
					break;
				}
			}
			Step::Call(id, call) => {
				let Some(workspace) = &workspace else { break };
				active = true;
				start_call(&state, workspace, &outbox, &in_flight, &running, id, call);
			}
			Step::Cancel(id) => {
				if let Some((cancel, _)) = lock(&running).get(&id) {
					cancel.cancel();
				}
			}
			Step::Bye => {
				leaving = true;
				break;
			}
		}
	}
	leave(&state, owner, workspace, resume, leaving, &running).await;
	drop(outbox);
	drop(ping_tx);
	// A dead connection can leave the writer stuck in a send: don't wait for it forever.
	if tokio::time::timeout(Duration::from_secs(2), &mut writer).await.is_err() {
		writer.abort();
	}
}

/// Whether a socket is gone: nothing heard from the browser (not even a pong) and nothing taken by it for `limit`.
fn silent(heard: Instant, started: Instant, written: &AtomicU64, limit: Duration) -> bool {
	let limit_ms = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
	let taking = millis_since(started).saturating_sub(written.load(Ordering::Relaxed)) < limit_ms;
	heard.elapsed() >= limit && !taking
}

/// The socket's periodic session check. `false`: the session is gone (signed out, expired, the user disabled or
/// changed) — the page is told to start over at the sign-in gate and the socket ends.
async fn session_holds(
	state: &AppState,
	user: &User,
	token: Option<&str>,
	active: bool,
	tx: &mpsc::Sender<ServerFrame>,
) -> bool {
	match state.auth.recheck(user.id, token, active).await {
		Ok(Some(now)) if now == *user => true,
		Ok(_) => {
			tracing::info!(user = %user.username.as_str(), "session ended; closing its websocket");
			let _ = tx.try_send(ServerFrame::Rejected {
				reason: "your session ended; sign in again".into(),
				reload: true,
			});
			false
		}
		// A storage hiccup must not drop everyone's connections.
		Err(err) => {
			tracing::warn!(%err, "session re-check failed");
			true
		}
	}
}

/// What a greeted socket holds.
struct Held {
	workspace: Arc<Workspace>,
	/// The token the workspace can be claimed with if this socket is lost.
	resume: String,
	/// Fires when another socket claims it.
	release: CancellationToken,
}

/// Answers a good `Hello`: with the connections a lost socket of this user left behind (when the page presents
/// their token in time), or a fresh start.
async fn greet(state: &AppState, owner: &Owner, user: &User, claim: Option<String>) -> (ServerFrame, Held) {
	let claimed = match claim {
		Some(token) => state.parking.claim(&token, owner).await,
		None => None,
	};
	// The workspace checks permissions with the user it was created for. If that user changed meanwhile (role,
	// name, disabled), it starts over with the user as they are now.
	let claimed = match claimed {
		Some(workspace) if workspace.user != *user => {
			tracing::info!(user = %user.username.as_str(), "the user changed since the tab was parked; starting fresh");
			workspace.close_all().await;
			None
		}
		other => other,
	};
	let resumed = claimed.is_some();
	if resumed {
		tracing::info!(user = %user.username.as_str(), "reconnected: its SQL Server connections are back");
	}
	let workspace = claimed.unwrap_or_else(|| Arc::new(Workspace::new(user.clone())));
	let resume = state.auth.random_token();
	let release = state.parking.attach(&resume, owner.clone());
	let welcome = ServerFrame::Welcome {
		protocol: PROTOCOL_VERSION,
		server: state.config.server_info.clone(),
		resume: resume.clone(),
		resumed,
	};
	(
		welcome,
		Held {
			workspace,
			resume,
			release,
		},
	)
}

/// A socket ended. An unexpected end (network, proxy, a sleeping laptop) keeps the tab's SQL Server connections for
/// a while, so a reconnect finds its open transactions and temp tables. Not when the page left on purpose, the
/// session ended, or there is nothing to keep.
async fn leave(
	state: &AppState,
	owner: Owner,
	workspace: Option<Arc<Workspace>>,
	resume: String,
	leaving: bool,
	running: &Running,
) {
	let keep = match &workspace {
		Some(workspace) => {
			state.parking.enabled()
				&& !leaving
				&& !workspace.is_empty().await
				// Only for a session that still exists and a user who is still the same: anything else could never
				// be claimed, and would only hold its locks and transactions until the grace period ended.
				&& matches!(
					state.auth.recheck(owner.user, owner.session.as_deref(), false).await,
					Ok(Some(now)) if now == workspace.user
				)
		}
		None => false,
	};
	// Reads nobody waits for stop either way; a running script goes on if its window is kept.
	for (cancel, read_only) in lock(running).values() {
		if !keep || *read_only {
			cancel.cancel();
		}
	}
	match workspace {
		Some(workspace) if keep => {
			tracing::info!(
				user = %workspace.user.username.as_str(),
				"websocket lost; keeping its SQL Server connections for a reconnect"
			);
			// One step from held to parked: a reconnect arriving now finds it either way.
			state.parking.park(resume, workspace, owner);
		}
		Some(workspace) => {
			state.parking.detach(&resume);
			workspace.close_all().await;
		}
		None => state.parking.detach(&resume),
	}
}

/// Runs a call in its own task, or refuses it at once. Never waits: the read loop must keep going so `Cancel` frames
/// get through.
fn start_call(
	state: &Arc<AppState>,
	workspace: &Arc<Workspace>,
	outbox: &Outbox,
	in_flight: &Arc<Semaphore>,
	running: &Running,
	id: ssmw_protocol::CallId,
	call: ssmw_protocol::Call,
) {
	let permit = if lock(running).contains_key(&id) {
		Err("a call with this id is already running")
	} else {
		Arc::clone(in_flight)
			.try_acquire_owned()
			.map_err(|_| "too many requests at once; try again")
	};
	let permit = match permit {
		Ok(permit) => permit,
		Err(message) => {
			let tx = outbox.replies.clone();
			tokio::spawn(async move {
				let error = ApiError {
					kind: ErrorKind::BadRequest,
					message: message.into(),
				};
				let _ = tx.send(ServerFrame::Reply { id, result: Err(error) }).await;
			});
			return;
		}
	};
	let cancel = CancellationToken::new();
	lock(running).insert(id, (cancel.clone(), call.read_only()));
	// A call that streams events answers in the same lane, so its reply can't overtake its last events.
	let streams = matches!(
		call,
		ssmw_protocol::Call::Query(ssmw_protocol::QueryCall::Execute { .. })
	);
	let reply_lane = if streams {
		outbox.events.clone()
	} else {
		outbox.replies.clone()
	};
	let (state, workspace, events) = (Arc::clone(state), Arc::clone(workspace), outbox.events.clone());
	let entry = Finished {
		running: Arc::clone(running),
		id,
	};
	tokio::spawn(async move {
		let ctx = CallContext {
			id,
			outbox: &events,
			cancel: &cancel,
		};
		let result = dispatch(&state, &workspace, call, ctx).await;
		// Forgotten before the reply goes out (and also if the call panics).
		drop(entry);
		let _ = reply_lane.send(ServerFrame::Reply { id, result }).await;
		drop(permit);
	});
}

/// Forgets a call's cancellation when it ends.
struct Finished {
	running: Running,
	id: ssmw_protocol::CallId,
}

impl Drop for Finished {
	fn drop(&mut self) {
		lock(&self.running).remove(&self.id);
	}
}

/// What to send instead of a frame that is too large to encode.
fn unsendable(frame: &ServerFrame) -> Option<ServerFrame> {
	match frame {
		ServerFrame::Event { id, .. } => Some(ServerFrame::Event {
			id: *id,
			event: QueryEvent::Message(ServerMessage {
				class: 16,
				..ServerMessage::note("Some rows were too large to send to the browser and are missing from the results.")
			}),
		}),
		ServerFrame::Reply { id, .. } => Some(ServerFrame::Reply {
			id: *id,
			result: Err(ApiError {
				kind: ErrorKind::Internal,
				message: "the reply was too large to send".into(),
			}),
		}),
		_ => None,
	}
}

fn lock(running: &Running) -> std::sync::MutexGuard<'_, HashMap<ssmw_protocol::CallId, (CancellationToken, bool)>> {
	running.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What to do with one frame.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
	/// Send this frame; close afterwards when `true`.
	Reply(ServerFrame, bool),
	/// A good `Hello`: greet it, with the workspace its resume token (if any) stands for.
	Hello(Option<String>),
	/// The page is leaving for good.
	Bye,
	Call(ssmw_protocol::CallId, ssmw_protocol::Call),
	Cancel(ssmw_protocol::CallId),
}

/// Handshake rules, kept pure for testing.
pub(crate) fn handshake(server: &ServerInfo, greeted: &mut bool, frame: ClientFrame) -> Step {
	match frame {
		// One greeting per socket.
		ClientFrame::Hello { .. } if *greeted => Step::Reply(
			ServerFrame::Rejected {
				reason: "already greeted".into(),
				reload: false,
			},
			true,
		),
		ClientFrame::Hello {
			protocol,
			build,
			resume,
		} if protocol == PROTOCOL_VERSION && build == server.build => {
			*greeted = true;
			Step::Hello(resume)
		}
		// The page was loaded from another build of SSMW (a tab left open across an upgrade): its calls would not
		// mean here what they meant there. Loading the page again fetches the UI this server serves.
		ClientFrame::Hello { protocol, build, .. } => Step::Reply(
			ServerFrame::Rejected {
				reason: format!(
					"this page is from another SSMW build (protocol {protocol}, build {build}); the server is protocol \
					 {PROTOCOL_VERSION}, build {}. Reload the page",
					server.build
				),
				reload: true,
			},
			true,
		),
		_ if !*greeted => Step::Reply(
			ServerFrame::Rejected {
				reason: "handshake required".into(),
				reload: false,
			},
			true,
		),
		ClientFrame::Call { id, call } => Step::Call(id, call),
		ClientFrame::Cancel { id } => Step::Cancel(id),
		ClientFrame::Bye => Step::Bye,
	}
}

#[cfg(test)]
mod tests {
	use ssmw_protocol::Call;

	use super::*;

	fn server() -> ServerInfo {
		ServerInfo {
			version: "0.0.0".into(),
			build: "test".into(),
			offers: ssmw_domain::connection::Offers::default(),
		}
	}

	#[test]
	fn handshake_rules() {
		let mut greeted = false;
		let call = ClientFrame::Call {
			id: 1,
			call: Call::Ping { nonce: 9 },
		};
		assert!(matches!(
			handshake(&server(), &mut greeted, call.clone()),
			Step::Reply(ServerFrame::Rejected { .. }, true)
		));

		let hello = ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "test".into(),
			resume: Some("token".into()),
		};
		assert_eq!(
			handshake(&server(), &mut greeted, hello.clone()),
			Step::Hello(Some("token".into()))
		);
		assert!(greeted);
		// A second greeting on the same socket is a protocol error.
		assert!(matches!(
			handshake(&server(), &mut greeted, hello),
			Step::Reply(ServerFrame::Rejected { .. }, true)
		));
		assert_eq!(handshake(&server(), &mut greeted, ClientFrame::Bye), Step::Bye);
		assert_eq!(
			handshake(&server(), &mut greeted, call),
			Step::Call(1, Call::Ping { nonce: 9 })
		);
		assert_eq!(
			handshake(&server(), &mut greeted, ClientFrame::Cancel { id: 1 }),
			Step::Cancel(1)
		);
	}

	#[tokio::test]
	async fn the_writer_sends_replies_before_queued_events() {
		use ssmw_domain::query::RowBatch;
		let (outbox, lanes) = outbox();
		// A full events lane: a big result the browser hasn't taken yet.
		for _ in 0..OUTBOX {
			let event = ServerFrame::Event {
				id: 1,
				event: QueryEvent::Rows(RowBatch::new(1)),
			};
			outbox.events.send(event).await.expect("queued");
		}
		let reply = ServerFrame::Reply {
			id: 2,
			result: Ok(ssmw_protocol::Reply::Pong { nonce: 9 }),
		};
		outbox.replies.send(reply).await.expect("queued");
		drop(outbox);

		let sent = Arc::new(Mutex::new(Vec::<ServerFrame>::new()));
		let recorder = futures_util::sink::unfold(Arc::clone(&sent), |sent, message: Message| async move {
			if let Message::Binary(bytes) = message {
				lock_frames(&sent).push(decode(&bytes).expect("frame"));
			}
			Ok::<_, std::convert::Infallible>(sent)
		});
		// The writer ends when all its inputs are closed, pings included.
		let (ping_tx, ping_rx) = mpsc::channel(1);
		drop(ping_tx);
		write(
			Box::pin(recorder),
			lanes,
			ping_rx,
			Arc::new(AtomicU64::new(0)),
			Instant::now(),
		)
		.await;

		let sent = lock_frames(&sent);
		assert_eq!(sent.len(), OUTBOX + 1, "everything goes out");
		assert!(
			matches!(sent[0], ServerFrame::Reply { id: 2, .. }),
			"the reply first, not behind {OUTBOX} row batches"
		);
	}

	fn lock_frames(frames: &Mutex<Vec<ServerFrame>>) -> std::sync::MutexGuard<'_, Vec<ServerFrame>> {
		frames.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
	}

	#[test]
	fn rejects_other_protocol_versions_and_builds() {
		for (protocol, build) in [(PROTOCOL_VERSION + 1, "test"), (PROTOCOL_VERSION, "older")] {
			let mut greeted = false;
			let hello = ClientFrame::Hello {
				protocol,
				build: build.into(),
				resume: None,
			};
			// Refused, and the browser is told that loading the page again helps.
			assert!(matches!(
				handshake(&server(), &mut greeted, hello),
				Step::Reply(ServerFrame::Rejected { reload: true, .. }, true)
			));
			assert!(!greeted);
		}
	}
}
