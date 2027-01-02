//! Object Explorer: the tree, properties, definitions for Script As, completion metadata and rows to edit.

use std::sync::Arc;

use ssmw_domain::identity::Permission;
use ssmw_domain::metadata::{DatabaseMetadata, ModuleDefinition, ScriptAction, TableDefinition};
use ssmw_domain::objects::{ObjectKind, ObjectNode, ObjectRef};
use ssmw_domain::server::Engine;

use crate::connections::ConnectionId;
use crate::ports::ObjectBrowser;
use crate::scope::{CallScope, HEAVY, QUICK};
use crate::{Error, Result};

pub struct Explorer {
	browser: Arc<dyn ObjectBrowser>,
}

impl std::fmt::Debug for Explorer {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("Explorer")
	}
}

/// Folders that don't exist on an engine.
fn hidden(engine: Engine, kind: ObjectKind) -> bool {
	use ObjectKind as K;
	match engine {
		Engine::AzureSqlDatabase => matches!(
			kind,
			K::AgentFolder
				| K::ServerObjectsFolder
				| K::ServerSecurityFolder
				| K::ManagementFolder
				| K::AssembliesFolder
				| K::ReplicationFolder
				| K::AlwaysOnFolder
				| K::ServiceBrokerFolder
		),
		Engine::AzureSqlManagedInstance => {
			matches!(
				kind,
				K::EndpointsFolder | K::BackupDevicesFolder | K::AlwaysOnFolder | K::ProxiesFolder | K::AlertsFolder
			)
		}
		_ => false,
	}
}

impl Explorer {
	pub fn new(browser: Arc<dyn ObjectBrowser>) -> Self {
		Self { browser }
	}

	/// Objects Find object returns at most.
	const FIND_CAP: usize = 500;

	/// Folder nodes first (fixed layout), then the real objects the folder lists.
	pub async fn children(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		node: &ObjectRef,
	) -> Result<Vec<ObjectNode>> {
		let conn = scope.connection(connection, Permission::Browse).await?;
		let engine = conn.info.engine;
		let linux = conn.info.host_platform.eq_ignore_ascii_case("linux");
		let express = conn.info.edition.contains("Express");
		// Resource Governor: Enterprise and Developer editions, Standard from 2025, Managed Instance.
		let edition = &conn.info.edition;
		let governed = engine == Engine::AzureSqlManagedInstance
			|| ["Enterprise", "Developer", "Evaluation"]
				.iter()
				.any(|e| edition.contains(e))
			|| (edition.contains("Standard") && conn.info.major_version >= 17);
		let mut nodes: Vec<ObjectNode> = node
			.folders()
			.into_iter()
			.filter(|n| !hidden(engine, n.reference.kind))
			// Agent on Linux runs T-SQL steps only: no proxies.
			.filter(|n| !(linux && n.reference.kind == ObjectKind::ProxiesFolder))
			// Express has no Database Mail.
			.filter(|n| !(express && n.reference.kind == ObjectKind::DatabaseMail))
			.filter(|n| governed || n.reference.kind != ObjectKind::ResourceGovernor)
			.collect();
		if node.kind.listing().is_some() {
			let mut session = scope
				.session_in(connection, Permission::Browse, node.database.as_deref())
				.await?;
			nodes.extend(scope.run(QUICK, self.browser.list(&mut *session, node)).await?);
		}
		Ok(nodes)
	}

	/// Find object: objects whose name contains `text`, across the databases the login can open.
	pub async fn find(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		text: &str,
	) -> Result<(Vec<ObjectNode>, bool)> {
		let text = text.trim();
		if text.is_empty() || text.chars().count() > 128 {
			return Err(Error::Invalid("type 1 to 128 characters of the name".into()));
		}
		let mut session = scope.session(connection, Permission::Browse).await?;
		scope
			.run(HEAVY, self.browser.find(&mut *session, text, Self::FIND_CAP))
			.await
	}

	/// Properties of a node.
	pub async fn properties(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		node: &ObjectRef,
	) -> Result<Vec<(String, String)>> {
		let mut session = scope
			.session_in(connection, Permission::Browse, node.database.as_deref())
			.await?;
		scope.run(QUICK, self.browser.properties(&mut *session, node)).await
	}

	/// The stored T-SQL of a module node (Script As CREATE / ALTER).
	pub async fn definition(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		node: &ObjectRef,
	) -> Result<Option<ModuleDefinition>> {
		let mut session = scope
			.session_in(connection, Permission::Browse, node.database.as_deref())
			.await?;
		scope.run(QUICK, self.browser.definition(&mut *session, node)).await
	}

	/// A table for Script As.
	pub async fn table_definition(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		node: &ObjectRef,
	) -> Result<Option<TableDefinition>> {
		let mut session = scope
			.session_in(connection, Permission::Browse, node.database.as_deref())
			.await?;
		scope
			.run(QUICK, self.browser.table_definition(&mut *session, node))
			.await
	}

