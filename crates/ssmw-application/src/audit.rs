//! The audit trail (`SSMW_AUDIT`): what SSMW logs under the `audit` target, and (at `all`) every script run, kept in
//! SSMW's database for administrators to read and export.
//!
//! An audit event is a `tracing` event with target [`TARGET`]; its fields are the record:
//!
//! - the message is the action (`"account created"`, `"{action}: refused"`) — keep it short and stable, it is what
//!   administrators search for;
//! - `user` is the SSMW user who acted (`console` for `ssmw admin`, `-` for nobody);
//! - WARN and ERROR mark a refused or failed action;
//! - every other field goes into the details as `name=value`. Never a secret: passwords, tokens and script texts stay
//!   out (scripts are recorded through [`AuditRecorder::statement`], sealed).
//!
//! The composition root's tracing layer hands these events to the [`AuditRecorder`].
//!
//! Recording never waits on the disk: entries go through a bounded queue to one writer task, which also drops the
//! entries older than the retention. A full queue drops entries (and says so in the log) rather than slowing SSMW.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ssmw_domain::audit::{AuditLevel, AuditPage, AuditRecord};
use ssmw_domain::identity::{Permission, User};
use ssmw_domain::query::clip;
use ssmw_domain::{Id, Timestamp};
use tokio::sync::{mpsc, oneshot};

use crate::ports::{AuditEntry, AuditQuery, AuditTrail, Clock, IdGenerator, SealedKind, SecretVault, StoredAudit};
use crate::vault_key::context;
use crate::{Error, Result};

/// The `tracing` target of audit events.
pub const TARGET: &str = "audit";

/// Entries waiting for the writer, at most.
const QUEUE: usize = 4096;
/// Entries written in one transaction, at most.
const BATCH: usize = 256;
/// Records in one page of the viewer.
pub const PAGE: u32 = 200;
/// Longest user name, action and details kept (they can come from outside, e.g. a refused sign-in's name).
const MAX_FIELD: usize = 2000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

enum Message {
	Entry(AuditEntry),
	Flush(oneshot::Sender<()>),
}

/// What the recorder needs.
pub struct AuditDeps {
	pub trail: Arc<dyn AuditTrail>,
	pub vault: Arc<dyn SecretVault>,
	pub clock: Arc<dyn Clock>,
	pub ids: Arc<dyn IdGenerator>,
}

impl std::fmt::Debug for AuditDeps {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AuditDeps").finish_non_exhaustive()
	}
}

/// Entries of nobody signed in (`user` `-`: refused sign-ins, refused requests) kept one by one per minute; the rest
/// of that minute is counted into one entry. Anyone can cause those, so they mustn't fill the disk or the queue.
const ANONYMOUS_PER_MINUTE: u32 = 60;
const MINUTE_MS: i64 = 60_000;
/// Entries kept at most, whatever their age (the oldest go first).
pub const MAX_ENTRIES: u64 = 1_000_000;

/// This minute's entries of nobody signed in.
#[derive(Debug, Default)]
struct Anonymous {
	since: i64,
	kept: u32,
	counted: u64,
}

/// Records actions into the trail. Cheap to clone.
#[derive(Clone)]
pub struct AuditRecorder {
	queue: mpsc::Sender<Message>,
	level: AuditLevel,
	vault: Arc<dyn SecretVault>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
	dropped: Arc<AtomicU64>,
	anonymous: Arc<Mutex<Anonymous>>,
}

impl std::fmt::Debug for AuditRecorder {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AuditRecorder")
			.field("level", &self.level)
			.finish_non_exhaustive()
	}
}

impl AuditRecorder {
	/// Starts the writer on the current Tokio runtime. `keep_days` 0 keeps entries for good (up to [`MAX_ENTRIES`]).
	pub fn start(deps: AuditDeps, level: AuditLevel, keep_days: u32) -> Self {
		let (queue, inbox) = mpsc::channel(QUEUE);
		let dropped = Arc::new(AtomicU64::new(0));
		tokio::spawn(write(
			Writer {
				trail: Arc::clone(&deps.trail),
				clock: Arc::clone(&deps.clock),
				ids: Arc::clone(&deps.ids),
				keep_days,
				dropped: Arc::clone(&dropped),
			},
			inbox,
		));
		Self {
			queue,
			level,
			vault: deps.vault,
			clock: deps.clock,
			ids: deps.ids,
			dropped,
			anonymous: Arc::default(),
		}
	}

	pub const fn level(&self) -> AuditLevel {
		self.level
	}

