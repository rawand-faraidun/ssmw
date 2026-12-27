//! The connections SSMW itself uses on an open server: Object Explorer, completion metadata, monitors, reports,
//! logs. A small pool, so a slow report doesn't freeze the tree, and self-healing: a session that broke, or whose
//! call was abandoned half-way (deadline, cancel), is thrown away and the next call opens a fresh one.
//!
//! Query windows don't use it: each has its own connection, like in SSMS.
//!
//! On Azure SQL Database a connection only reaches the database it logged in to (no `USE`, no `[db].sys.…` hop), so
//! there the pool hands out sessions per database: a call about another database gets a session connected to it.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;

use crate::ports::{ConnectRequest, SqlSession, SqlSessionFactory};
use crate::{Error, Result};

/// Sessions per open server: the one it connected with, plus two opened when the others are busy.
pub const POOL_SIZE: usize = 3;

/// An extra session nobody used for this long is closed (one always stays).
const IDLE: Duration = Duration::from_secs(60);

/// A database the login couldn't open is answered from memory for this long instead of logging in again (failed
/// logins from SSMW's one address could get it throttled by Azure SQL).
const FAILED: Duration = Duration::from_secs(60);

type Idle = (Box<dyn SqlSession>, Instant);

struct Inner {
	factory: Arc<dyn SqlSessionFactory>,
	request: Arc<ConnectRequest>,
	/// Sessions not in use, least recently used first.
	idle: Mutex<Vec<Idle>>,
	/// One permit per session that may be out; closed with the pool.
	slots: Arc<Semaphore>,
	/// Sessions are tied to their database (Azure SQL Database).
	per_database: bool,
	/// The database the server was connected to: where server-level calls go when sessions are per database.
	home: String,
	/// Databases that recently couldn't be opened, with when and why.
	failed: Mutex<Vec<(String, Instant, String)>>,
}

impl Inner {
	fn idle(&self) -> std::sync::MutexGuard<'_, Vec<Idle>> {
		self.idle.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// The error of a recent failed attempt to open `database`, if there was one.
	fn recently_failed(&self, database: &str) -> Result<()> {
		let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
		failed.retain(|(_, at, _)| at.elapsed() < FAILED);
		match failed.iter().find(|(db, _, _)| db.eq_ignore_ascii_case(database)) {
			Some((_, _, why)) => Err(Error::Connection(why.clone())),
			None => Ok(()),
		}
	}

	fn failed_now(&self, database: &str, err: &Error) {
		let mut failed = self.failed.lock().unwrap_or_else(PoisonError::into_inner);
		failed.retain(|(db, at, _)| at.elapsed() < FAILED && !db.eq_ignore_ascii_case(database));
		// A bounded list: names come from the browser.
		if failed.len() >= 32 {
			failed.remove(0);
		}
		failed.push((database.to_owned(), Instant::now(), err.to_string()));
	}

	/// Takes out the extra sessions that have been idle for [`IDLE`].
	fn stale(&self) -> Vec<Box<dyn SqlSession>> {
		let mut idle = self.idle();
		let mut stale = Vec::new();
		// The most recently used session is last and always stays.
		while idle.len() > 1 && idle[0].1.elapsed() >= IDLE {
			stale.push(idle.remove(0).0);
		}
		stale
	}
}

/// The sessions of one open server.
pub struct SessionPool(Arc<Inner>);

impl std::fmt::Debug for SessionPool {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("SessionPool")
			.field("idle", &self.0.idle().len())
			.field("free", &self.0.slots.available_permits())
			.finish()
	}
}

impl SessionPool {
	/// A pool around the session the server was connected with; more are opened the same way.
	/// `per_database`: a session reaches only its own database (Azure SQL Database).
	pub(crate) fn new(
		factory: Arc<dyn SqlSessionFactory>,
		request: Arc<ConnectRequest>,
		first: Box<dyn SqlSession>,
		per_database: bool,
	) -> Self {
		Self(Arc::new(Inner {
			factory,
			request,
			home: first.database(),
			idle: Mutex::new(vec![(first, Instant::now())]),
			slots: Arc::new(Semaphore::new(POOL_SIZE)),
			per_database,
			failed: Mutex::new(Vec::new()),
		}))
	}

