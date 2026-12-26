//! Uploads into the backup shares, in pieces: which unfinished file belongs to whom, and who may send now.
//!
//! An unfinished upload is known by a key made from the user, the file and its size and date, so the same user picks
//! up where a lost connection (or a restart of SSMW) left off, and nobody else can. One upload per user, a few in
//! all; an upload keeps its turn for a short while between two pieces.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ssmw_domain::UserId;

use crate::shares::ShareFile;
use crate::{Error, Result};

/// Uploads running at once (each may be many GB; more would only compete for the disk).
pub const SLOTS: usize = 2;
/// How long an upload keeps its turn after its last piece.
pub const HOLD: Duration = Duration::from_secs(60);
/// How long a finished upload is remembered, for a browser that missed the last answer.
const REMEMBER: Duration = Duration::from_mins(10);

fn hex(hash: impl AsRef<[u8]>, bytes: usize) -> String {
	hash.as_ref().iter().take(bytes).fold(String::new(), |mut out, b| {
		let _ = write!(out, "{b:02x}");
		out
	})
}

/// Start of every key of `user`.
pub fn user_prefix(user: UserId) -> String {
	let hash = Sha256::new()
		.chain_update(b"ssmw upload user\0")
		.chain_update(user.0.as_u128().to_be_bytes());
	format!("{}-", hex(hash.finalize(), 8))
}

/// Names the unfinished upload of `file` by `user`; `size` and `stamp` (the file's date on the user's computer) keep
/// a changed file from being joined to the start of an older one.
pub fn upload_key(user: UserId, file: &ShareFile, size: u64, stamp: u64) -> String {
	let hash = Sha256::new()
		.chain_update(b"ssmw upload file\0")
		.chain_update(user.0.as_u128().to_be_bytes())
		.chain_update(size.to_be_bytes())
		.chain_update(stamp.to_be_bytes())
		.chain_update(file.server_path.as_bytes());
	format!("{}{}", user_prefix(user), hex(hash.finalize(), 16))
}

#[derive(Debug)]
struct Lease {
	key: String,
	/// The piece that holds the place: a newer one takes over from a piece whose connection is gone.
	turn: u64,
	busy: bool,
	/// The complete file is being put in its place: nothing takes over now.
	publishing: bool,
	seen: Instant,
}

impl Lease {
	fn held(&self, now: Instant) -> bool {
		self.busy || now.saturating_duration_since(self.seen) < HOLD
	}
}

#[derive(Debug, Default)]
struct Now {
	leases: HashMap<UserId, Lease>,
	/// Turns given so far; never reused, so a piece that comes back late can't pass for a newer one.
	turns: u64,
	/// Key → path on SQL Server's side and when it was finished.
	finished: HashMap<String, (String, Instant)>,
}

/// Who is uploading now.
#[derive(Debug, Default)]
pub struct Uploads {
	now: Mutex<Now>,
}

impl Uploads {
	/// The user's turn to send a piece of the upload `key`. A piece of the same upload that is still running (its
	/// connection is usually dead) loses its turn.
	pub fn start(self: &Arc<Self>, user: UserId, key: &str, now: Instant) -> Result<Turn> {
		let mut state = self.now.lock().unwrap_or_else(PoisonError::into_inner);
		state.leases.retain(|_, lease| lease.held(now));
		match state.leases.get(&user) {
			Some(lease) if lease.key != key => {
				return Err(Error::Conflict(
					"another upload of yours is running or stopped a moment ago; try again in a minute".into(),
				));
			}
			Some(lease) if lease.publishing => {
				return Err(Error::Conflict("this upload is being finished".into()));
			}
			None if state.leases.len() >= SLOTS => {
				return Err(Error::Conflict(
					"other uploads are running; try again when they finish".into(),
				));
			}
			_ => {}
		}
		state.turns += 1;
		let number = state.turns;
		state.leases.insert(
			user,
			Lease {
				key: key.to_owned(),
				turn: number,
				busy: true,
				publishing: false,
				seen: now,
			},
		);
		drop(state);
		Ok(Turn {
			uploads: Arc::clone(self),
			user,
			key: key.to_owned(),
			number,
		})
	}

