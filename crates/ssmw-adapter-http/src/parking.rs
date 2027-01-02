//! Reconnect grace: a browser tab's SQL Server connections outlive its WebSocket for a while.
//!
//! A socket dies for dull reasons — a proxy restart, a laptop lid, a train tunnel. Closing the tab's connections
//! with it rolls back every open transaction and drops every temp table. Instead the tab's [`Workspace`] is parked
//! under the token its last handshake handed out; a new socket that presents the token (and belongs to the same
//! user) gets it back as it was. Nobody coming for it within the grace period closes it.
//!
//! The server often learns late that a socket is dead (the browser already reconnected while the old TCP connection
//! still looks alive), so a token can also be claimed while its socket is attached: that socket is told to let go.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use ssmw_application::connections::Workspace;
use ssmw_domain::UserId;
use tokio::sync::Notify;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Parked workspaces one user may have; parking another closes the oldest.
const MAX_PARKED_PER_USER: usize = 4;
/// How long a claim waits for the socket that still holds the workspace to let go.
const HANDOVER: Duration = Duration::from_secs(5);

/// Who may claim a workspace: the user, in the sign-in session its socket was opened with (`None` when sign-in is
/// off). Another session of the same user doesn't qualify — and signing that session out ends what it left behind.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Owner {
	pub(crate) user: UserId,
	pub(crate) session: Option<String>,
}

struct Parked {
	workspace: Arc<Workspace>,
	owner: Owner,
	since: Instant,
}

/// A socket that holds a workspace.
struct Attached {
	owner: Owner,
	/// Fires to make that socket let go of its workspace.
	release: CancellationToken,
}

#[derive(Default)]
struct State {
	parked: HashMap<String, Parked>,
	attached: HashMap<String, Attached>,
}

pub(crate) struct Parking {
	grace: Duration,
	state: Mutex<State>,
	/// Something was parked (claims waiting for a handover look again).
	changed: Notify,
}

impl std::fmt::Debug for Parking {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let state = self.state();
		f.debug_struct("Parking")
			.field("grace", &self.grace)
			.field("parked", &state.parked.len())
			.field("attached", &state.attached.len())
			.finish_non_exhaustive()
	}
}

impl Parking {
	/// Tabs connected now, and lost ones that are waited for.
	pub(crate) fn counts(&self) -> (usize, usize) {
		let state = self.state();
		(state.attached.len(), state.parked.len())
	}

	/// `grace` zero: nothing is ever parked.
	pub(crate) fn new(grace: Duration) -> Arc<Self> {
		Arc::new(Self {
			grace,
			state: Mutex::new(State::default()),
			changed: Notify::new(),
		})
	}

	pub(crate) fn enabled(&self) -> bool {
		!self.grace.is_zero()
	}

	fn state(&self) -> std::sync::MutexGuard<'_, State> {
		self.state.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// A socket now holds a workspace under `token`. Returns what fires when another socket claims it.
	pub(crate) fn attach(&self, token: &str, owner: Owner) -> CancellationToken {
		let release = CancellationToken::new();
		self.state().attached.insert(
			token.to_owned(),
			Attached {
				owner,
				release: release.clone(),
			},
		);
		release
	}

	/// The socket holding `token` ended and keeps nothing. A claim waiting for it to let go stops waiting.
	pub(crate) fn detach(&self, token: &str) {
		self.state().attached.remove(token);
		self.changed.notify_waiters();
	}

	/// The socket holding `token` ended: keeps its workspace for whoever presents the token (and is its owner), and
	/// closes it after the grace period if nobody does. One step, so a claim never finds the token neither held nor
	/// parked in between.
	pub(crate) fn park(self: &Arc<Self>, token: String, workspace: Arc<Workspace>, owner: Owner) {
		let user = owner.user;
		let evicted = {
			let mut state = self.state();
			state.attached.remove(&token);
			let mine: Vec<(String, Instant)> = state
				.parked
				.iter()
				.filter(|(_, p)| p.owner.user == user)
				.map(|(t, p)| (t.clone(), p.since))
				.collect();
			let evicted = (mine.len() >= MAX_PARKED_PER_USER)
				.then(|| mine.into_iter().min_by_key(|(_, since)| *since))
				.flatten()
				.and_then(|(oldest, _)| state.parked.remove(&oldest));
			state.parked.insert(
				token.clone(),
				Parked {
					workspace: Arc::clone(&workspace),
					owner,
					since: Instant::now(),
				},
			);
			evicted
		};
		self.changed.notify_waiters();
		let parking = Arc::downgrade(self);
		// The timer must not keep a claimed workspace (or the registry) alive for the rest of the grace period.
		let parked = Arc::downgrade(&workspace);
		let grace = self.grace;
		drop(workspace);
		tokio::spawn(async move {
			if let Some(old) = evicted {
				old.workspace.close_all().await;
			}
			tokio::time::sleep(grace).await;
			let Some(parking) = parking.upgrade() else {
				return;
			};
			// Still the one parked then (not taken back, not parked again by a later socket)?
			let expired = {
				let mut state = parking.state();
				if state
					.parked
					.get(&token)
					.is_some_and(|p| std::ptr::eq(Arc::as_ptr(&p.workspace), Weak::as_ptr(&parked)))
				{
					state.parked.remove(&token)
				} else {
					None
				}
			};
			if let Some(expired) = expired {
				tracing::info!(
					user = %expired.workspace.user.username.as_str(),
					"no reconnect within the grace period; closing the tab's SQL Server connections"
				);
				expired.workspace.close_all().await;
			}
		});
	}

