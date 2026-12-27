//! Schema migrations, applied in order and tracked with `PRAGMA user_version`. Never edit a released migration;
//! append a new one.

use rusqlite::Connection;
use ssmw_application::Result;

use crate::storage;

const MIGRATIONS: &[&str] = &[
	// 1: users, connection catalog
	"
	CREATE TABLE users (
		id TEXT PRIMARY KEY,
		username TEXT NOT NULL UNIQUE,
		display_name TEXT NOT NULL,
		role TEXT NOT NULL,
		disabled INTEGER NOT NULL DEFAULT 0,
		password_hash TEXT NOT NULL,
		created_at INTEGER NOT NULL
	) STRICT;

	CREATE TABLE server_groups (
		id TEXT PRIMARY KEY,
		owner_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		name TEXT NOT NULL,
		parent_id TEXT REFERENCES server_groups (id),
		sort_order INTEGER NOT NULL DEFAULT 0
	) STRICT;
	CREATE INDEX ix_server_groups_owner ON server_groups (owner_id);

	CREATE TABLE server_registrations (
		id TEXT PRIMARY KEY,
		owner_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		name TEXT NOT NULL,
		address TEXT NOT NULL,
		group_id TEXT REFERENCES server_groups (id) ON DELETE SET NULL,
		environment TEXT NOT NULL,
		favorite INTEGER NOT NULL DEFAULT 0,
		options TEXT NOT NULL,
		default_login_id TEXT,
		notes TEXT NOT NULL DEFAULT '',
		created_at INTEGER NOT NULL,
		updated_at INTEGER NOT NULL,
		last_used_at INTEGER
	) STRICT;
	CREATE INDEX ix_server_registrations_owner ON server_registrations (owner_id);

	CREATE TABLE login_profiles (
		id TEXT PRIMARY KEY,
		registration_id TEXT NOT NULL REFERENCES server_registrations (id) ON DELETE CASCADE,
		label TEXT NOT NULL,
		auth TEXT NOT NULL,
		remember_secret INTEGER NOT NULL,
		default_database TEXT,
		sort_order INTEGER NOT NULL
	) STRICT;
	CREATE INDEX ix_login_profiles_registration ON login_profiles (registration_id);

	CREATE TABLE login_secrets (
		login_id TEXT PRIMARY KEY REFERENCES login_profiles (id) ON DELETE CASCADE,
		sealed BLOB NOT NULL
	) STRICT;
	",
	// 2: app sessions
	"
	CREATE TABLE sessions (
		token_hash BLOB PRIMARY KEY,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		created_at INTEGER NOT NULL,
		last_seen_at INTEGER NOT NULL,
		expires_at INTEGER NOT NULL
	) STRICT, WITHOUT ROWID;
	CREATE INDEX ix_sessions_user ON sessions (user_id);
	",
	// 3: query history (search scans one user's last few thousand rows with LIKE; no FTS needed at that size)
	"
	CREATE TABLE query_history (
		id INTEGER PRIMARY KEY,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		server_id TEXT NOT NULL,
		server_name TEXT NOT NULL,
		database_name TEXT NOT NULL,
		text TEXT NOT NULL,
		started_at INTEGER NOT NULL,
		elapsed_ms INTEGER NOT NULL,
		errors INTEGER NOT NULL,
		cancelled INTEGER NOT NULL
	) STRICT;
	CREATE INDEX ix_query_history_user ON query_history (user_id, id);
	",
	// 4: query history with sealed script text (the vault encrypts it; scripts can contain passwords) and random ids
	"
	DROP TABLE query_history;
	CREATE TABLE query_history (
		seq INTEGER PRIMARY KEY,
		id TEXT NOT NULL UNIQUE,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		server_id TEXT NOT NULL,
		server_name TEXT NOT NULL,
		database_name TEXT NOT NULL,
		sealed_text BLOB NOT NULL,
		started_at INTEGER NOT NULL,
		elapsed_ms INTEGER NOT NULL,
		errors INTEGER NOT NULL,
		cancelled INTEGER NOT NULL
	) STRICT;
	CREATE INDEX ix_query_history_user ON query_history (user_id, seq);
	",
	// 5: saved scripts — each user's scripts folder; texts sealed by the vault, unique per user by the path's key
	"
	CREATE TABLE saved_scripts (
		id TEXT PRIMARY KEY,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		path TEXT NOT NULL,
		path_key TEXT NOT NULL,
		sealed_text BLOB NOT NULL,
		size INTEGER NOT NULL,
		updated_at INTEGER NOT NULL
	) STRICT;
	CREATE UNIQUE INDEX ux_saved_scripts_path ON saved_scripts (user_id, path_key);
	",
	// 6: user settings — one JSON document per user (theme, query defaults, panes); nothing secret in it
	"
	CREATE TABLE user_settings (
		user_id TEXT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
		settings TEXT NOT NULL,
		updated_at INTEGER NOT NULL
	) STRICT;
	",
	// 7: the vault key check — a known text sealed with the key the data needs (one row)
	"
	CREATE TABLE vault_check (
		id INTEGER PRIMARY KEY CHECK (id = 1),
		sealed BLOB NOT NULL
	) STRICT;
	",
	// 8: the audit trail — user names as text (accounts get renamed and deleted; the trail stays), scripts sealed,
	// numbers never reused (they are the viewer's place)
	"
	CREATE TABLE audit_log (
		seq INTEGER PRIMARY KEY AUTOINCREMENT,
		id TEXT NOT NULL UNIQUE,
		at INTEGER NOT NULL,
		user_name TEXT NOT NULL,
		action TEXT NOT NULL,
		refused INTEGER NOT NULL,
		details TEXT NOT NULL,
		sealed_statement BLOB
	) STRICT;
	CREATE INDEX ix_audit_log_at ON audit_log (at);
	",
	// 9: saved servers in an order chosen by hand; NULL: by last use
	"ALTER TABLE server_registrations ADD COLUMN place INTEGER;",
	// 10: accounts of people a sign-in service knows, tokens for programs, and servers shared with others (NULL: not)
	"
	CREATE TABLE known_users (
		issuer TEXT NOT NULL,
		subject TEXT NOT NULL,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		PRIMARY KEY (issuer, subject)
	) STRICT, WITHOUT ROWID;
	CREATE INDEX ix_known_users_user ON known_users (user_id);

	CREATE TABLE api_tokens (
		id TEXT PRIMARY KEY,
		user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
		name TEXT NOT NULL,
		token_hash BLOB NOT NULL UNIQUE,
		reads_only INTEGER NOT NULL,
		created_at INTEGER NOT NULL,
		expires_at INTEGER NOT NULL,
		last_used_at INTEGER
	) STRICT;
	CREATE INDEX ix_api_tokens_user ON api_tokens (user_id);

	ALTER TABLE server_registrations ADD COLUMN shared_with TEXT;
	",
];

