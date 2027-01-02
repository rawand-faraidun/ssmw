//! The `SET` statements that apply a query window's options.

use std::fmt::Write as _;

use ssmw_domain::query::{DeadlockPriority, Isolation, QueryOptions};

fn on_off(on: bool) -> &'static str {
	if on { "ON" } else { "OFF" }
}

/// Batches that put a session into `options`, to run in order.
///
/// `SET PARSEONLY` takes effect when a batch is parsed and applies to the whole batch, so it gets batches of its own:
/// switched off first (or nothing else would run), switched on last. `SHOWPLAN_*` left on by a script would also stop
/// the batch from running and must be alone in a batch, so each is switched off first. `SET NOEXEC` and
/// `SET FMTONLY` take effect at run time, so they are cleared at the start of the main batch (`NOEXEC` is set last).
pub fn set_batches(options: &QueryOptions) -> Vec<String> {
	let mut main = String::from("SET NOEXEC OFF;\nSET FMTONLY OFF;\n");
	let mut line = |statement: String| {
		main.push_str(&statement);
		main.push_str(";\n");
	};
	line(format!("SET ROWCOUNT {}", options.rowcount));
	line(format!("SET TEXTSIZE {}", options.textsize.max(1)));
	line(format!("SET NOCOUNT {}", on_off(options.nocount)));
	line(format!(
		"SET CONCAT_NULL_YIELDS_NULL {}",
		on_off(options.concat_null_yields_null)
	));
	line(format!("SET ARITHABORT {}", on_off(options.arithabort)));
	line(format!("SET STATISTICS TIME {}", on_off(options.statistics_time)));
	line(format!("SET STATISTICS IO {}", on_off(options.statistics_io)));
	line(format!(
		"SET TRANSACTION ISOLATION LEVEL {}",
		match options.isolation {
			Isolation::ReadUncommitted => "READ UNCOMMITTED",
			Isolation::ReadCommitted => "READ COMMITTED",
			Isolation::RepeatableRead => "REPEATABLE READ",
			Isolation::Snapshot => "SNAPSHOT",
			Isolation::Serializable => "SERIALIZABLE",
		}
	));
	line(format!(
		"SET DEADLOCK_PRIORITY {}",
		match options.deadlock_priority {
			DeadlockPriority::Low => "LOW",
			DeadlockPriority::Normal => "NORMAL",
			DeadlockPriority::High => "HIGH",
		}
	));
	line(format!("SET LOCK_TIMEOUT {}", options.lock_timeout_ms.max(-1)));
	line(format!("SET XACT_ABORT {}", on_off(options.xact_abort)));
	line(format!("SET QUOTED_IDENTIFIER {}", on_off(options.quoted_identifier)));
	line(format!("SET ANSI_NULL_DFLT_ON {}", on_off(options.ansi_null_dflt_on)));
	line(format!(
		"SET IMPLICIT_TRANSACTIONS {}",
		on_off(options.implicit_transactions)
	));
	line(format!(
		"SET CURSOR_CLOSE_ON_COMMIT {}",
		on_off(options.cursor_close_on_commit)
	));
	line(format!("SET ANSI_PADDING {}", on_off(options.ansi_padding)));
	line(format!("SET ANSI_WARNINGS {}", on_off(options.ansi_warnings)));
	line(format!("SET ANSI_NULLS {}", on_off(options.ansi_nulls)));
	if options.noexec {
		let _ = writeln!(main, "SET NOEXEC ON;");
	}
	let mut batches: Vec<String> = [
		"SET PARSEONLY OFF;",
		"SET SHOWPLAN_XML OFF;",
		"SET SHOWPLAN_TEXT OFF;",
		"SET SHOWPLAN_ALL OFF;",
	]
	.into_iter()
	.map(str::to_owned)
	.collect();
	batches.push(main.trim_end().to_owned());
	if options.parseonly {
		batches.push("SET PARSEONLY ON;".to_owned());
	}
	batches
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn defaults_match_a_new_window() {
		let batches = set_batches(&QueryOptions::default());
		assert_eq!(batches.len(), 5);
		assert_eq!(
			batches[..4],
			[
				"SET PARSEONLY OFF;",
				"SET SHOWPLAN_XML OFF;",
				"SET SHOWPLAN_TEXT OFF;",
				"SET SHOWPLAN_ALL OFF;"
			]
		);
		assert_eq!(
			batches[4],
			"SET NOEXEC OFF;
SET FMTONLY OFF;
SET ROWCOUNT 0;
SET TEXTSIZE 2097152;
SET NOCOUNT OFF;
SET CONCAT_NULL_YIELDS_NULL ON;
SET ARITHABORT ON;
SET STATISTICS TIME OFF;
SET STATISTICS IO OFF;
SET TRANSACTION ISOLATION LEVEL READ COMMITTED;
SET DEADLOCK_PRIORITY NORMAL;
SET LOCK_TIMEOUT -1;
SET XACT_ABORT OFF;
SET QUOTED_IDENTIFIER ON;
SET ANSI_NULL_DFLT_ON ON;
SET IMPLICIT_TRANSACTIONS OFF;
SET CURSOR_CLOSE_ON_COMMIT OFF;
SET ANSI_PADDING ON;
SET ANSI_WARNINGS ON;
SET ANSI_NULLS ON;"
		);
	}

	#[test]
	fn parse_only_and_no_exec_come_last() {
		let options = QueryOptions {
			noexec: true,
			parseonly: true,
			rowcount: 10,
			isolation: Isolation::Snapshot,
			lock_timeout_ms: -5,
			..QueryOptions::default()
		};
		let batches = set_batches(&options);
		insta::assert_snapshot!("query_options_parse_only_no_exec", batches.join("\n-- batch --\n"));
		assert_eq!(batches.len(), 6);
		assert!(batches[4].starts_with("SET NOEXEC OFF;"));
		assert!(batches[4].ends_with("SET NOEXEC ON;"));
		assert!(batches[4].contains("SET ROWCOUNT 10;"));
		assert!(batches[4].contains("ISOLATION LEVEL SNAPSHOT;"));
		assert!(batches[4].contains("SET LOCK_TIMEOUT -1;"));
		assert_eq!(batches[5], "SET PARSEONLY ON;");
	}
}