	/// Gives a workspace back to its owner when they present its token: parked, or still held by a socket that is
	/// then told to let go (the browser gave up on that socket before the server noticed). `None`: unknown token,
	/// someone else's, or the grace period is over — the page starts fresh.
	pub(crate) async fn claim(&self, token: &str, owner: &Owner) -> Option<Arc<Workspace>> {
		if !self.enabled() || token.is_empty() || token.len() > 128 {
			return None;
		}
		let deadline = Instant::now() + HANDOVER;
		loop {
			// Registered before looking, so a park between the look and the wait isn't missed.
			let changed = self.changed.notified();
			tokio::pin!(changed);
			changed.as_mut().enable();
			{
				let mut state = self.state();
				if let Some(parked) = state.parked.get(token) {
					if parked.owner != *owner {
						return None;
					}
					return state.parked.remove(token).map(|p| p.workspace);
				}
				match state.attached.get(token) {
					Some(held) if held.owner == *owner => held.release.cancel(),
					_ => return None,
				}
			}
			if tokio::time::timeout_at(deadline, changed).await.is_err() {
				return None;
			}
		}
	}

	/// Everything parked now, for a check of whether its owner may still have it: (token, owner, the user as the
	/// workspace knows them).
	pub(crate) fn parked(&self) -> Vec<(String, Owner, ssmw_domain::identity::User)> {
		self
			.state()
			.parked
			.iter()
			.map(|(token, p)| (token.clone(), p.owner.clone(), p.workspace.user.clone()))
			.collect()
	}

	/// Takes one parked workspace out (its owner's session ended), for the caller to close.
	pub(crate) fn take(&self, token: &str) -> Option<Arc<Workspace>> {
		self.state().parked.remove(token).map(|p| p.workspace)
	}