	/// How the server was connected; query windows open their own connections the same way.
	pub(crate) fn request(&self) -> &Arc<ConnectRequest> {
		&self.0.request
	}

	/// A session for one call: an idle one, or a new connection when all are busy and fewer than [`POOL_SIZE`] are
	/// out. Waits when all of them are out — callers bound that wait with their deadline.
	///
	/// # Errors
	/// [`Error::Connection`] when the server was disconnected meanwhile or can't be reached any more.
	pub async fn acquire(&self) -> Result<Pooled> {
		self.acquire_in(None).await
	}

	/// Like [`Self::acquire`], for a call about `database`. Where sessions are tied to their database (Azure SQL
	/// Database) it is a session connected to that database — an idle one, or a new connection, closing the least
	/// recently used idle session when the pool is full. Elsewhere any session does: SSMW's queries reach other
	/// databases by themselves.
	///
	/// # Errors
	/// As [`Self::acquire`]; [`Error::Invalid`] for a name that can't be a database; [`Error::Connection`] when the
	/// login can't open `database` (remembered for a minute).
	pub async fn acquire_in(&self, database: Option<&str>) -> Result<Pooled> {
		let database = database.filter(|d| !d.is_empty());
		if let Some(name) = database {
			crate::queries::check_database(name)?;
		}
		let slot = Arc::clone(&self.0.slots)
			.acquire_owned()
			.await
			.map_err(|_| Error::Connection("this server was disconnected".into()))?;
		let wanted = self.0.per_database.then(|| database.unwrap_or(&self.0.home));
		let found = {
			let mut idle = self.0.idle();
			idle.retain(|(s, _)| !s.is_broken());
			// The most recently used one that fits: the others get to age out.
			idle
				.iter()
				.rposition(|(s, _)| wanted.is_none_or(|db| s.database().eq_ignore_ascii_case(db)))
				.map(|i| idle.remove(i).0)
		};
		let session = if let Some(session) = found {
			session
		} else {
			let mut request = (*self.0.request).clone();
			if let Some(db) = wanted {
				self.0.recently_failed(db)?;
				request.database = Some(db.to_owned());
			}
			let session = match self.0.factory.open(request).await {
				Ok(session) => session,
				Err(err) => {
					if let Some(db) = wanted {
						self.0.failed_now(db, &err);
					}
					return Err(err);
				}
			};
			// Sessions out (this one included) plus idle ones stay within the pool's size: the least recently used
			// idle ones make room, once the new one is there.
			let surplus: Vec<Box<dyn SqlSession>> = {
				let mut idle = self.0.idle();
				let out = POOL_SIZE - self.0.slots.available_permits();
				let over = (out + idle.len()).saturating_sub(POOL_SIZE);
				idle.drain(..over).map(|(s, _)| s).collect()
			};
			for stale in surplus {
				stale.close().await;
			}
			session
		};
		Ok(Pooled {
			session: Some(session),
			pool: Arc::clone(&self.0),
			_slot: slot,
		})
	}

	/// Closes the idle sessions and refuses new calls; sessions still out close when their calls end.
	pub(crate) async fn close(&self) {
		self.0.slots.close();
		let idle: Vec<Idle> = std::mem::take(&mut *self.0.idle());
		for (session, _) in idle {
			session.close().await;
		}
	}
}

/// A session taken from the pool; goes back when dropped — unless it broke or its call was abandoned half-way, in
/// which case it is closed (SQL Server then stops whatever it was still running).
pub struct Pooled {
	session: Option<Box<dyn SqlSession>>,
	pool: Arc<Inner>,
	_slot: OwnedSemaphorePermit,
}

impl Pooled {
	/// Closes the session instead of handing it back: after a call that may have left it changed (acting as another
	/// user), nobody else gets it. Its slot frees as usual.
	pub fn discard(mut self) {
		drop(self.session.take());
	}
}

