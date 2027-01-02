//! Index maintenance: rebuild, reorganize, update statistics, disable.

use ssmw_domain::reports::IndexAction;
use ssmw_tsql::{QuoteError, quote_ident};

/// `USE [db]` + `GO`, to start a maintenance script with (leave it out on Azure SQL Database, which has no `USE`).
pub fn use_database(database: &str) -> Result<String, QuoteError> {
	Ok(format!("USE {};\nGO\n", quote_ident(database)?))
}

/// The statement for one index. `online` rebuilds with `ONLINE = ON`, waiting at low priority for the final schema
/// lock (5 minutes, then the rebuild gives up rather than blocking others). Pass `online` only where the edition
/// supports it: `SERVERPROPERTY('EngineEdition')` 3 (Enterprise / Developer), 5 or 8 (Azure SQL) — elsewhere it fails
/// with error 1712. Skip disabled indexes (REBUILD would enable them) and use REORGANIZE only with page locks allowed
/// (`IndexStat::suggestion` does both).
pub fn index_maintenance(
	schema: &str,
	table: &str,
	index: &str,
	action: IndexAction,
	online: bool,
) -> Result<String, QuoteError> {
	let (table, index) = (
		format!("{}.{}", quote_ident(schema)?, quote_ident(table)?),
		quote_ident(index)?,
	);
	Ok(match action {
		IndexAction::Rebuild if online => format!(
			"ALTER INDEX {index} ON {table} REBUILD WITH (ONLINE = ON (WAIT_AT_LOW_PRIORITY (MAX_DURATION = 5 MINUTES, \
			 ABORT_AFTER_WAIT = SELF)));\nGO\n"
		),
		IndexAction::Rebuild => format!("ALTER INDEX {index} ON {table} REBUILD;\nGO\n"),
		IndexAction::Reorganize => format!("ALTER INDEX {index} ON {table} REORGANIZE;\nGO\n"),
		IndexAction::UpdateStatistics => format!("UPDATE STATISTICS {table} {index} WITH FULLSCAN;\nGO\n"),
	})
}

/// `ALTER INDEX … DISABLE`, with what it means for a clustered or primary key index. `REBUILD` enables it again.
pub fn disable_index(schema: &str, table: &str, index: &str) -> Result<String, QuoteError> {
	Ok(format!(
		"-- A disabled clustered index makes the table unreadable until the index is rebuilt; disabling the index of a\n\
		 -- primary key or unique constraint disables the foreign keys that reference it too.\n\
		 ALTER INDEX {} ON {}.{} DISABLE;\nGO\n",
		quote_ident(index)?,
		quote_ident(schema)?,
		quote_ident(table)?
	))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn maintenance_statements() {
		let s = |a, online| index_maintenance("sales", "Or]der", "IX_A", a, online).expect("script");
		assert_eq!(
			s(IndexAction::Rebuild, true),
			"ALTER INDEX [IX_A] ON [sales].[Or]]der] REBUILD WITH (ONLINE = ON (WAIT_AT_LOW_PRIORITY (MAX_DURATION = 5 \
			 MINUTES, ABORT_AFTER_WAIT = SELF)));\nGO\n"
		);
		assert_eq!(use_database("Sh]op").expect("use"), "USE [Sh]]op];\nGO\n");
		assert!(
			disable_index("sales", "Or]der", "IX_A")
				.expect("script")
				.ends_with("ALTER INDEX [IX_A] ON [sales].[Or]]der] DISABLE;\nGO\n")
		);
		assert_eq!(
			s(IndexAction::Reorganize, false),
			"ALTER INDEX [IX_A] ON [sales].[Or]]der] REORGANIZE;\nGO\n"
		);
		assert_eq!(
			s(IndexAction::UpdateStatistics, false),
			"UPDATE STATISTICS [sales].[Or]]der] [IX_A] WITH FULLSCAN;\nGO\n"
		);
	}
}