	/// An action (at `admin` and `all`). `user` `-`: nobody signed in.
	pub fn event(&self, user: &str, action: &str, refused: bool, details: &str) {
		if self.level == AuditLevel::Off || (user == "-" && !self.anonymous_kept()) {
			return;
		}
		self.push(AuditEntry {
			id: self.ids.new_id(),
			at: self.clock.now(),
			user: field(user),
			action: field(action),
			refused,
			details: field(details),
			statement: None,
		});
	}

	/// Whether an entry of nobody signed in is kept on its own (otherwise it is counted).
	fn anonymous_kept(&self) -> bool {
		let now = self.clock.now().0;
		let Ok(mut a) = self.anonymous.lock() else {
			return false;
		};
		if now - a.since >= MINUTE_MS {
			let counted = std::mem::take(&mut a.counted);
			*a = Anonymous {
				since: now,
				..Anonymous::default()
			};
			drop(a);
			self.anonymous_summary(counted);
			return self.anonymous_kept();
		}
		if a.kept < ANONYMOUS_PER_MINUTE {
			a.kept += 1;
			true
		} else {
			a.counted += 1;
			false
		}
	}

	fn anonymous_summary(&self, counted: u64) {
		if counted > 0 {
			self.push(AuditEntry {
				id: self.ids.new_id(),
				at: self.clock.now(),
				user: "-".into(),
				action: "more refusals of nobody signed in, counted".into(),
				refused: true,
				details: format!("count={counted} per_minute_kept={ANONYMOUS_PER_MINUTE}"),
				statement: None,
			});
		}
	}

	/// A script run in a query window (at `all`): its text is sealed.
	pub fn statement(&self, user: &str, action: &str, refused: bool, details: &str, text: &str) {
		if self.level != AuditLevel::All {
			return;
		}
		let id = self.ids.new_id();
		let statement = match self.vault.seal(text, &statement_context(id)) {
			Ok(sealed) => Some(sealed),
			Err(err) => {
				tracing::warn!(%err, "audit: a script's text could not be sealed; recorded without it");
				None
			}
		};
		self.push(AuditEntry {
			id,
			at: self.clock.now(),
			user: field(user),
			action: field(action),
			refused,
			details: field(details),
			statement,
		});
	}

	/// Waits until what was recorded so far is written (before the process ends).
	pub async fn flush(&self) {
		let counted = self.anonymous.lock().map_or(0, |mut a| std::mem::take(&mut a.counted));
		self.anonymous_summary(counted);
		let (done, written) = oneshot::channel();
		if self.queue.send(Message::Flush(done)).await.is_ok() {
			let _ = tokio::time::timeout(Duration::from_secs(10), written).await;
		}
	}

	fn push(&self, entry: AuditEntry) {
		if self.queue.try_send(Message::Entry(entry)).is_err() {
			self.dropped.fetch_add(1, Ordering::Relaxed);
		}
	}
}

/// A field as kept: control characters as spaces, invisible and direction-changing ones left out (they could make
/// an entry read as something else), cut at [`MAX_FIELD`] characters.
fn field(text: &str) -> String {
	let mut out = String::with_capacity(text.len().min(MAX_FIELD * 4));
	for (n, c) in text.chars().enumerate() {
		if n == MAX_FIELD {
			out.push('…');
			break;
		}
		if c.is_control() {
			out.push(' ');
		} else if !invisible(c) {
			out.push(c);
		}
	}
	out
}

const fn invisible(c: char) -> bool {
	matches!(
		c,
		'\u{00AD}'
			| '\u{061C}'
			| '\u{180E}'
			| '\u{200B}'..='\u{200F}'
			| '\u{2028}'..='\u{202E}'
			| '\u{2060}'..='\u{206F}'
			| '\u{FEFF}'
			| '\u{FFF9}'..='\u{FFFB}'
	)
}

fn statement_context(id: Id) -> Vec<u8> {
	context(SealedKind::AuditStatement, "", &id.to_string())
}

struct Writer {
	trail: Arc<dyn AuditTrail>,
	clock: Arc<dyn Clock>,
	ids: Arc<dyn IdGenerator>,
	keep_days: u32,
	dropped: Arc<AtomicU64>,
}

impl Writer {
	async fn prune(&self) {
		let before = if self.keep_days == 0 {
			Timestamp(i64::MIN)
		} else {
			Timestamp(self.clock.now().0 - i64::from(self.keep_days) * DAY_MS)
		};
		match self.trail.prune(before, MAX_ENTRIES).await {
			Ok(0) => {}
			Ok(n) => tracing::info!(entries = n, keep_days = self.keep_days, "audit: old entries deleted"),
			Err(err) => tracing::warn!(%err, "audit: old entries could not be deleted"),
		}
	}

