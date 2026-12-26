//! Template Browser: SSMW's own script templates (written for SSMW, not copied from elsewhere), with template
//! parameters (`<name, type, value>`) to fill in with Specify Values (Ctrl+Shift+M). The user's own templates are
//! saved scripts in their `Templates` folder.

use ssmw_domain::identity::Permission;
use ssmw_domain::scripts::Template;

use crate::Result;
use crate::scope::CallScope;

/// `(folder, name, text)`.
pub const BUILT_IN: &[(&str, &str, &str)] = &[
	(
		"Database",
		"Create Database",
		include_str!("../templates/database/create_database.sql"),
	),
	(
		"Database",
		"Create Database with Files",
		include_str!("../templates/database/create_database_with_files.sql"),
	),
	(
		"Database",
		"Set Recovery Model",
		include_str!("../templates/database/set_recovery_model.sql"),
	),
	(
		"Database",
		"Drop Database",
		include_str!("../templates/database/drop_database.sql"),
	),
	(
		"Table",
		"Create Table",
		include_str!("../templates/table/create_table.sql"),
	),
	("Table", "Add Column", include_str!("../templates/table/add_column.sql")),
	(
		"Table",
		"Add Foreign Key",
		include_str!("../templates/table/add_foreign_key.sql"),
	),
	(
		"Table",
		"Temporal Table",
		include_str!("../templates/table/temporal_table.sql"),
	),
	(
		"Index",
		"Create Index",
		include_str!("../templates/index/create_index.sql"),
	),
	(
		"Index",
		"Create Filtered Index",
		include_str!("../templates/index/create_filtered_index.sql"),
	),
	(
		"Index",
		"Create Columnstore Index",
		include_str!("../templates/index/create_columnstore_index.sql"),
	),
	(
		"Index",
		"Rebuild Indexes of a Table",
		include_str!("../templates/index/rebuild_indexes_of_a_table.sql"),
	),
	("View", "Create View", include_str!("../templates/view/create_view.sql")),
	(
		"Programmability",
		"Create Procedure",
		include_str!("../templates/programmability/create_procedure.sql"),
	),
	(
		"Programmability",
		"Create Scalar Function",
		include_str!("../templates/programmability/create_scalar_function.sql"),
	),
	(
		"Programmability",
		"Create Inline Table Function",
		include_str!("../templates/programmability/create_inline_table_function.sql"),
	),
	(
		"Programmability",
		"Create Trigger",
		include_str!("../templates/programmability/create_trigger.sql"),
	),
	(
		"Security",
		"Create Login and User",
		include_str!("../templates/security/create_login_and_user.sql"),
	),
	(
		"Security",
		"Create Role and Grant",
		include_str!("../templates/security/create_role_and_grant.sql"),
	),
	(
		"Security",
		"Contained User",
		include_str!("../templates/security/contained_user.sql"),
	),
	(
		"Backup and Restore",
		"Full Backup",
		include_str!("../templates/backup_and_restore/full_backup.sql"),
	),
	(
		"Backup and Restore",
		"Log Backup",
		include_str!("../templates/backup_and_restore/log_backup.sql"),
	),
	(
		"Backup and Restore",
		"Restore as a Copy",
		include_str!("../templates/backup_and_restore/restore_as_a_copy.sql"),
	),
	(
		"Maintenance",
		"Check Database",
		include_str!("../templates/maintenance/check_database.sql"),
	),
	(
		"Maintenance",
		"Update Statistics",
		include_str!("../templates/maintenance/update_statistics.sql"),
	),
	("Agent", "Create Job", include_str!("../templates/agent/create_job.sql")),
	(
		"Partitioning",
		"Partition Function and Scheme",
		include_str!("../templates/partitioning/partition_function_and_scheme.sql"),
	),
	(
		"Extended Events",
		"Long-Running Queries",
		include_str!("../templates/extended_events/long_running_queries.sql"),
	),
];

/// The built-in templates, by folder (whoever may run scripts).
pub fn built_in(scope: &CallScope<'_>) -> Result<Vec<Template>> {
	scope.require(Permission::Query)?;
	Ok(
		BUILT_IN
			.iter()
			.map(|&(folder, name, text)| Template {
				folder: folder.to_owned(),
				name: name.to_owned(),
				text: text.to_owned(),
			})
			.collect(),
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn every_template_has_parameters_and_ends_its_batch() {
		for &(folder, name, text) in BUILT_IN {
			assert!(
				!ssmw_tsql::template::template_parameters(text).is_empty(),
				"{folder}/{name} has template parameters"
			);
			assert!(text.ends_with("GO\n"), "{folder}/{name} ends with GO");
		}
		let mut seen = std::collections::HashSet::new();
		assert!(
			BUILT_IN.iter().all(|&(f, n, _)| seen.insert((f, n))),
			"names are unique"
		);
	}
}