impl std::fmt::Debug for Pooled {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Pooled")
	}
}

impl Deref for Pooled {
	type Target = dyn SqlSession;

	fn deref(&self) -> &Self::Target {
		self.session.as_deref().expect("held until dropped")
	}
}

impl DerefMut for Pooled {
	fn deref_mut(&mut self) -> &mut Self::Target {
		self.session.as_deref_mut().expect("held until dropped")
	}
}

impl Drop for Pooled {
	fn drop(&mut self) {
		let Some(mut session) = self.session.take() else {
			return;
		};
		if session.is_broken() || self.pool.slots.is_closed() || !session.recycle() {
			// Dropping the connection is what cancels an abandoned call on the server.
			return;
		}
		let extras = {
			let mut idle = self.pool.idle();
			idle.push((session, Instant::now()));
			idle.len() > 1
		};
		// Extras are closed once nobody has needed them for a while.
		if extras && let Ok(runtime) = tokio::runtime::Handle::try_current() {
			let pool = Arc::downgrade(&self.pool);
			runtime.spawn(async move {
				tokio::time::sleep(IDLE + Duration::from_secs(1)).await;
				let Some(pool) = pool.upgrade() else {
					return;
				};
				for session in pool.stale() {
					session.close().await;
				}
			});
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

	use async_trait::async_trait;
	use ssmw_domain::ServerAddress;
	use ssmw_domain::connection::ConnectionOptions;
	use ssmw_domain::server::ServerInfo;
	use tokio_util::sync::CancellationToken;

	use super::*;
	use crate::ports::{BatchOutcome, QuerySink, Rows, ServerSession, SqlCredential, SqlParam};

	/// Counts what the pool does with its sessions.
	#[derive(Default)]
	struct Counters {
		opened: AtomicUsize,
		closed: AtomicUsize,
		dropped: AtomicUsize,
		refused: AtomicUsize,
	}

	struct Counted {
		counters: Arc<Counters>,
		broken: Arc<AtomicBool>,
		/// Like the real adapter: a call that never finished leaves the session unusable.
		in_flight: bool,
		in_transaction: bool,
		database: String,
	}

	impl Drop for Counted {
		fn drop(&mut self) {
			self.counters.dropped.fetch_add(1, Ordering::SeqCst);
		}
	}

	#[async_trait]
	impl SqlSession for Counted {
		async fn query(&mut self, sql: &str, _params: &[(&str, SqlParam)], _max_rows: usize) -> Result<Vec<Rows>> {
			self.in_flight = true;
			if sql == "WAITFOR" {
				std::future::pending::<()>().await;
			}
			self.in_transaction |= sql == "BEGIN TRANSACTION";
			self.in_flight = false;
			Ok(Vec::new())
		}

		async fn server_info(&mut self) -> Result<ServerInfo> {
			Err(Error::Internal("not used".into()))
		}

		async fn execute(
			&mut self,
			_sql: &str,
			_max_rows: u64,
			_cancel: &CancellationToken,
			_sink: &mut dyn QuerySink,
		) -> Result<BatchOutcome> {
			Ok(BatchOutcome::default())
		}

		async fn prepare_query_window(&mut self) -> Result<ServerSession> {
			Err(Error::Internal("not used".into()))
		}

		async fn open_transactions(&mut self) -> Result<Option<u32>> {
			Ok(None)
		}

		async fn kill(&mut self, _target: &ServerSession) -> Result<bool> {
			Ok(false)
		}

		fn database(&self) -> String {
			self.database.clone()
		}

		fn is_broken(&self) -> bool {
			self.in_flight || self.broken.load(Ordering::SeqCst)
		}

		fn recycle(&mut self) -> bool {
			!self.in_transaction
		}

		async fn close(self: Box<Self>) {
			self.counters.closed.fetch_add(1, Ordering::SeqCst);
		}
	}

	struct Factory {
		counters: Arc<Counters>,
		broken: Arc<AtomicBool>,
	}

	#[async_trait]
	impl SqlSessionFactory for Factory {
		async fn open(&self, request: ConnectRequest) -> Result<Box<dyn SqlSession>> {
			if request.database.as_deref() == Some("gone") {
				self.counters.refused.fetch_add(1, Ordering::SeqCst);
				return Err(Error::Connection("Cannot open database \"gone\"".into()));
			}
			self.counters.opened.fetch_add(1, Ordering::SeqCst);
			Ok(Box::new(Counted {
				counters: Arc::clone(&self.counters),
				broken: Arc::clone(&self.broken),
				in_flight: false,
				in_transaction: false,
				database: request.database.unwrap_or_else(|| "master".into()),
			}))
		}
	}

	async fn pool() -> (SessionPool, Arc<Counters>, Arc<AtomicBool>) {
		pool_of(false).await
	}

	async fn pool_of(per_database: bool) -> (SessionPool, Arc<Counters>, Arc<AtomicBool>) {
		let counters = Arc::new(Counters::default());
		let broken = Arc::new(AtomicBool::new(false));
		let factory = Arc::new(Factory {
			counters: Arc::clone(&counters),
			broken: Arc::clone(&broken),
		});
		let request = ConnectRequest {
			address: ServerAddress::parse("sql01").expect("address"),
			options: ConnectionOptions::default(),
			credential: SqlCredential::AccessToken("t".into()),
			database: None,
		};
		let first = factory.open(request.clone()).await.expect("first");
		(
			SessionPool::new(factory, Arc::new(request), first, per_database),
			counters,
			broken,
		)
	}

	fn opened(counters: &Counters) -> usize {
		counters.opened.load(Ordering::SeqCst)
	}

	#[tokio::test]
	async fn one_session_serves_calls_that_follow_each_other() {
		let (pool, counters, _) = pool().await;
		for _ in 0..5 {
			let mut session = pool.acquire().await.expect("acquire");
			session.query("SELECT 1", &[], 1).await.expect("query");
		}
		assert_eq!(opened(&counters), 1);
	}

	#[tokio::test]
	async fn busy_sessions_make_the_pool_grow_up_to_its_size_and_then_wait() {
		let (pool, counters, _) = pool().await;
		let a = pool.acquire().await.expect("a");
		let b = pool.acquire().await.expect("b");
		let c = pool.acquire().await.expect("c");
		assert_eq!(opened(&counters), POOL_SIZE);
		// A fourth call waits for one of them.
		let waiting = tokio::time::timeout(Duration::from_millis(30), pool.acquire()).await;
		assert!(waiting.is_err(), "the pool is full");
		drop(b);
		let d = pool.acquire().await.expect("a returned session");
		assert_eq!(opened(&counters), POOL_SIZE, "reused, not reopened");
		drop((a, c, d));
	}

	#[tokio::test]
	async fn an_abandoned_call_costs_its_session_not_the_pool() {
		let (pool, counters, _) = pool().await;
		{
			let mut session = pool.acquire().await.expect("acquire");
			// A deadline or a cancel drops the call half-way.
			let abandoned = tokio::time::timeout(Duration::from_millis(20), session.query("WAITFOR", &[], 1)).await;
			assert!(abandoned.is_err());
		}
		assert_eq!(
			counters.dropped.load(Ordering::SeqCst),
			1,
			"closed, so the server stops it"
		);
		let mut session = pool.acquire().await.expect("a fresh one");
		session.query("SELECT 1", &[], 1).await.expect("works");
		assert_eq!(opened(&counters), 2);
	}

	#[tokio::test]
	async fn a_session_that_cant_be_made_as_new_is_closed() {
		let (pool, counters, _) = pool().await;
		let mut session = pool.acquire().await.expect("acquire");
		session.query("BEGIN TRANSACTION", &[], 1).await.expect("begin");
		drop(session);
		assert_eq!(counters.dropped.load(Ordering::SeqCst), 1);
		drop(pool.acquire().await.expect("a fresh one"));
		assert_eq!(opened(&counters), 2);
	}

	#[tokio::test]
	async fn sessions_are_per_database_only_where_they_must_be() {
		let (pool, counters, _) = pool().await;
		let session = pool.acquire_in(Some("sales")).await.expect("any session");
		assert_eq!(session.database(), "master");
		drop(session);
		assert_eq!(opened(&counters), 1);

		let (pool, counters, _) = pool_of(true).await;
		let session = pool.acquire_in(Some("sales")).await.expect("sales");
		assert_eq!(session.database(), "sales");
		drop(session);
		let again = pool.acquire_in(Some("SALES")).await.expect("sales again");
		assert_eq!(again.database(), "sales");
		drop(again);
		assert_eq!(opened(&counters), 2, "reused");
		// Server-level calls go to the database the server was connected to.
		let home = pool.acquire().await.expect("home");
		assert_eq!(home.database(), "master");
		drop(home);
		// More databases than the pool holds: the least recently used idle session makes room.
		for db in ["hr", "ops", "web"] {
			drop(pool.acquire_in(Some(db)).await.expect(db));
		}
		let opened_now = opened(&counters);
		let closed = counters.closed.load(Ordering::SeqCst);
		assert_eq!(opened_now - closed, POOL_SIZE, "never more than the pool's size");
	}

	#[tokio::test(start_paused = true)]
	async fn a_database_that_cant_be_opened_is_remembered_and_costs_no_session() {
		let (pool, counters, _) = pool_of(true).await;
		drop(pool.acquire_in(Some("hr")).await.expect("hr"));
		drop(pool.acquire_in(Some("ops")).await.expect("ops"));
		let closed = counters.closed.load(Ordering::SeqCst);
		for _ in 0..3 {
			assert!(matches!(pool.acquire_in(Some("gone")).await, Err(Error::Connection(_))));
		}
		assert_eq!(
			counters.refused.load(Ordering::SeqCst),
			1,
			"one login, then from memory"
		);
		assert_eq!(
			counters.closed.load(Ordering::SeqCst),
			closed,
			"no session closed for it"
		);
		tokio::time::sleep(FAILED + Duration::from_secs(1)).await;
		assert!(pool.acquire_in(Some("gone")).await.is_err());
		assert_eq!(counters.refused.load(Ordering::SeqCst), 2, "tried again later");
		assert!(matches!(
			pool.acquire_in(Some(&"x".repeat(129))).await,
			Err(Error::Invalid(_))
		));
	}

	#[tokio::test]
	async fn broken_sessions_are_replaced() {
		let (pool, counters, broken) = pool().await;
		drop(pool.acquire().await.expect("acquire"));
		// The network dropped while it sat idle.
		broken.store(true, Ordering::SeqCst);
		let reopened = tokio::time::timeout(Duration::from_millis(100), pool.acquire()).await;
		assert!(reopened.expect("no wait").is_ok());
		assert_eq!(opened(&counters), 2);
		broken.store(false, Ordering::SeqCst);
	}

	#[tokio::test(start_paused = true)]
	async fn extra_sessions_close_after_a_minute_idle_and_one_stays() {
		let (pool, counters, _) = pool().await;
		let a = pool.acquire().await.expect("a");
		let b = pool.acquire().await.expect("b");
		let c = pool.acquire().await.expect("c");
		drop((a, b, c));
		tokio::time::sleep(IDLE + Duration::from_secs(5)).await;
		assert_eq!(counters.closed.load(Ordering::SeqCst), POOL_SIZE - 1);
		drop(pool.acquire().await.expect("the one that stays"));
		assert_eq!(opened(&counters), POOL_SIZE, "no reconnect for the next call");
	}

	#[tokio::test]
	async fn a_closed_pool_closes_its_sessions_and_refuses_calls() {
		let (pool, counters, _) = pool().await;
		let out = pool.acquire().await.expect("out during close");
		drop(pool.acquire().await.expect("idle one"));
		pool.close().await;
		assert_eq!(counters.closed.load(Ordering::SeqCst), 1, "the idle session");
		assert!(matches!(pool.acquire().await, Err(Error::Connection(_))));
		drop(out);
		assert_eq!(
			counters.dropped.load(Ordering::SeqCst),
			2,
			"the one that was out isn't kept"
		);
	}
}