	/// Stores `entries` (tried twice), and marks in the trail itself what was lost.
	async fn store(&self, mut entries: Vec<AuditEntry>) {
		let lost = self.dropped.swap(0, Ordering::Relaxed);
		if lost > 0 {
			tracing::error!(entries = lost, "audit: the queue was full; entries were dropped");
			entries.push(AuditEntry {
				id: self.ids.new_id(),
				at: self.clock.now(),
				user: "-".into(),
				action: "audit entries lost".into(),
				refused: true,
				details: format!("count={lost} reason=queue_full"),
				statement: None,
			});
		}
		if entries.is_empty() {
			return;
		}
		let count = entries.len();
		if self.trail.append(entries.clone()).await.is_ok() {
			return;
		}
		tokio::time::sleep(Duration::from_secs(1)).await;
		if let Err(err) = self.trail.append(entries).await {
			tracing::error!(%err, entries = count, "audit: entries could not be stored");
			self
				.dropped
				.fetch_add(u64::try_from(count).unwrap_or(u64::MAX), Ordering::Relaxed);
		}
	}
}

/// The writer: entries in batches, old ones out at start and once a day.
async fn write(writer: Writer, mut inbox: mpsc::Receiver<Message>) {
	let mut prune = tokio::time::interval(Duration::from_hours(24));
	loop {
		let first = tokio::select! {
			message = inbox.recv() => message,
			_ = prune.tick() => {
				writer.prune().await;
				continue;
			}
		};
		let Some(first) = first else {
			return;
		};
		let mut entries = Vec::new();
		let mut flushed = Vec::new();
		let mut next = Some(first);
		while let Some(message) = next {
			match message {
				Message::Entry(entry) => entries.push(entry),
				Message::Flush(done) => flushed.push(done),
			}
			next = if entries.len() < BATCH {
				inbox.try_recv().ok()
			} else {
				None
			};
		}
		writer.store(entries).await;
		for done in flushed {
			let _ = done.send(());
		}
	}
}

/// Reading the trail: administrators only.
pub struct AuditLog {
	trail: Arc<dyn AuditTrail>,
	vault: Arc<dyn SecretVault>,
	level: AuditLevel,
	keep_days: u32,
}

impl std::fmt::Debug for AuditLog {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("AuditLog")
			.field("level", &self.level)
			.finish_non_exhaustive()
	}
}

impl AuditLog {
	pub fn new(trail: Arc<dyn AuditTrail>, vault: Arc<dyn SecretVault>, level: AuditLevel, keep_days: u32) -> Self {
		Self {
			trail,
			vault,
			level,
			keep_days,
		}
	}

	/// Up to `limit` records older than `before` matching `text`, newest first, scripts' texts opened (cut to
	/// `preview` bytes when given).
	pub async fn page(
		&self,
		actor: &User,
		before: Option<u64>,
		text: &str,
		limit: u32,
		preview: Option<usize>,
	) -> Result<AuditPage> {
		if !actor.role.allows(Permission::Administer) {
			return Err(Error::Forbidden);
		}
		let limit = limit.clamp(1, 1000);
		let mut stored = self
			.trail
			.page(AuditQuery {
				before,
				text: text.trim().to_owned(),
				limit: limit + 1,
			})
			.await?;
		let more = stored.len() > usize::try_from(limit).unwrap_or(usize::MAX);
		stored.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
		Ok(AuditPage {
			records: stored.into_iter().map(|s| self.open(s, preview)).collect(),
			more,
			level: self.level,
			keep_days: self.keep_days,
		})
	}