pub(crate) fn apply(conn: &mut Connection) -> Result<()> {
	let current: i64 = conn
		.pragma_query_value(None, "user_version", |r| r.get(0))
		.map_err(storage)?;
	let current = usize::try_from(current).unwrap_or(usize::MAX);
	if current > MIGRATIONS.len() {
		return Err(ssmw_application::Error::Storage(format!(
			"database schema version {current} is newer than this SSMW build ({}); upgrade SSMW",
			MIGRATIONS.len()
		)));
	}
	for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
		let tx = conn.transaction().map_err(storage)?;
		tx.execute_batch(sql).map_err(storage)?;
		tx.pragma_update(None, "user_version", i64::try_from(i + 1).unwrap_or(i64::MAX))
			.map_err(storage)?;
		tx.commit().map_err(storage)?;
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn migrations_apply_and_are_idempotent() {
		let mut conn = Connection::open_in_memory().expect("open");
		apply(&mut conn).expect("first");
		apply(&mut conn).expect("second");
		let v: i64 = conn
			.pragma_query_value(None, "user_version", |r| r.get(0))
			.expect("version");
		assert_eq!(usize::try_from(v).expect("usize"), MIGRATIONS.len());
	}

	#[test]
	fn refuses_newer_schema() {
		let mut conn = Connection::open_in_memory().expect("open");
		conn.pragma_update(None, "user_version", 999).expect("set");
		assert!(apply(&mut conn).is_err());
	}
}
