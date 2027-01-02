//! Server file browser: folders and drives on the SQL Server machine.

use ssmw_application::ports::{SqlParam, SqlSession};
use ssmw_application::{Error, Result};
use ssmw_domain::server::{ServerDrive, ServerEntry, ServerFolder};

/// Entries sent per folder.
const MAX_ENTRIES: usize = 5000;

pub(crate) async fn list_folder(session: &mut dyn SqlSession, path: &str) -> Result<ServerFolder> {
	if path.trim().is_empty() || path.chars().count() > 4000 || path.contains('\0') {
		return Err(Error::Invalid("not a valid folder path".into()));
	}
	let sets = session
		.query(
			include_str!("../sql/files/list.sql"),
			&[("path", SqlParam::Text(path.to_owned()))],
			MAX_ENTRIES + 1,
		)
		.await?;
	let Some(rows) = sets.into_iter().next() else {
		return Ok(ServerFolder {
			path: path.to_owned(),
			..ServerFolder::default()
		});
	};
	let truncated = rows.rows.len() > MAX_ENTRIES;
	let entries = rows
		.rows
		.iter()
		.take(MAX_ENTRIES)
		.map(|row| {
			let text = |name: &str| {
				rows
					.column(name)
					.and_then(|i| row[i].as_str())
					.unwrap_or_default()
					.to_owned()
			};
			ServerEntry {
				name: text("name"),
				directory: rows
					.column("is_directory")
					.and_then(|i| row[i].as_bool())
					.unwrap_or(false),
				size: rows
					.column("size_in_bytes")
					.and_then(|i| row[i].as_i64())
					.and_then(|n| u64::try_from(n).ok())
					.unwrap_or(0),
				modified: text("modified"),
			}
		})
		.collect();
	Ok(ServerFolder {
		path: path.to_owned(),
		entries,
		truncated,
	})
}

pub(crate) async fn drives(session: &mut dyn SqlSession) -> Result<Vec<ServerDrive>> {
	let sets = session.query(include_str!("../sql/files/drives.sql"), &[], 100).await?;
	Ok(
		sets
			.into_iter()
			.next()
			.map(|rows| {
				rows
					.rows
					.iter()
					.filter_map(|r| {
						let path = rows.column("fixed_drive_path").and_then(|i| r[i].as_str())?;
						Some(ServerDrive {
							path: path.to_owned(),
							free_bytes: rows
								.column("free_space_in_bytes")
								.and_then(|i| r[i].as_i64())
								.and_then(|n| u64::try_from(n).ok()),
						})
					})
					.collect()
			})
			.unwrap_or_default(),
	)
}

pub(crate) async fn create_folder(session: &mut dyn SqlSession, path: &str) -> Result<()> {
	session
		.query(
			include_str!("../sql/files/create_folder.sql"),
			&[("path", SqlParam::Text(path.to_owned()))],
			0,
		)
		.await?;
	Ok(())
}