	fn open(&self, stored: StoredAudit, preview: Option<usize>) -> AuditRecord {
		let StoredAudit { seq, entry } = stored;
		let statement = entry.statement.map(|sealed| {
			let text = self
				.vault
				.open(&sealed, &statement_context(entry.id))
				.unwrap_or_else(|_| "(the text doesn't open with this key)".to_owned());
			match preview.map(|max| clip(&text, max)) {
				Some((shown, true)) => format!("{shown}\n…"),
				_ => text,
			}
		});
		AuditRecord {
			seq,
			at: entry.at,
			user: entry.user,
			action: entry.action,
			refused: entry.refused,
			details: entry.details,
			statement,
		}
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::UserId;
	use ssmw_domain::identity::{Role, Username};

	use super::*;
	use crate::testing::{FakeVault, MemTrail, SeqIds, TestClock};

	fn user_with_role(role: Role) -> User {
		User {
			id: UserId(Id::from_u128(1)),
			username: Username::new("ann").expect("name"),
			display_name: "Ann".into(),
			role,
			disabled: false,
		}
	}

	fn deps(trail: &Arc<MemTrail>) -> AuditDeps {
		AuditDeps {
			trail: Arc::clone(trail) as Arc<dyn AuditTrail>,
			vault: Arc::new(FakeVault),
			clock: Arc::new(TestClock::default()),
			ids: Arc::new(SeqIds::default()),
		}
	}

	#[tokio::test]
	async fn admin_records_actions_and_all_records_scripts_too() {
		let trail = Arc::new(MemTrail::default());
		let admin = AuditRecorder::start(deps(&trail), AuditLevel::Admin, 0);
		admin.event("ann", "account created", false, "account=bob");
		admin.statement("ann", "script run", false, "server=s", "SELECT 1");
		admin.flush().await;
		assert_eq!(trail.0.lock().expect("lock").len(), 1);

		let all = AuditRecorder::start(deps(&trail), AuditLevel::All, 0);
		all.statement("ann", "script run", false, "server=s", "SELECT 1");
		all.flush().await;
		let log = AuditLog::new(trail.clone(), Arc::new(FakeVault), AuditLevel::All, 0);
		let page = log
			.page(&user_with_role(Role::Admin), None, "", 10, Some(4))
			.await
			.expect("page");
		assert_eq!(page.records.len(), 2);
		assert_eq!(page.records[0].statement.as_deref(), Some("SELE\n…"));
		assert_eq!(page.records[1].action, "account created");

		let off = AuditRecorder::start(deps(&trail), AuditLevel::Off, 0);
		off.event("ann", "account deleted", false, "");
		off.flush().await;
		assert_eq!(trail.0.lock().expect("lock").len(), 2);
	}

	#[tokio::test]
	async fn only_administrators_read_it_a_page_at_a_time() {
		let trail = Arc::new(MemTrail::default());
		let recorder = AuditRecorder::start(deps(&trail), AuditLevel::Admin, 0);
		for n in 0..5 {
			recorder.event("ann", &format!("action {n}"), n == 4, "");
		}
		recorder.flush().await;
		let log = AuditLog::new(trail, Arc::new(FakeVault), AuditLevel::Admin, 90);
		for role in [Role::Reader, Role::Operator] {
			let err = log
				.page(&user_with_role(role), None, "", 10, None)
				.await
				.expect_err("refused");
			assert!(matches!(err, Error::Forbidden));
		}
		let admin = user_with_role(Role::Admin);
		let first = log.page(&admin, None, "", 3, None).await.expect("page");
		assert!(first.more);
		assert_eq!(first.keep_days, 90);
		assert!(first.records[0].refused);
		let rest = log
			.page(&admin, Some(first.records[2].seq), "", 3, None)
			.await
			.expect("page");
		assert!(!rest.more);
		assert_eq!(rest.records.len(), 2);
		assert_eq!(rest.records[1].action, "action 0");
		let found = log.page(&admin, None, "action 2", 3, None).await.expect("page");
		assert_eq!(found.records.len(), 1);
	}

	#[test]
	fn fields_are_cut_and_cleaned() {
		assert_eq!(field("short"), "short");
		assert_eq!(field(&"x".repeat(MAX_FIELD + 5)).chars().count(), MAX_FIELD + 1);
		assert_eq!(field("ann\nclient=1\u{202E}0.0.0.1\u{200B}"), "ann client=10.0.0.1");
	}

	#[tokio::test]
	async fn nobody_signed_in_is_kept_a_few_times_a_minute_then_counted() {
		let trail = Arc::new(MemTrail::default());
		let clock = Arc::new(TestClock::default());
		clock.advance(MINUTE_MS);
		let recorder = AuditRecorder::start(
			AuditDeps {
				clock: Arc::clone(&clock) as Arc<dyn Clock>,
				..deps(&trail)
			},
			AuditLevel::Admin,
			0,
		);
		for _ in 0..ANONYMOUS_PER_MINUTE + 5 {
			recorder.event("-", "sign-in refused", true, "");
		}
		// Signed-in users aren't limited.
		recorder.event("ann", "signed in", false, "");
		clock.advance(MINUTE_MS);
		recorder.event("-", "sign-in refused", true, "");
		recorder.flush().await;
		let entries = trail.0.lock().expect("lock").clone();
		let refused = entries.iter().filter(|e| e.action == "sign-in refused").count();
		assert_eq!(refused, usize::try_from(ANONYMOUS_PER_MINUTE).expect("n") + 1);
		let counted: Vec<&str> = entries
			.iter()
			.filter(|e| e.action.ends_with("counted"))
			.map(|e| e.details.as_str())
			.collect();
		assert_eq!(counted, vec!["count=5 per_minute_kept=60"]);
		assert!(entries.iter().any(|e| e.user == "ann"));
	}
}
