//! Deleting backup and restore history from `msdb` (SSMS: "Delete backup and restore history information", the
//! maintenance plans' History Cleanup task). Needs `sysadmin`; the backup files themselves are not touched.

use ssmw_domain::backup::{format_timestamp, timestamp_seconds};
use ssmw_tsql::quote_string;

/// Which history to delete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HistoryCleanup {
	/// Everything that finished before this day (`yyyy-mm-dd`), for every database.
	OlderThan(String),
	/// All history of one database.
	Database(String),
}

/// The script, or `None` when the date isn't a real `yyyy-mm-dd` day.
///
/// `sp_delete_backuphistory` deletes in one transaction; on years of history that blocks every backup writing to
/// msdb for a long time, so older history goes a week at a time first.
pub fn delete_history_script(cleanup: &HistoryCleanup) -> Option<String> {
	Some(match cleanup {
		HistoryCleanup::OlderThan(day) => {
			let real = timestamp_seconds(&format!("{day} 00:00:00")).map(format_timestamp);
			if real.as_deref() != Some(&format!("{day} 00:00:00")) {
				return None;
			}
			// `yyyymmdd`: read the same under every SET LANGUAGE / DATEFORMAT.
			let cutoff = quote_string(&day.replace('-', ""));
			format!(
				"DECLARE @cutoff datetime = {cutoff}, @step datetime;\n\
				 SELECT @step = DATEADD(day, 7, CAST(MIN(backup_finish_date) AS date)) FROM msdb.dbo.backupset;\n\
				 WHILE @step < @cutoff\n\
				 BEGIN\n\
				 \tEXEC msdb.dbo.sp_delete_backuphistory @oldest_date = @step;\n\
				 \tSET @step = DATEADD(day, 7, @step);\n\
				 END;\n\
				 EXEC msdb.dbo.sp_delete_backuphistory @oldest_date = @cutoff;\nGO\n"
			)
		}
		HistoryCleanup::Database(name) => format!(
			"-- Also removes the history of earlier databases that had this name.\n\
			 EXEC msdb.dbo.sp_delete_database_backuphistory @database_name = {};\nGO\n",
			quote_string(name)
		),
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn cleanup_scripts() {
		let older = delete_history_script(&HistoryCleanup::OlderThan("2026-10-01".into())).expect("script");
		assert!(
			older.starts_with("DECLARE @cutoff datetime = N'20261001', @step datetime;"),
			"{older}"
		);
		assert!(older.contains("WHILE @step < @cutoff"));
		assert!(older.ends_with("EXEC msdb.dbo.sp_delete_backuphistory @oldest_date = @cutoff;\nGO\n"));
		let one = delete_history_script(&HistoryCleanup::Database("O'Brien".into())).expect("script");
		assert!(one.ends_with("EXEC msdb.dbo.sp_delete_database_backuphistory @database_name = N'O''Brien';\nGO\n"));
		for bad in ["01/10/2026", "2026-02-31", "2026-13-01", ""] {
			assert_eq!(
				delete_history_script(&HistoryCleanup::OlderThan(bad.into())),
				None,
				"{bad}"
			);
		}
	}
}
