//! What this browser remembers of a server from the last time it was connected: the version, its databases by size and
//! their backups. The servers page draws it without connecting anywhere. Names and sizes only, kept in this browser.

use std::fmt::Write as _;

use leptos::prelude::*;
use ssmw_domain::RegistrationId;
use ssmw_domain::backup::{Protection, protection};
use ssmw_domain::objects::{Measure, ObjectKind, ObjectRef};
use ssmw_domain::server::{Engine, ServerInfo};
use ssmw_protocol::{BackupCall, ConnectionId, ExplorerCall, Reply};

use crate::connection::Api;

/// Backup ages are asked for again after this long (msdb can be large).
const BACKUPS_KEPT_MS: f64 = 6.0 * 3_600_000.0;
/// Databases kept per server, the largest.
const KEPT: usize = 60;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Database {
	pub(crate) name: String,
	/// Kilobytes; 0 when the login may not see the size. Only orders them (the largest are drawn).
	pub(crate) size: u64,
	/// The state of a database that isn't online.
	pub(crate) state: String,
}

/// What [`Protection`] said when it was looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Backups {
	Unknown,
	/// Azure SQL does it.
	Automatic,
	/// Databases the backup report warns about.
	Attention(usize),
	/// All are covered. The oldest of their last backups, milliseconds since 1970.
	Since(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Summary {
	/// `2022 Standard`.
	pub(crate) product: String,
	/// Largest first.
	pub(crate) databases: Vec<Database>,
	pub(crate) backups: Backups,
	/// When the backups were looked at, milliseconds since 1970.
	checked: f64,
}

fn key(server: RegistrationId) -> String {
	format!("ssmw.server.v2.{server}")
}

fn storage() -> Option<web_sys::Storage> {
	window().local_storage().ok().flatten()
}

/// `2022 Standard` from the product and edition.
pub(crate) fn product(info: &ServerInfo) -> String {
	let name = info.product_name();
	let year = name.strip_prefix("SQL Server ").unwrap_or(&name);
	if info.engine != Engine::SqlServer {
		return name;
	}
	let edition = info.edition.split(" Edition").next().unwrap_or_default();
	let edition = edition.split(" (").next().unwrap_or_default().trim();
	format!("{year} {edition}").trim().to_owned()
}

impl Summary {
	fn to_text(&self) -> String {
		let backups = match self.backups {
			Backups::Unknown => "?".to_owned(),
			Backups::Automatic => "auto".to_owned(),
			Backups::Attention(n) => format!("!{n}"),
			Backups::Since(at) => at.to_string(),
		};
		let mut out = format!("{}\n{}\n{backups}", self.product, self.checked);
		for d in &self.databases {
			out.push('\n');
			let _ = write!(out, "{}\t{}\t{}", d.size, d.state, d.name);
		}
		out
	}

	fn from_text(text: &str) -> Option<Self> {
		let mut lines = text.lines();
		let product = lines.next()?.to_owned();
		let checked = lines.next()?.parse().ok()?;
		let backups = match lines.next()? {
			"?" => Backups::Unknown,
			"auto" => Backups::Automatic,
			text => match text.strip_prefix('!') {
				Some(n) => Backups::Attention(n.parse().ok()?),
				None => Backups::Since(text.parse().ok()?),
			},
		};
		let databases = lines
			.filter_map(|l| {
				let mut parts = l.splitn(3, '\t');
				Some(Database {
					size: parts.next()?.parse().ok()?,
					state: parts.next()?.to_owned(),
					name: parts.next()?.to_owned(),
				})
			})
			.collect();
		Some(Self {
			product,
			databases,
			backups,
			checked,
		})
	}

	pub(crate) fn load(server: RegistrationId) -> Option<Self> {
		Self::from_text(&storage()?.get_item(&key(server)).ok()??)
	}

	fn save(&self, server: RegistrationId) {
		if let Some(s) = storage() {
			let _ = s.set_item(&key(server), &self.to_text());
		}
	}
}

/// Forgets a deleted server.
pub(crate) fn forget(server: RegistrationId) {
	if let Some(s) = storage() {
		let _ = s.remove_item(&key(server));
	}
}

/// Looks at a server that was just connected and remembers it. `can_write`: backups are only for roles that may see
/// them.
pub(crate) async fn refresh(
	api: Api,
	connection: ConnectionId,
	server: RegistrationId,
	info: &ServerInfo,
	can_write: bool,
) {
	let call = ExplorerCall::Children {
		connection,
		node: ObjectRef::server().with_kind(ObjectKind::DatabasesFolder),
	};
	let Ok(Reply::Children(nodes)) = api.call(call).await else {
		return;
	};
	let mut databases: Vec<Database> = nodes
		.into_iter()
		.filter(|n| n.reference.kind == ObjectKind::Database)
		.map(|n| Database {
			name: n.label,
			size: n.measure.map_or(0, Measure::amount),
			state: n.detail.unwrap_or_default(),
		})
		.collect();
	databases.sort_by_key(|d| std::cmp::Reverse(d.size));
	databases.truncate(KEPT);
	let before = Summary::load(server);
	let mut summary = Summary {
		product: product(info),
		databases,
		backups: before.as_ref().map_or(Backups::Unknown, |b| b.backups),
		checked: before.as_ref().map_or(0.0, |b| b.checked),
	};
	summary.save(server);
	if matches!(info.engine, Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance) {
		summary.backups = Backups::Automatic;
		summary.save(server);
		return;
	}
	let now = js_sys::Date::now();
	if !can_write || now - summary.checked < BACKUPS_KEPT_MS {
		return;
	}
	let Ok(Reply::BackupReport(list)) = api.call(BackupCall::Report { connection }).await else {
		return;
	};
	summary.checked = now;
	summary.backups = match protection(&list, info.engine) {
		Protection::Unknown => Backups::Unknown,
		Protection::Automatic => Backups::Automatic,
		Protection::Attention(n) => Backups::Attention(n),
		Protection::Covered { oldest_minutes } => {
			#[allow(clippy::cast_precision_loss, reason = "minutes, far below 2^52")]
			let ago = oldest_minutes as f64 * 60_000.0;
			Backups::Since(now - ago)
		}
	};
	summary.save(server);
}

/// What the card says about backups, and whether it is a warning.
pub(crate) fn backup_text(backups: Backups, clock: impl Fn(f64) -> String) -> (String, bool) {
	match backups {
		Backups::Unknown => (t!("Backups not checked").to_owned(), false),
		Backups::Automatic => (t!("Automatic").to_owned(), false),

		Backups::Attention(n) => (
			tn!(n, "{n} database needs a backup", "{n} databases need a backup"),
			true,
		),
		Backups::Since(at) => (t!("Backed up {0}", 0 = clock(at)), false),
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn info(edition: &str, engine: Engine) -> ServerInfo {
		ServerInfo {
			server_name: "s".into(),
			product_version: "16.0.1".into(),
			major_version: 16,
			edition: edition.into(),
			engine,
			product_level: "RTM".into(),
			host_platform: "Linux".into(),
			login: "sa".into(),
		}
	}

	#[test]
	fn products_are_short() {
		assert_eq!(
			product(&info("Standard Edition (64-bit)", Engine::SqlServer)),
			"2022 Standard"
		);
		assert_eq!(
			product(&info("Enterprise Developer Edition (64-bit)", Engine::SqlServer)),
			"2022 Enterprise Developer"
		);
		assert_eq!(
			product(&info("SQL Azure", Engine::AzureSqlDatabase)),
			"Azure SQL Database"
		);
	}

	#[test]
	fn a_summary_survives_storage() {
		let summary = Summary {
			product: "2022 Standard".into(),
			databases: vec![
				Database {
					name: "Bazaar".into(),
					size: 2_621_440,
					state: String::new(),
				},
				Database {
					name: "Old one".into(),
					size: 0,
					state: "offline".into(),
				},
			],
			backups: Backups::Since(1_000.0),
			checked: 5.0,
		};
		assert_eq!(Summary::from_text(&summary.to_text()), Some(summary));
	}
}
