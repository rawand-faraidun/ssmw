//! The door of a server that belongs to one app: only the app's own windows get in.
//!
//! The desktop app serves its screens on 127.0.0.1, which every program and every user of the computer can reach, and
//! whoever gets in can use the saved logins. So each window opens an address with a ticket that works once
//! ([`Door::ticket`]) and gets a cookie for it. Without that cookie nothing answers, not even the files of the screens.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

const COOKIE: &str = "ssmw_window";
const ENTER: &str = "/enter";

/// Tickets that nobody used. More than a few means something asks for windows that never open.
const MOST_TICKETS: usize = 8;

pub struct Door {
	/// `127.0.0.1:<port>`: what the app's windows put into `Host`.
	host: String,
	cookie: String,
	tickets: Mutex<Vec<String>>,
	random: fn() -> String,
}

impl std::fmt::Debug for Door {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Door").field("host", &self.host).finish_non_exhaustive()
	}
}

impl Door {
	/// `random` makes a text that can't be guessed: letters and digits, 128 bits or more.
	pub fn new(addr: SocketAddr, random: fn() -> String) -> Self {
		Self {
			host: addr.to_string(),
			cookie: random(),
			tickets: Mutex::default(),
			random,
		}
	}

	/// The address for one new window. It works once, so it is worth nothing to whoever finds it later.
	pub fn ticket(&self) -> String {
		let ticket = (self.random)();
		let address = format!("http://{}{ENTER}?ticket={ticket}", self.host);
		let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
		if tickets.len() == MOST_TICKETS {
			tickets.remove(0);
		}
		tickets.push(ticket);
		address
	}

	fn redeem(&self, ticket: &str) -> bool {
		let mut tickets = self.tickets.lock().unwrap_or_else(PoisonError::into_inner);
		let Some(at) = tickets.iter().position(|t| same(t, ticket)) else {
			return false;
		};
		tickets.remove(at);
		true
	}

	fn knows(&self, headers: &HeaderMap) -> bool {
		headers
			.get_all(header::COOKIE)
			.iter()
			.filter_map(|v| v.to_str().ok())
			.flat_map(|v| v.split(';'))
			.filter_map(|pair| pair.trim().split_once('='))
			.any(|(name, value)| name == COOKIE && same(value, &self.cookie))
	}

	/// The address must be the app's own, and so must the page that asks. The cookie alone isn't enough: to a browser
	/// every port of 127.0.0.1 is the same site.
	fn addressed(&self, headers: &HeaderMap) -> bool {
		let one = |name| {
			let mut values = headers.get_all(name).iter();
			(values.next(), values.next().is_some())
		};
		let host = matches!(one(header::HOST), (Some(host), false) if host.as_bytes() == self.host.as_bytes());
		let origin = match one(header::ORIGIN) {
			(None, _) => true,
			(Some(origin), false) => origin.as_bytes().strip_prefix(b"http://") == Some(self.host.as_bytes()),
			_ => false,
		};
		host && origin
	}
}

/// Takes the same time wherever the two differ.
pub(crate) fn same(a: &str, b: &str) -> bool {
	a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

/// In front of everything else the server does.
pub(crate) async fn guard(State(door): State<Arc<Door>>, request: Request, next: Next) -> Response {
	if !door.addressed(request.headers()) {
		return StatusCode::MISDIRECTED_REQUEST.into_response();
	}
	if request.uri().path() == ENTER {
		let ticket = request.uri().query().and_then(|q| q.strip_prefix("ticket="));
		return if request.method() == Method::GET && ticket.is_some_and(|t| door.redeem(t)) {
			let_in(&door)
		} else {
			StatusCode::FORBIDDEN.into_response()
		};
	}
	if !door.knows(request.headers()) {
		return (StatusCode::FORBIDDEN, "This SSMW belongs to the app that started it.").into_response();
	}
	next.run(request).await
}

fn let_in(door: &Door) -> Response {
	let mut res = StatusCode::SEE_OTHER.into_response();
	let headers = res.headers_mut();
	headers.insert(header::LOCATION, HeaderValue::from_static("/"));
	headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	let cookie = format!("{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict", door.cookie);
	if let Ok(cookie) = HeaderValue::from_str(&cookie) {
		headers.insert(header::SET_COOKIE, cookie);
	}
	res
}

#[cfg(test)]
mod tests {
	use super::same;

	#[test]
	fn compares_whole_texts() {
		assert!(same("abc", "abc"));
		assert!(!same("abc", "abx"));
		assert!(!same("abc", "ab"));
		assert!(!same("", "a"));
	}
}