	/// What there is in a database, and what stands on what.
	pub async fn outline(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::outline::Outline> {
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope.run(HEAVY, self.browser.outline(&mut *session, database)).await
	}

	/// Its tables with their columns, and the foreign keys between them.
	pub async fn diagram(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<ssmw_domain::diagram::Diagram> {
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope.run(HEAVY, self.browser.diagram(&mut *session, database)).await
	}

	/// What the table designer needs; `name` `None`: a new table.
	pub async fn table_form(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		schema: &str,
		name: Option<&str>,
	) -> Result<ssmw_domain::design::TableForm> {
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.browser.table_form(&mut *session, database, schema, name))
			.await
	}

	/// SQL completion metadata of a database (large databases take a while; the tree doesn't wait for it).
	pub async fn metadata(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<DatabaseMetadata> {
		if database.is_empty() || database.chars().count() > 128 || database.contains('\0') {
			return Err(Error::Invalid("not a valid database name".into()));
		}
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope.run(HEAVY, self.browser.metadata(&mut *session, database)).await
	}

	/// Whether a database's completion metadata changed: its current [`DatabaseMetadata::version`].
	pub async fn metadata_version(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
	) -> Result<String> {
		if database.is_empty() || database.chars().count() > 128 || database.contains('\0') {
			return Err(Error::Invalid("not a valid database name".into()));
		}
		let mut session = scope.session_in(connection, Permission::Browse, Some(database)).await?;
		scope
			.run(QUICK, self.browser.metadata_version(&mut *session, database))
			.await
	}

	/// Script As CREATE / DROP / DROP and CREATE of an object scripted on the server's side — logins, users, roles,
	/// schemas, synonyms, sequences and alias types — composed from its catalog facts (never a password or SID).
	///
	/// # Errors
	/// [`Error::NotFound`] when it doesn't exist (or isn't visible); [`Error::Invalid`] when it can't be scripted.
	pub async fn script_object(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		node: &ObjectRef,
		action: ScriptAction,
	) -> Result<String> {
		use ObjectKind as K;
		scope.require(Permission::Browse)?;
		let server_level = matches!(node.kind, K::Login | K::ServerRole | K::Job);
		let kind_fits = if action.uses() {
			match node.kind {
				K::Table | K::View => matches!(
					action,
					ScriptAction::Insert | ScriptAction::Update | ScriptAction::Delete
				),
				K::StoredProcedure => action == ScriptAction::Execute,
				_ => false,
			}
		} else {
			server_level
				|| matches!(
					node.kind,
					K::User | K::DatabaseRole | K::Schema | K::Synonym | K::Sequence | K::Type
				)
		};
		if !kind_fits {
			return Err(Error::Invalid(
				"SSMW doesn't script this kind of object on the server".into(),
			));
		}
		let engine = scope.connection(connection, Permission::Browse).await?.info.engine;
		let database = if server_level { None } else { node.database.as_deref() };
		let mut session = scope.session_in(connection, Permission::Browse, database).await?;
		let facts = scope.run(QUICK, self.browser.script_facts(&mut *session, node)).await?;
		// Where it belongs, like SSMS's scripts (Azure SQL Database has no USE: the window's database it is).
		let place = match node.kind {
			K::Job => Some("msdb"),
			_ if server_level => Some("master"),
			_ => database,
		};
		let place = place.filter(|_| engine != Engine::AzureSqlDatabase);
		ssmw_scripting::object::script_object(&facts.ok_or(Error::NotFound)?, action, place)
			.map_err(|e| Error::Invalid(e.to_string()))
	}

	/// A table's first rows to edit (the changes run as a script in a query window, so: whoever may run scripts).
	pub async fn edit_rows(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		schema: &str,
		table: &str,
		top: u32,
	) -> Result<ssmw_domain::edit::EditTable> {
		let mut session = scope.session_in(connection, Permission::Query, Some(database)).await?;
		let rows = self
			.browser
			.edit_rows(&mut *session, database, schema, table, top.clamp(1, 10_000));
		scope.run(QUICK, rows).await
	}

	/// The table a query window's result shows, so its cells can be changed in place (the change runs as a script in a
	/// query window, like Edit Top N Rows: whoever may run scripts). `statement` is compiled, not run.
	pub async fn result_source(
		&self,
		scope: &CallScope<'_>,
		connection: ConnectionId,
		database: &str,
		statement: &str,
	) -> Result<Option<ssmw_domain::edit::ResultSource>> {
		scope.require(Permission::Query)?;
		// A whole script pasted into one batch isn't a result anyone edits in place.
		if statement.len() > 256 * 1024 {
			return Ok(None);
		}
		let mut session = scope.session_in(connection, Permission::Query, Some(database)).await?;
		let source = self.browser.result_source(&mut *session, database, statement);
		scope.run(QUICK, source).await
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn azure_sql_database_hides_server_features() {
		assert!(hidden(Engine::AzureSqlDatabase, ObjectKind::AgentFolder));
		assert!(!hidden(Engine::AzureSqlDatabase, ObjectKind::DatabasesFolder));
		assert!(!hidden(Engine::SqlServer, ObjectKind::AgentFolder));
	}
}
