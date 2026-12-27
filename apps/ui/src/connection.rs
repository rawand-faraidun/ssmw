//! The browser's single WebSocket to the SSMW server: handshake, reconnect, and typed calls.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use futures_channel::oneshot;
use leptos::prelude::*;
use ssmw_domain::connection::OwnUser;
use ssmw_domain::query::QueryEvent;
use ssmw_protocol::{
	ApiError, Call, CallId, ClientFrame, ErrorKind, PROTOCOL_VERSION, Reply, ServerFrame, ServerInfo, decode, encode,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{BinaryType, MessageEvent, WebSocket};

use crate::ordering::InOrder;

/// Connection state shown in the status bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkState {
	Connecting,
	Connected(ServerInfo),
	/// The server refused us (e.g. protocol mismatch); reconnecting won't help.
	Rejected(String),
	Disconnected,
}

/// How often the page checks that its socket still answers.
const HEARTBEAT_MS: u64 = 10_000;
/// Silence after which the page asks the server something, to hear it answer.
const ASK_AFTER_MS: f64 = 9_000.0;
/// Silence after which the socket is given up: the network died without telling the browser (Wi-Fi, VPN, sleep).
/// The page reconnects; the server hands the tab's connections over to the new socket.
const DEAD_AFTER_MS: f64 = 25_000.0;

/// Reconnect delays in milliseconds (last one repeats).
const BACKOFF_MS: &[u64] = &[500, 1_000, 2_000, 5_000, 10_000];

type Pending = HashMap<CallId, oneshot::Sender<Result<Reply, ApiError>>>;
/// Receives a running call's progress events.
pub(crate) type OnEvent = Rc<dyn Fn(QueryEvent)>;

struct Inner {
	socket: Option<WebSocket>,
	ready: bool,
	attempt: usize,
	next_id: CallId,
	pending: Pending,
	listeners: HashMap<CallId, OnEvent>,
	/// Calls made before the handshake finished.
	queued: Vec<Vec<u8>>,
	/// Running reads by the screen that made them: their replies are released in request order, and when a screen
	/// closes its reads are cancelled.
	reads: InOrder<Result<Reply, ApiError>>,
	next_scope: u32,
	/// The shell is gone (signed out): no reconnecting.
	closed: bool,
	/// The token of the last `Welcome`: presented when reconnecting, to get this tab's SQL Server connections back.
	resume: Option<String>,
	/// A `Welcome` was received before (the next one is a reconnect).
	welcomed: bool,
	/// When the last frame arrived (`Date.now()`): a socket that stays silent although asked is dead.
	heard_at: f64,
	// Closures must outlive the socket callbacks.
	callbacks: Vec<Closure<dyn FnMut(JsValue)>>,
}

/// Shared handle, provided as context via [`use_link`].
#[derive(Clone)]
pub(crate) struct Link {
	pub(crate) state: ReadSignal<LinkState>,
	set_state: WriteSignal<LinkState>,
	/// Counts reconnects that found this tab's SQL Server connections gone (grace period over, server restarted):
	/// every connection and query id the page holds is dead.
	lost: RwSignal<u32>,
	/// Counts reconnects that got them back: ids are valid, but a window may have missed what its script did.
	resumed: RwSignal<u32>,
	/// How SQL Server recognizes the user of the computer SSMW runs on, where it can sign in as them.
	own_user: RwSignal<Option<OwnUser>>,
	inner: Rc<RefCell<Inner>>,
}

/// A `Copy + Send` handle to the link (the link itself is single-threaded), safe to capture in callbacks.
#[derive(Clone, Copy)]
pub(crate) struct Api {
	link: StoredValue<Link, LocalStorage>,
	/// The screen whose calls these are (0: the shell's own handle). See [`use_link`].
	scope: u32,
}

impl Api {
	pub(crate) fn new(link: Link) -> Self {
		Self {
			link: StoredValue::new_local(link),
			scope: 0,
		}
	}

	/// A handle for one screen: the reads it makes are cancelled together when it closes.
	fn for_screen(self) -> Self {
		let scope = self.link.with_value(Link::new_scope);
		Self { scope, ..self }
	}

	/// The screen is gone: nobody waits for its reads any more, so the server can stop them.
	fn leave(self) {
		let _ = self.link.try_with_value(|link| link.cancel_scope(self.scope));
	}

	/// Makes a call: any context's call enum (`BackupCall::Report { .. }`), or a [`Call`].
	pub(crate) async fn call(self, call: impl Into<Call>) -> Result<Reply, ApiError> {
		let link = self.link.get_value();
		link.call(call.into(), self.scope).await
	}