	/// The path of the upload `key` when it was finished a moment ago.
	pub fn finished(&self, key: &str, now: Instant) -> Option<String> {
		let mut state = self.now.lock().unwrap_or_else(PoisonError::into_inner);
		state
			.finished
			.retain(|_, (_, at)| now.saturating_duration_since(*at) < REMEMBER);
		state.finished.get(key).map(|(path, _)| path.clone())
	}
}

/// One piece being received. Dropping it keeps the user's place for [`HOLD`].
#[derive(Debug)]
pub struct Turn {
	uploads: Arc<Uploads>,
	user: UserId,
	key: String,
	number: u64,
}

impl Turn {
	/// `f` on the state, if no newer piece took over.
	fn with<T>(&self, f: impl FnOnce(&mut Now) -> T) -> Option<T> {
		let mut state = self.uploads.now.lock().unwrap_or_else(PoisonError::into_inner);
		state
			.leases
			.get(&self.user)
			.is_some_and(|l| l.turn == self.number)
			.then(|| f(&mut state))
	}

	/// Fails when a newer piece took over.
	pub fn check(&self) -> Result<()> {
		self.with(|_| ()).ok_or_else(Self::taken_over)
	}

	fn taken_over() -> Error {
		Error::Conflict("this upload goes on in another window".into())
	}

	/// Everything arrived: from here until this is dropped nothing takes over.
	pub fn publishing(&self) -> Result<()> {
		self
			.with(|state| {
				if let Some(lease) = state.leases.get_mut(&self.user) {
					lease.publishing = true;
				}
			})
			.ok_or_else(Self::taken_over)
	}

	/// The file is in the share as `path`: the place is free.
	pub fn finish(self, path: &str) {
		let _ = self.with(|state| {
			state
				.finished
				.insert(self.key.clone(), (path.to_owned(), Instant::now()));
			state.leases.remove(&self.user)
		});
	}

	/// The upload was refused or given up: the place is free.
	pub fn release(self) {
		let _ = self.with(|state| state.leases.remove(&self.user));
	}
}

impl Drop for Turn {
	fn drop(&mut self) {
		let _ = self.with(|state| {
			if let Some(lease) = state.leases.get_mut(&self.user) {
				lease.busy = false;
				lease.publishing = false;
				lease.seen = Instant::now();
			}
		});
	}
}

/// An unfinished upload on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfinished {
	/// The share's folder on SSMW's machine.
	pub folder: PathBuf,
	pub key: String,
	pub size: u64,
	/// Time since its last piece.
	pub age: Duration,
}

