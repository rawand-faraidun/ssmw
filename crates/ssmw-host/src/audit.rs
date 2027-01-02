//! The `audit` log target into the audit trail: a tracing layer hands each such event to the recorder (once SSMW's
//! database is open), besides the log lines SSMW always writes.

use std::fmt::Write as _;
use std::sync::{Arc, PoisonError, RwLock};

use ssmw_adapter_crypto::{OsIds, SystemClock};
use ssmw_adapter_sqlite::SqliteStore;
use ssmw_application::audit::{AuditDeps, AuditRecorder, TARGET};
use ssmw_application::ports::{SealedSecret, SecretVault};
use ssmw_domain::audit::AuditLevel;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::Context;

/// The running SSMW's recorder: a later start in the same process replaces it.
static RECORDER: RwLock<Option<AuditRecorder>> = RwLock::new(None);

fn recorder() -> Option<AuditRecorder> {
	RECORDER.read().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Starts recording into `store` (on the current runtime). Events before this aren't recorded.
pub(crate) fn start(
	store: &Arc<SqliteStore>,
	vault: Arc<dyn SecretVault>,
	level: AuditLevel,
	keep_days: u32,
) -> AuditRecorder {
	let recorder = AuditRecorder::start(
		AuditDeps {
			trail: store.clone(),
			vault,
			clock: Arc::new(SystemClock),
			ids: Arc::new(OsIds),
		},
		level,
		keep_days,
	);
	*RECORDER.write().unwrap_or_else(PoisonError::into_inner) = Some(recorder.clone());
	recorder
}

/// Recording for `ssmw admin`: no scripts (it seals nothing), and old entries are the server's to drop.
pub fn start_console(store: &Arc<SqliteStore>, level: AuditLevel) {
	let level = if level == AuditLevel::Off {
		AuditLevel::Off
	} else {
		AuditLevel::Admin
	};
	start(store, Arc::new(NoSealing), level, 0);
}

/// Writes what is still queued (before the process ends).
pub async fn flush() {
	if let Some(recorder) = recorder() {
		recorder.flush().await;
	}
}

/// The command line seals nothing: it records no scripts.
struct NoSealing;

impl SecretVault for NoSealing {
	fn seal(&self, _plaintext: &str, _context: &[u8]) -> ssmw_application::Result<SealedSecret> {
		Err(ssmw_application::Error::Crypto)
	}

	fn open(&self, _sealed: &SealedSecret, _context: &[u8]) -> ssmw_application::Result<String> {
		Err(ssmw_application::Error::Crypto)
	}
}

/// Hands `audit` events to the recorder. Warnings and errors there are refusals.
#[derive(Debug)]
pub struct AuditLayer;

impl AuditLayer {
	/// Only what it records: `audit` events (also for the cost of the others, which then stay disabled).
	pub fn filtered<S>() -> impl tracing_subscriber::Layer<S>
	where
		S: Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span>,
	{
		use tracing_subscriber::Layer as _;
		Self.with_filter(tracing_subscriber::filter::filter_fn(|meta| meta.target() == TARGET))
	}
}

impl<S: Subscriber> tracing_subscriber::Layer<S> for AuditLayer {
	fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
		let (Some(recorder), Some(seen)) = (recorder(), Seen::of(event)) else {
			return;
		};
		recorder.event(&seen.user, &seen.action, seen.refused, &seen.details);
	}
}

/// An `audit` event, read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
	user: String,
	action: String,
	refused: bool,
	details: String,
}

impl Seen {
	fn of(event: &Event<'_>) -> Option<Self> {
		if event.metadata().target() != TARGET {
			return None;
		}
		let mut fields = Fields::default();
		event.record(&mut fields);
		Some(Self {
			user: if fields.user.is_empty() {
				"-".to_owned()
			} else {
				fields.user
			},
			action: fields.message,
			refused: *event.metadata().level() <= Level::WARN,
			details: fields.details.trim_start().to_owned(),
		})
	}
}

#[derive(Default)]
struct Fields {
	message: String,
	user: String,
	details: String,
}

impl Fields {
	fn put(&mut self, field: &Field, value: &str) {
		match field.name() {
			"message" => value.clone_into(&mut self.message),
			"user" => value.clone_into(&mut self.user),
			// Quoted when it could pass for more fields (`client=…` inside a file name).
			name if value.is_empty() || value.contains(|c: char| c.is_whitespace() || c == '=' || c == '"') => {
				let _ = write!(self.details, " {name}={value:?}");
			}
			name => {
				let _ = write!(self.details, " {name}={value}");
			}
		}
	}
}

impl Visit for Fields {
	fn record_str(&mut self, field: &Field, value: &str) {
		self.put(field, value);
	}

	fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
		self.put(field, &format!("{value:?}"));
	}
}

#[cfg(test)]
mod tests {
	use tracing_subscriber::layer::SubscriberExt as _;

	use super::*;

	/// What the layer would record.
	struct Probe(Arc<std::sync::Mutex<Vec<Seen>>>);

	impl<S: Subscriber> tracing_subscriber::Layer<S> for Probe {
		fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
			if let Some(seen) = Seen::of(event) {
				self.0.lock().expect("lock").push(seen);
			}
		}
	}

	#[test]
	fn audit_events_become_user_action_outcome_and_details() {
		let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
		let subscriber = tracing_subscriber::registry().with(Probe(Arc::clone(&seen)));
		tracing::subscriber::with_default(subscriber, || {
			let account = "bob";
			tracing::info!(target: "audit", user = "ann", account, change = "role reader", "account created");
			tracing::warn!(target: "audit", status = 403_u16, "{}: refused", "backup file transfer");
			tracing::info!(user = "ann", "not audited");
		});
		let seen = seen.lock().expect("lock").clone();
		let ann = |action: &str, refused, details: &str| Seen {
			user: "ann".into(),
			action: action.into(),
			refused,
			details: details.into(),
		};
		assert_eq!(
			seen,
			vec![
				ann("account created", false, "account=bob change=\"role reader\""),
				Seen {
					user: "-".into(),
					..ann("backup file transfer: refused", true, "status=403")
				},
			]
		);
	}
}