	/// Starts a call whose progress events go to `on_event`; `started` receives its id (for [`Api::cancel`]).
	pub(crate) async fn stream(
		self,
		call: impl Into<Call>,
		on_event: OnEvent,
		started: impl FnOnce(CallId),
	) -> Result<Reply, ApiError> {
		let link = self.link.get_value();
		let (id, rx) = link.send(call.into(), Some(on_event), self.scope);
		started(id);
		rx.await
			.unwrap_or_else(|_| Err(failure(t!("connection to the SSMW server was lost"))))
	}

	/// Asks the server to stop a running call.
	pub(crate) fn cancel(self, id: CallId) {
		self.link.with_value(|link| link.cancel(id));
	}

	pub(crate) fn state(self) -> ReadSignal<LinkState> {
		self.link.with_value(|l| l.state)
	}

	/// Changes when a reconnect found this tab's SQL Server connections gone: forget every id.
	pub(crate) fn lost(self) -> RwSignal<u32> {
		self.link.with_value(|l| l.lost)
	}

	/// Changes when a reconnect got them back: check what the windows missed.
	pub(crate) fn resumed(self) -> RwSignal<u32> {
		self.link.with_value(|l| l.resumed)
	}

	/// Closes the socket for good (the shell is being left, e.g. on sign-out): the server then closes this tab's
	/// SQL Server connections instead of keeping them for a page nobody looks at.
	pub(crate) fn shutdown(self) {
		let _ = self.link.try_with_value(Link::shutdown);
	}
}

/// The link, for the component that asks: reads it starts (the tree, reports, monitors) are cancelled when the
/// component goes away, so a closed tab doesn't leave a slow report running on the server. Calls that change
/// something are never cancelled this way.
pub(crate) fn use_link() -> Api {
	let api = use_context::<Api>().expect("link provided by the shell").for_screen();
	on_cleanup(move || api.leave());
	api
}

/// Set when SSMW can sign in to SQL Server as the user of the computer it runs on.
pub(crate) fn own_user() -> Option<OwnUser> {
	let api = use_context::<Api>().expect("link provided by the shell");
	api.link.with_value(|link| link.own_user.get_untracked())
}

/// Session-storage key remembering when this tab last reloaded itself.
const RELOADED_AT: &str = "ssmw.reloaded-at";
/// A second automatic reload within this time would be a loop (e.g. a proxy serving a stale page): stop and show
/// the reason instead.
const RELOAD_GUARD_MS: f64 = 60_000.0;

/// Reloads the page, unless it just did.
fn reload_once() {
	let now = js_sys::Date::now();
	let storage = window().session_storage().ok().flatten();
	let last = storage
		.as_ref()
		.and_then(|s| s.get_item(RELOADED_AT).ok().flatten())
		.and_then(|t| t.parse::<f64>().ok());
	if last.is_some_and(|t| now - t < RELOAD_GUARD_MS) {
		return;
	}
	if let Some(storage) = storage {
		let _ = storage.set_item(RELOADED_AT, &now.to_string());
	}
	let _ = window().location().reload();
}

fn failure(message: &str) -> ApiError {
	ApiError {
		kind: ErrorKind::Internal,
		message: message.to_owned(),
	}
}

impl Link {
	/// Opens the connection and keeps it alive.
	pub(crate) fn start() -> Self {
		let (state, set_state) = signal(LinkState::Connecting);
		let inner = Inner {
			socket: None,
			ready: false,
			attempt: 0,
			next_id: 1,
			pending: HashMap::new(),
			listeners: HashMap::new(),
			queued: Vec::new(),
			reads: InOrder::default(),
			next_scope: 1,
			closed: false,
			resume: None,
			welcomed: false,
			heard_at: 0.0,
			callbacks: Vec::new(),
		};
		let link = Self {
			state,
			set_state,
			lost: RwSignal::new(0),
			resumed: RwSignal::new(0),
			own_user: RwSignal::new(None),
			inner: Rc::new(RefCell::new(inner)),
		};
		link.connect();
		// A dead network often doesn't close the socket for minutes: listen for the server, and give up on silence.
		let heartbeat = link.clone();
		let _ = set_interval_with_handle(
			move || heartbeat.heartbeat(),
			std::time::Duration::from_millis(HEARTBEAT_MS),
		);
		// Closing or reloading the page: tell the server now, so it doesn't keep the connections for a reconnect.
		let bye = {
			let link = link.clone();
			Closure::<dyn FnMut(JsValue)>::new(move |_| link.bye())
		};
		let _ = window().add_event_listener_with_callback("pagehide", bye.as_ref().unchecked_ref());
		bye.forget();
		link
	}