/// Which of the user's other unfinished uploads to drop, oldest first, so that together with a new file of `size`
/// bytes they stay within `limit`.
pub fn to_drop(mut kept: Vec<Unfinished>, user: UserId, key: &str, size: u64, limit: u64) -> Vec<Unfinished> {
	let prefix = user_prefix(user);
	kept.retain(|u| u.key != key && u.key.starts_with(&prefix));
	kept.sort_by_key(|u| std::cmp::Reverse(u.age));
	let mut total = kept.iter().fold(size, |sum, u| sum.saturating_add(u.size));
	let drops = kept
		.iter()
		.take_while(|u| {
			let over = total > limit;
			total = total.saturating_sub(u.size);
			over
		})
		.count();
	kept.truncate(drops);
	kept
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Id;

	use super::*;

	const fn user(n: u128) -> UserId {
		UserId(Id::from_u128(n))
	}

	fn file(name: &str) -> ShareFile {
		ShareFile {
			server_path: format!("/backup/{name}"),
			folder: "/backups".into(),
			name: name.into(),
		}
	}

	#[test]
	fn a_key_belongs_to_one_user_and_one_version_of_a_file() {
		let key = upload_key(user(1), &file("a.bak"), 10, 5);
		assert_eq!(key, upload_key(user(1), &file("a.bak"), 10, 5));
		assert!(key.starts_with(&user_prefix(user(1))));
		for other in [
			upload_key(user(2), &file("a.bak"), 10, 5),
			upload_key(user(1), &file("b.bak"), 10, 5),
			upload_key(user(1), &file("a.bak"), 11, 5),
			upload_key(user(1), &file("a.bak"), 10, 6),
		] {
			assert_ne!(key, other);
		}
		assert!(key.chars().all(|c| c.is_ascii_hexdigit() || c == '-'));
	}

	#[test]
	fn one_upload_per_user_and_a_few_in_all() {
		let uploads = Arc::new(Uploads::default());
		let now = Instant::now();
		let first = uploads.start(user(1), "a", now).expect("first");
		assert!(uploads.start(user(1), "b", now).is_err(), "one at a time");
		let second = uploads.start(user(2), "c", now).expect("another user");
		assert!(uploads.start(user(3), "d", now).is_err(), "no slot left");

		// Between two pieces the place is kept, but not for ever.
		drop(first);
		assert!(uploads.start(user(3), "d", now).is_err(), "still held");
		let later = Instant::now() + HOLD;
		let third = uploads
			.start(user(3), "d", later)
			.expect("the first one's place expired");
		assert!(uploads.start(user(1), "a", later).is_err());
		second.release();
		assert!(uploads.start(user(1), "b", later).is_ok(), "released at once");
		drop(third);
	}

	#[test]
	fn a_new_piece_takes_over_from_a_dead_one() {
		let uploads = Arc::new(Uploads::default());
		let now = Instant::now();
		let dead = uploads.start(user(1), "a", now).expect("first");
		let alive = uploads.start(user(1), "a", now).expect("same upload again");
		assert!(dead.check().is_err());
		drop(dead);
		assert!(
			alive.check().is_ok(),
			"the dead piece doesn't touch the new one's place"
		);
		assert!(
			uploads.start(user(1), "b", Instant::now() + HOLD).is_err(),
			"still running"
		);
	}

	#[test]
	fn a_late_piece_never_passes_for_a_newer_one() {
		let uploads = Arc::new(Uploads::default());
		let now = Instant::now();
		let start = || uploads.start(user(1), "a", now).expect("turn");
		drop(start());
		let late = start();
		// Given up, and the same file again: as many turns as before.
		start().release();
		drop(start());
		let newer = start();
		assert!(late.check().is_err());
		assert!(late.publishing().is_err());
		late.finish("/backup/a.bak");
		assert!(newer.check().is_ok());
		assert_eq!(uploads.finished("a", now), None);
	}

	#[test]
	fn nothing_takes_over_while_a_file_is_put_in_its_place() {
		let uploads = Arc::new(Uploads::default());
		let now = Instant::now();
		let last = uploads.start(user(1), "a", now).expect("last piece");
		last.publishing().expect("still its turn");
		assert!(uploads.start(user(1), "a", now).is_err());
		last.finish("/backup/a.bak");
		assert_eq!(uploads.finished("a", now).as_deref(), Some("/backup/a.bak"));
		assert_eq!(uploads.finished("a", Instant::now() + REMEMBER), None);
		assert!(uploads.start(user(1), "b", now).is_ok());
	}

	#[test]
	fn old_unfinished_uploads_make_room() {
		let key = |n: u8| format!("{}{n}", user_prefix(user(1)));
		let kept = |n: u8, size, age| Unfinished {
			folder: "/backups".into(),
			key: key(n),
			size,
			age: Duration::from_secs(age),
		};
		let other = Unfinished {
			folder: "/backups".into(),
			key: format!("{}9", user_prefix(user(2))),
			size: 1000,
			age: Duration::from_hours(1),
		};
		let all = vec![kept(1, 40, 10), kept(2, 40, 30), kept(3, 40, 20), other];
		let dropped = |size| {
			to_drop(all.clone(), user(1), &key(1), size, 100)
				.into_iter()
				.map(|u| u.key)
				.collect::<Vec<_>>()
		};
		assert_eq!(dropped(20), Vec::<String>::new());
		assert_eq!(dropped(21), [key(2)]);
		assert_eq!(dropped(100), [key(2), key(3)]);
	}
}
