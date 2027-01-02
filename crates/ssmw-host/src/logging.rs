//! What both products' logs leave out and always keep. Where the lines go is the product's choice.

pub use crate::audit::AuditLayer;

/// The log filter somebody asked for, with SSMW's own defaults, each unless it is named. The audit lines stay on
/// whatever the level (the trail records them either way). SQL Server's driver stays silent: it logs a line per row,
/// and the text of every statement, which can hold passwords.
pub fn filter(asked: &str) -> String {
	let mut filter = asked.to_owned();
	for (target, default) in [("audit", "audit=info"), ("mssql_tds", "mssql_tds=off")] {
		if !asked.contains(target) {
			filter.push(',');
			filter.push_str(default);
		}
	}
	filter
}

#[cfg(test)]
mod tests {
	use super::filter;

	#[test]
	fn the_log_leaves_the_driver_out_unless_it_is_named() {
		assert_eq!(filter("info"), "info,audit=info,mssql_tds=off");
		assert_eq!(filter("debug,audit=off"), "debug,audit=off,mssql_tds=off");
		assert_eq!(filter("info,mssql_tds=debug"), "info,mssql_tds=debug,audit=info");
	}
}