	/// One heartbeat: after some silence ask the server for a sign of life; after too much, the socket is dead.
	fn heartbeat(&self) {
		let (ready, silent_for) = {
			let inner = self.inner.borrow();
			(inner.ready && !inner.closed, js_sys::Date::now() - inner.heard_at)
		};
		if !ready {
			return;
		}
		if silent_for >= DEAD_AFTER_MS {
			let socket = self.inner.borrow_mut().socket.take();
			if let Some(socket) = socket {
				socket.set_onclose(None);
				let _ = socket.close();
			}
			self.socket_lost();
		} else if silent_for >= ASK_AFTER_MS {
			// The reply (any frame) is the sign of life; nobody waits for it.
			drop(self.send(Call::Ping { nonce: 0 }, None, 0));
		}
	}

	/// The socket is gone: calls in flight fail, and the page reconnects (unless the server refused it).
	fn socket_lost(&self) {
		let pending: Pending = {
			let mut inner = self.inner.borrow_mut();
			inner.ready = false;
			inner.listeners.clear();
			inner.reads.clear();
			std::mem::take(&mut inner.pending)
		};
		for (_, tx) in pending {
			let _ = tx.send(Err(failure(t!("connection to the SSMW server was lost"))));
		}
		if !matches!(self.state.get_untracked(), LinkState::Rejected(_)) {
			self.set_state.set(LinkState::Disconnected);
			self.schedule_reconnect();
		}
	}

	/// Tells the server this page won't come back for its connections.
	fn bye(&self) {
		let inner = self.inner.borrow();
		if let (Some(socket), true, Ok(bytes)) = (&inner.socket, inner.ready, encode(&ClientFrame::Bye)) {
			let _ = socket.send_with_u8_array(&bytes);
		}
	}

	/// Sends a call and waits for its reply.
	pub(crate) async fn call(&self, call: Call, scope: u32) -> Result<Reply, ApiError> {
		let (_, rx) = self.send(call, None, scope);
		rx.await
			.unwrap_or_else(|_| Err(failure(t!("connection to the SSMW server was lost"))))
	}

	fn new_scope(&self) -> u32 {
		let mut inner = self.inner.borrow_mut();
		let scope = inner.next_scope;
		inner.next_scope = inner.next_scope.wrapping_add(1).max(1);
		scope
	}

	/// Cancels the reads a screen still has running.
	fn cancel_scope(&self, scope: u32) {
		let abandoned: Vec<_> = {
			let mut inner = self.inner.borrow_mut();
			let ids = inner.reads.forget_screen(scope);
			ids
				.into_iter()
				.filter_map(|id| {
					inner.listeners.remove(&id);
					if let (Some(socket), true, Ok(bytes)) = (&inner.socket, inner.ready, encode(&ClientFrame::Cancel { id })) {
						let _ = socket.send_with_u8_array(&bytes);
					}
					inner.pending.remove(&id)
				})
				.collect()
		};
		for tx in abandoned {
			let _ = tx.send(Err(ApiError {
				kind: ErrorKind::Cancelled,
				message: "cancelled".into(),
			}));
		}
	}

	fn send(
		&self,
		call: Call,
		on_event: Option<OnEvent>,
		scope: u32,
	) -> (CallId, oneshot::Receiver<Result<Reply, ApiError>>) {
		let (tx, rx) = oneshot::channel();
		let mut inner = self.inner.borrow_mut();
		let id = inner.next_id;
		inner.next_id = inner.next_id.wrapping_add(1).max(1);
		if scope != 0 && call.read_only() {
			inner.reads.track(id, scope, call.kind());
		}
		let Ok(bytes) = encode(&ClientFrame::Call { id, call }) else {
			let _ = tx.send(Err(failure(t!("could not encode request"))));
			return (id, rx);
		};
		inner.pending.insert(id, tx);
		if let Some(on_event) = on_event {
			inner.listeners.insert(id, on_event);
		}
		match (&inner.socket, inner.ready) {
			(Some(socket), true) => {
				let _ = socket.send_with_u8_array(&bytes);
			}
			_ => inner.queued.push(bytes),
		}
		(id, rx)
	}

	fn cancel(&self, id: CallId) {
		let inner = self.inner.borrow();
		if let (Some(socket), true, Ok(bytes)) = (&inner.socket, inner.ready, encode(&ClientFrame::Cancel { id })) {
			let _ = socket.send_with_u8_array(&bytes);
		}
	}

	fn shutdown(&self) {
		self.bye();
		let mut inner = self.inner.borrow_mut();
		inner.closed = true;
		inner.ready = false;
		inner.pending.clear();
		inner.listeners.clear();
		inner.reads.clear();
		inner.queued.clear();
		if let Some(socket) = inner.socket.take() {
			socket.set_onopen(None);
			socket.set_onmessage(None);
			socket.set_onclose(None);
			let _ = socket.close();
		}
		inner.callbacks.clear();
	}