	/// A sign-in session ended (signed out): what it left parked is taken out, for the caller to close. Its live
	/// sockets end at their next session check.
	pub(crate) fn end_session(&self, session: &str) -> Vec<Arc<Workspace>> {
		let mut state = self.state();
		let tokens: Vec<String> = state
			.parked
			.iter()
			.filter(|(_, p)| p.owner.session.as_deref() == Some(session))
			.map(|(token, _)| token.clone())
			.collect();
		tokens
			.iter()
			.filter_map(|token| state.parked.remove(token))
			.map(|p| p.workspace)
			.collect()
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Id;
	use ssmw_domain::identity::{Role, User, Username};

	use super::*;

	fn user(n: u128) -> User {
		User {
			id: UserId(Id::from_u128(n)),
			username: Username::new(&format!("u{n}")).expect("name"),
			display_name: "U".into(),
			role: Role::Operator,
			disabled: false,
		}
	}

	/// User `n` in their sign-in session `s<n>`.
	fn owner(n: u128) -> Owner {
		Owner {
			user: user(n).id,
			session: Some(format!("s{n}")),
		}
	}

	fn workspace(n: u128) -> Arc<Workspace> {
		Arc::new(Workspace::new(user(n)))
	}

	#[tokio::test(start_paused = true)]
	async fn a_parked_workspace_goes_back_to_its_owner_once() {
		let parking = Parking::new(Duration::from_secs(300));
		let ws = workspace(1);
		parking.park("token".into(), Arc::clone(&ws), owner(1));
		// Not to another user, however they got the token; it stays parked for its owner.
		assert!(parking.claim("token", &owner(2)).await.is_none());
		// Nor to the same user signed in somewhere else.
		let elsewhere = Owner {
			session: Some("another session".into()),
			..owner(1)
		};
		assert!(parking.claim("token", &elsewhere).await.is_none());
		let back = parking.claim("token", &owner(1)).await.expect("its owner");
		assert!(Arc::ptr_eq(&back, &ws));
		assert!(parking.claim("token", &owner(1)).await.is_none(), "a token works once");
		assert!(parking.claim("never issued", &owner(1)).await.is_none());
	}

	#[tokio::test(start_paused = true)]
	async fn nobody_coming_within_the_grace_period_ends_it() {
		let parking = Parking::new(Duration::from_secs(300));
		parking.park("token".into(), workspace(1), owner(1));
		tokio::time::sleep(Duration::from_secs(299)).await;
		assert!(parking.state().parked.contains_key("token"));
		tokio::time::sleep(Duration::from_secs(2)).await;
		assert!(parking.claim("token", &owner(1)).await.is_none());
		assert!(parking.state().parked.is_empty());
	}

	#[tokio::test(start_paused = true)]
	async fn a_workspace_parked_again_is_not_closed_by_the_first_timer() {
		let parking = Parking::new(Duration::from_secs(300));
		let ws = workspace(1);
		parking.park("token".into(), Arc::clone(&ws), owner(1));
		tokio::time::sleep(Duration::from_secs(200)).await;
		let back = parking.claim("token", &owner(1)).await.expect("claimed");
		// The socket that took it is lost too, 50 s later, and parks it under its own token.
		tokio::time::sleep(Duration::from_secs(50)).await;
		parking.park("second".into(), back, owner(1));
		tokio::time::sleep(Duration::from_secs(100)).await;
		assert!(
			parking.state().parked.contains_key("second"),
			"350 s after the first park, 100 s after the second"
		);
	}

	#[tokio::test(start_paused = true)]
	async fn a_socket_that_still_holds_the_workspace_is_told_to_let_go() {
		let parking = Parking::new(Duration::from_secs(300));
		let ws = workspace(1);
		let release = parking.attach("token", owner(1));
		// Another user's claim doesn't even disturb it.
		assert!(parking.claim("token", &owner(2)).await.is_none());
		assert!(!release.is_cancelled());

		// The old socket's loop: lets go when asked, then parks what it held.
		let old_socket = {
			let (parking, ws) = (Arc::clone(&parking), Arc::clone(&ws));
			tokio::spawn(async move {
				release.cancelled().await;
				tokio::time::sleep(Duration::from_millis(50)).await;
				parking.park("token".into(), ws, owner(1));
			})
		};
		let back = parking.claim("token", &owner(1)).await.expect("handed over");
		assert!(Arc::ptr_eq(&back, &ws));
		old_socket.await.expect("old socket");
		assert!(
			parking.state().attached.is_empty(),
			"parking let go of the socket in the same step"
		);
	}

	#[tokio::test(start_paused = true)]
	async fn a_claim_stops_waiting_when_the_old_socket_keeps_nothing() {
		let parking = Parking::new(Duration::from_secs(300));
		let release = parking.attach("token", owner(1));
		let old_socket = {
			let parking = Arc::clone(&parking);
			tokio::spawn(async move {
				release.cancelled().await;
				// It had no connections worth keeping (or its page had said goodbye).
				parking.detach("token");
			})
		};
		let started = Instant::now();
		assert!(parking.claim("token", &owner(1)).await.is_none());
		assert!(
			started.elapsed() < Duration::from_secs(1),
			"told at once, not after the handover wait"
		);
		old_socket.await.expect("old socket");
	}

	#[tokio::test(start_paused = true)]
	async fn a_claim_gives_up_when_the_old_socket_never_lets_go() {
		let parking = Parking::new(Duration::from_secs(300));
		let _release = parking.attach("token", owner(1));
		let started = Instant::now();
		assert!(parking.claim("token", &owner(1)).await.is_none());
		assert!(started.elapsed() >= HANDOVER);
	}

	#[tokio::test(start_paused = true)]
	async fn signing_out_takes_what_that_session_left_parked() {
		let parking = Parking::new(Duration::from_secs(300));
		parking.park("a".into(), workspace(1), owner(1));
		parking.park("b".into(), workspace(1), owner(1));
		let elsewhere = Owner {
			session: Some("another session".into()),
			..owner(1)
		};
		parking.park("c".into(), workspace(1), elsewhere.clone());
		parking.park("d".into(), workspace(2), owner(2));
		assert_eq!(parking.end_session("s1").len(), 2);
		assert!(parking.claim("a", &owner(1)).await.is_none());
		// The same user's other session and other users keep theirs.
		assert!(parking.claim("c", &elsewhere).await.is_some());
		assert!(parking.claim("d", &owner(2)).await.is_some());
	}

	#[tokio::test(start_paused = true)]
	async fn the_oldest_parked_workspace_of_a_user_makes_room() {
		let parking = Parking::new(Duration::from_secs(300));
		for i in 0..=MAX_PARKED_PER_USER {
			parking.park(format!("t{i}"), workspace(1), owner(1));
			tokio::time::sleep(Duration::from_secs(1)).await;
		}
		parking.park("other".into(), workspace(2), owner(2));
		let state = parking.state();
		assert_eq!(state.parked.len(), MAX_PARKED_PER_USER + 1);
		assert!(!state.parked.contains_key("t0"), "the oldest of user 1 went");
		assert!(state.parked.contains_key("other"));
	}

	#[tokio::test(start_paused = true)]
	async fn a_claimed_workspace_is_not_kept_alive_by_its_old_timer() {
		let parking = Parking::new(Duration::from_secs(300));
		let ws = workspace(1);
		parking.park("token".into(), Arc::clone(&ws), owner(1));
		let back = parking.claim("token", &owner(1)).await.expect("claimed");
		drop(back);
		tokio::task::yield_now().await;
		assert_eq!(
			Arc::strong_count(&ws),
			1,
			"only this test holds it now, not the sleeping timer"
		);
	}

	#[tokio::test]
	async fn grace_zero_parks_nothing() {
		let parking = Parking::new(Duration::ZERO);
		assert!(!parking.enabled());
		assert!(parking.claim("token", &owner(1)).await.is_none());
	}
}