	fn url() -> String {
		let location = window().location();
		let scheme = if location.protocol().as_deref() == Ok("https:") {
			"wss"
		} else {
			"ws"
		};
		let host = location.host().unwrap_or_default();
		format!("{scheme}://{host}/ws")
	}

	fn connect(&self) {
		if self.inner.borrow().closed {
			return;
		}
		self.set_state.set(LinkState::Connecting);
		let Ok(socket) = WebSocket::new(&Self::url()) else {
			self.schedule_reconnect();
			return;
		};
		socket.set_binary_type(BinaryType::Arraybuffer);

		let on_open = {
			let (socket, link) = (socket.clone(), self.clone());
			Closure::<dyn FnMut(JsValue)>::new(move |_| {
				let hello = ClientFrame::Hello {
					protocol: PROTOCOL_VERSION,
					build: crate::BUILD.to_owned(),
					resume: link.inner.borrow().resume.clone(),
				};
				if let Ok(bytes) = encode(&hello) {
					let _ = socket.send_with_u8_array(&bytes);
				}
			})
		};
		let on_message = {
			let link = self.clone();
			Closure::<dyn FnMut(JsValue)>::new(move |event: JsValue| {
				let Ok(event) = event.dyn_into::<MessageEvent>() else {
					return;
				};
				let Ok(buffer) = event.data().dyn_into::<js_sys::ArrayBuffer>() else {
					return;
				};
				let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
				link.inner.borrow_mut().heard_at = js_sys::Date::now();
				if let Ok(frame) = decode::<ServerFrame>(&bytes) {
					link.on_frame(frame);
				}
			})
		};
		let on_close = {
			let link = self.clone();
			Closure::<dyn FnMut(JsValue)>::new(move |_| link.socket_lost())
		};
		socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
		socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
		socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));

		let mut inner = self.inner.borrow_mut();
		if let Some(old) = inner.socket.replace(socket) {
			old.set_onclose(None);
			let _ = old.close();
		}
		inner.callbacks = vec![on_open, on_message, on_close];
	}

	fn on_frame(&self, frame: ServerFrame) {
		match frame {
			ServerFrame::Welcome {
				server,
				resume,
				resumed,
				..
			} => {
				let mut inner = self.inner.borrow_mut();
				inner.attempt = 0;
				inner.ready = true;
				inner.heard_at = js_sys::Date::now();
				inner.resume = Some(resume);
				let reconnect = std::mem::replace(&mut inner.welcomed, true);
				let queued = std::mem::take(&mut inner.queued);
				if let Some(socket) = &inner.socket {
					for bytes in queued {
						let _ = socket.send_with_u8_array(&bytes);
					}
				}
				drop(inner);
				self.own_user.set(server.own_user);
				self.set_state.set(LinkState::Connected(server));
				if reconnect && resumed {
					self.resumed.update(|n| *n += 1);
				} else if reconnect {
					self.lost.update(|n| *n += 1);
				}
			}
			ServerFrame::Rejected { reason, reload } => {
				self.set_state.set(LinkState::Rejected(reason));
				// Another build of SSMW answers now (it was upgraded), or the session ended: this page can't go on,
				// a fresh one can. Scripts in open windows come back from their drafts.
				if reload {
					// A moment later: the shell first forgets its open servers, so leaving isn't questioned.
					set_timeout(reload_once, std::time::Duration::from_millis(100));
				}
			}
			ServerFrame::Reply { id, result } => {
				// A screen's replies to the same kind of read are handed over in the order it asked (see `ordering`).
				let ready: Vec<_> = {
					let mut inner = self.inner.borrow_mut();
					inner.listeners.remove(&id);
					inner
						.reads
						.arrived(id, result)
						.into_iter()
						.filter_map(|(id, result)| Some((inner.pending.remove(&id)?, result)))
						.collect()
				};
				for (tx, result) in ready {
					let _ = tx.send(result);
				}
			}
			ServerFrame::Event { id, event } => {
				// Clone the listener out first: it may update signals that make calls on this link.
				let listener = self.inner.borrow().listeners.get(&id).cloned();
				if let Some(listener) = listener {
					listener(event);
				}
			}
		}
	}

	fn schedule_reconnect(&self) {
		let delay = {
			let mut inner = self.inner.borrow_mut();
			let delay = BACKOFF_MS[inner.attempt.min(BACKOFF_MS.len() - 1)];
			inner.attempt += 1;
			delay
		};
		let link = self.clone();
		set_timeout(move || link.connect(), std::time::Duration::from_millis(delay));
	}
}
