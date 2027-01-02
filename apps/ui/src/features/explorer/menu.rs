//! Object Explorer's right-click menu (also Shift+F10 / the context-menu key): what can be done with the node, built
//! when it opens (a lazy chunk).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::Role;
use ssmw_domain::logs::LogKind;
use ssmw_domain::metadata::ScriptAction;
use ssmw_domain::objects::{ObjectKind, ObjectNode, ObjectRef};
use ssmw_domain::permissions::{Securable, SecurableKind, Subject};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};

use ssmw_domain::reports::IndexAction;
use ssmw_scripting::maintenance::{disable_index, index_maintenance};
use ssmw_scripting::module::{ModuleKind, ScriptAs, script_module};
use ssmw_ui_kit::{Menu, MenuItem};

use crate::connection::{Api, use_link};
use crate::documents::{Documents, use_documents};
use crate::features::movement::Tool;
use crate::workspace::use_open_servers;

/// Rows "Select Top N Rows" fetches (SSMS's default).
const TOP_ROWS: u32 = 1000;

/// Where the menu opens and for which node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MenuRequest {
	pub(crate) x: f64,
	pub(crate) y: f64,
	pub(crate) connection: ConnectionId,
	pub(crate) node: ObjectNode,
}

pub(crate) type ExplorerMenu = RwSignal<Option<MenuRequest>>;

pub(crate) fn use_explorer_menu() -> ExplorerMenu {
	use_context::<ExplorerMenu>().expect("explorer menu provided by the shell")
}

pub(crate) const fn is_row_source(kind: ObjectKind) -> bool {
	matches!(kind, ObjectKind::Table | ObjectKind::View)
}

/// A table's index, key or constraint (Script As CREATE / DROP of just that one).
const fn is_table_part(kind: ObjectKind) -> bool {
	matches!(kind, ObjectKind::Key | ObjectKind::Index | ObjectKind::Constraint)
}

/// Scripted by the server (Script As CREATE / DROP).
const fn is_server_scripted(kind: ObjectKind) -> bool {
	use ObjectKind as K;
	matches!(
		kind,
		K::Login | K::ServerRole | K::User | K::DatabaseRole | K::Schema | K::Synonym | K::Sequence | K::Type | K::Job
	)
}

/// Modules that Script As CREATE / ALTER / DROP applies to.
const fn module_kind(kind: ObjectKind) -> Option<ModuleKind> {
	Some(match kind {
		ObjectKind::View => ModuleKind::View,
		ObjectKind::StoredProcedure => ModuleKind::Procedure,
		ObjectKind::Function => ModuleKind::Function,
		ObjectKind::Trigger => ModuleKind::Trigger,
		ObjectKind::DatabaseTrigger => ModuleKind::DatabaseTrigger,
		_ => return None,
	})
}

/// Select Top N Rows (`run`), or the same as a script with every row: the column list comes from the table or view.
pub(crate) fn open_rows(
	api: Api,
	docs: Documents,
	connection: ConnectionId,
	server: String,
	reference: ObjectRef,
	run: bool,
) {
	spawn_local(async move {
		let columns = match api
			.call(ExplorerCall::Children {
				connection,
				node: reference.with_kind(ObjectKind::ColumnsFolder),
			})
			.await
		{
			Ok(Reply::Children(nodes)) => nodes.into_iter().map(|n| n.label).collect(),
			_ => Vec::new(),
		};
		let (Some(schema), Some(name)) = (reference.schema.as_deref(), reference.name.as_deref()) else {
			return;
		};
		let top = run.then_some(TOP_ROWS);
		let Ok(text) = ssmw_scripting::select::select_rows(reference.database.as_deref(), schema, name, &columns, top)
		else {
			return;
		};
		if run {
			docs.open_query_and_run(connection, server, reference.database.clone(), text);
		} else {
			docs.open_query(connection, server, reference.database.clone(), Some(text));
		}
	});
}

/// Delete a login (asked first): its database users stay, as with SSMS.
fn drop_login(
	api: Api,
	docs: Documents,
	confirm: ssmw_ui_kit::Confirm,
	open: crate::workspace::OpenServers,
	reload: Option<crate::features::explorer::tree::ExplorerReload>,
	connection: ConnectionId,
	login: String,
) {
	let question = t!(
		"Delete the login {0}? Its users in the databases stay, without a login; SQL Server refuses while it is signed in.",
		0 = login.clone()
	);
	crate::workspace::confirm_change(
		confirm,
		open,
		connection,
		&question,
		t!("Delete login"),
		true,
		move || {
			spawn_local(async move {
				let call = ssmw_protocol::SecurityCall::DropLogin {
					connection,
					name: login.clone(),
				};
				match api.call(call).await {
					Ok(_) => {
						crate::notices::tell(
							crate::notices::Kind::Ok,
							&t!("Login {0} deleted.", 0 = login.clone()),
							"",
						);
						docs.close_login(connection, &login);
						if let Some(reload) = reload {
							reload.folder(connection, ObjectKind::LoginsFolder);
						}
					}
					Err(e) => crate::notices::tell(
						crate::notices::Kind::Bad,
						&t!("Couldn't delete the login {0}", 0 = login),
						&e.message,
					),
				}
			});
		},
	);
}

/// Delete a database user (asked first). SQL Server refuses one that owns schemas or objects.
#[allow(clippy::too_many_arguments, reason = "the contexts the menu already holds")]
fn drop_user(
	api: Api,
	docs: Documents,
	confirm: ssmw_ui_kit::Confirm,
	open: crate::workspace::OpenServers,
	reload: Option<crate::features::explorer::tree::ExplorerReload>,
	connection: ConnectionId,
	database: String,
	user: String,
) {
	let question = t!(
		"Delete the user {0} from {1}? Its permissions and role memberships go with it; SQL Server refuses while it owns schemas or objects.",
		0 = user.clone(),
		1 = database.clone()
	);
	crate::workspace::confirm_change(
		confirm,
		open,
		connection,
		&question,
		t!("Delete user"),
		true,
		move || {
			spawn_local(async move {
				let call = ssmw_protocol::SecurityCall::DropUser {
					connection,
					database: database.clone(),
					name: user.clone(),
				};
				match api.call(call).await {
					Ok(_) => {
						crate::notices::tell(crate::notices::Kind::Ok, &t!("User {0} deleted.", 0 = user.clone()), "");
						docs.close_user(connection, &database, &user);
						if let Some(reload) = reload {
							reload.folder(connection, ObjectKind::UsersFolder);
						}
					}
					Err(e) => crate::notices::tell(
						crate::notices::Kind::Bad,
						&t!("Couldn't delete the user {0}", 0 = user),
						&e.message,
					),
				}
			});
		},
	);
}

/// Delete a role (asked first). SQL Server refuses one that has members or owns schemas.
#[allow(clippy::too_many_arguments, reason = "the contexts the menu already holds")]
fn drop_role(
	api: Api,
	docs: Documents,
	confirm: ssmw_ui_kit::Confirm,
	open: crate::workspace::OpenServers,
	reload: Option<crate::features::explorer::tree::ExplorerReload>,
	connection: ConnectionId,
	database: Option<String>,
	role: String,
) {
	let question = t!(
		"Delete the role {0}? SQL Server refuses while it has members or owns schemas.",
		0 = role.clone()
	);
	crate::workspace::confirm_change(
		confirm,
		open,
		connection,
		&question,
		t!("Delete role"),
		true,
		move || {
			spawn_local(async move {
				let call = ssmw_protocol::SecurityCall::DropRole {
					connection,
					database: database.clone(),
					name: role.clone(),
				};
				match api.call(call).await {
					Ok(_) => {
						crate::notices::tell(crate::notices::Kind::Ok, &t!("Role {0} deleted.", 0 = role.clone()), "");
						docs.close_role(connection, database.as_deref(), &role);
						if let Some(reload) = reload {
							let folder = if database.is_some() {
								ObjectKind::DatabaseRolesFolder
							} else {
								ObjectKind::ServerRolesFolder
							};
							reload.folder(connection, folder);
						}
					}
					Err(e) => crate::notices::tell(
						crate::notices::Kind::Bad,
						&t!("Couldn't delete the role {0}", 0 = role),
						&e.message,
					),
				}
			});
		},
	);
}

/// What a node is as something permissions are given on.
fn securable(node: &ObjectRef) -> Option<Securable> {
	let kind = match node.kind {
		ObjectKind::Server => return Some(Securable::server()),
		ObjectKind::Database => return Some(Securable::database()),
		ObjectKind::Table => SecurableKind::Table,
		ObjectKind::View => SecurableKind::View,
		ObjectKind::StoredProcedure => SecurableKind::Procedure,
		// Which kind of function, the server says.
		ObjectKind::Function => SecurableKind::Object,
		ObjectKind::Synonym => SecurableKind::Synonym,
		ObjectKind::Sequence => SecurableKind::Sequence,
		ObjectKind::Queue => SecurableKind::Queue,
		ObjectKind::Type => SecurableKind::Type,
		ObjectKind::Schema => SecurableKind::Schema,
		ObjectKind::User => SecurableKind::User,
		ObjectKind::DatabaseRole => SecurableKind::Role,
		ObjectKind::Assembly => SecurableKind::Assembly,
		ObjectKind::Certificate => SecurableKind::Certificate,
		ObjectKind::AsymmetricKey => SecurableKind::AsymmetricKey,
		ObjectKind::SymmetricKey => SecurableKind::SymmetricKey,
		ObjectKind::Login => SecurableKind::Login,
		ObjectKind::ServerRole => SecurableKind::ServerRole,
		ObjectKind::Endpoint => SecurableKind::Endpoint,
		ObjectKind::AvailabilityGroup => SecurableKind::AvailabilityGroup,
		_ => return None,
	};
	let name = node.name.as_deref()?;
	if !kind.in_schema() {
		return Some(Securable::named(kind, name));
	}
	let schema = node.schema.as_deref()?;
	// The system's own are the same in every database and take no changes.
	(schema != "sys").then(|| Securable::object(kind, schema, name))
}

/// What `ALTER SCHEMA … TRANSFER` moves.
fn moves_between_schemas(kind: ObjectKind) -> bool {
	matches!(
		kind,
		ObjectKind::Table
			| ObjectKind::View
			| ObjectKind::StoredProcedure
			| ObjectKind::Function
			| ObjectKind::Synonym
			| ObjectKind::Sequence
			| ObjectKind::Type
			| ObjectKind::Queue
	)
}

/// dbo, guest, `INFORMATION_SCHEMA`, sys and the fixed roles' schemas, by `schema_id`.
fn built_in_schema(id: i64) -> bool {
	id <= 4 || (16384..=16399).contains(&id)
}

/// Delete a schema (asked first). SQL Server refuses one that still holds objects.
#[allow(clippy::too_many_arguments, reason = "the contexts the menu already holds")]
fn drop_schema(
	api: Api,
	docs: Documents,
	confirm: ssmw_ui_kit::Confirm,
	open: crate::workspace::OpenServers,
	reload: Option<crate::features::explorer::tree::ExplorerReload>,
	connection: ConnectionId,
	database: String,
	schema: String,
) {
	let question = t!(
		"Delete the schema {0}? SQL Server refuses while it holds objects.",
		0 = schema.clone()
	);
	crate::workspace::confirm_change(
		confirm,
		open,
		connection,
		&question,
		t!("Delete schema"),
		true,
		move || {
			spawn_local(async move {
				let call = ssmw_protocol::SecurityCall::DropSchema {
					connection,
					database: database.clone(),
					name: schema.clone(),
				};
				match api.call(call).await {
					Ok(_) => {
						crate::notices::tell(
							crate::notices::Kind::Ok,
							&t!("Schema {0} deleted.", 0 = schema.clone()),
							"",
						);
						docs.close_schema(connection, &database, &schema);
						if let Some(reload) = reload {
							reload.folder(connection, ObjectKind::SchemasFolder);
						}
					}
					Err(e) => crate::notices::tell(
						crate::notices::Kind::Bad,
						&t!("Couldn't delete the schema {0}", 0 = schema),
						&e.message,
					),
				}
			});
		},
	);
}

/// Delete a credential (asked first): a server one (`database: None`), which SQL Server refuses while logins map to
/// it, or a database scoped one, refused while external data sources use it.
#[allow(clippy::too_many_arguments, reason = "the contexts the menu already holds")]
fn drop_credential(
	api: Api,
	docs: Documents,
	confirm: ssmw_ui_kit::Confirm,
	open: crate::workspace::OpenServers,
	reload: Option<crate::features::explorer::tree::ExplorerReload>,
	connection: ConnectionId,
	database: Option<String>,
	name: String,
) {
	let question = if database.is_some() {
		t!(
			"Delete the database scoped credential {0}? SQL Server refuses while external data sources or models use it.",
			0 = name.clone()
		)
	} else {
		t!(
			"Delete the credential {0}? Agent proxies and backups to URL that sign in with it stop working; SQL Server refuses while logins are mapped to it.",
			0 = name.clone()
		)
	};
	crate::workspace::confirm_change(
		confirm,
		open,
		connection,
		&question,
		t!("Delete credential"),
		true,
		move || {
			spawn_local(async move {
				let call = ssmw_protocol::SecurityCall::DropCredential {
					connection,
					database: database.clone(),
					name: name.clone(),
				};
				match api.call(call).await {
					Ok(_) => {
						crate::notices::tell(
							crate::notices::Kind::Ok,
							&t!("Credential {0} deleted.", 0 = name.clone()),
							"",
						);
						docs.close_credential(connection, database.as_deref(), &name);
						if let Some(reload) = reload {
							let folder = if database.is_some() {
								ObjectKind::ScopedCredentialsFolder
							} else {
								ObjectKind::CredentialsFolder
							};
							reload.folder(connection, folder);
						}
					}
					Err(e) => crate::notices::tell(
						crate::notices::Kind::Bad,
						&t!("Couldn't delete the credential {0}", 0 = name),
						&e.message,
					),
				}
			});
		},
	);
}

/// The users every database has: not changed or deleted by hand.
fn built_in_user(name: &str) -> bool {
	["dbo", "guest", "sys", "INFORMATION_SCHEMA"].contains(&name)
}

/// The menu for `request` (lazy chunk).
pub(crate) fn panel(request: MenuRequest) -> AnyView {
	let menu = use_explorer_menu();
	let filters = crate::features::explorer::tree::use_explorer_filters();
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let can_write = use_context::<Role>().is_some_and(Role::can_write);
	let can_query = use_context::<Role>().is_some_and(Role::can_open_query_windows);
	let MenuRequest { x, y, connection, node } = request;
	let server = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).cloned());
	// Azure SQL Database has no BACKUP / RESTORE (backups are automatic) and no msdb history.
	let backups_here = server
		.as_ref()
		.is_none_or(|s| s.info.engine != ssmw_domain::server::Engine::AzureSqlDatabase);
	// Attach, detach and offline need the server's own files: not on Azure.
	let on_premises = server
		.as_ref()
		.is_none_or(|s| s.info.engine == ssmw_domain::server::Engine::SqlServer);
	let Some(server) = server.map(|s| s.name) else {
		return ().into_any();
	};
	let target = StoredValue::new((server, node.reference.clone()));

	let script = move |run: bool| {
		let (server, reference) = target.get_value();
		open_rows(api, docs, connection, server, reference, run);
	};
	// Script As CREATE / ALTER / DROP: the stored definition, opened (not run) in a new window.
	let script_as = move |how: ScriptAs| {
		let (server, reference) = target.get_value();
		let Some(kind) = module_kind(reference.kind) else {
			return;
		};
		spawn_local(async move {
			let stored = if how == ScriptAs::Drop {
				None
			} else {
				match api
					.call(ExplorerCall::Definition {
						connection,
						node: reference.clone(),
					})
					.await
				{
					Ok(Reply::Definition(d)) => d,
					Ok(_) => None,
					Err(e) => {
						// Show why (busy, no access, …) rather than guessing.
						let text = format!(
							"-- Couldn't read the definition: {}\n",
							ssmw_tsql::comment_text(&e.message)
						);
						docs.open_query(connection, server, reference.database.clone(), Some(text));
						return;
					}
				}
			};
			let object = match kind {
				ModuleKind::Trigger => reference.child.clone(),
				_ => reference.name.clone(),
			}
			.unwrap_or_default();
			let database = reference.database.clone().unwrap_or_default();
			let schema = reference.schema.clone().unwrap_or_default();
			let text = script_module(how, kind, &database, &schema, &object, stored.as_ref()).unwrap_or_else(|e| {
				format!(
					"-- {}\n",
					ssmw_tsql::comment_text(&format!("Can't script {object}: {e}"))
				)
			});
			docs.open_query(connection, server, reference.database.clone(), Some(text));
		});
	};
	// Tables: CREATE from the catalog (columns, constraints, indexes), DROP IF EXISTS, or both. An index, key or
	// constraint node: just that one, from its table's definition.
	let script_table = move |create: bool, drop: bool| {
		let (server, reference) = target.get_value();
		spawn_local(async move {
			let (schema, name) = (
				reference.schema.clone().unwrap_or_default(),
				reference.name.clone().unwrap_or_default(),
			);
			// The definition first: a DROP is only offered with the CREATE that brings the table back.
			let call = ExplorerCall::TableDefinition {
				connection,
				node: reference.clone(),
			};
			let definition = match api.call(call).await {
				Ok(Reply::TableDefinition(Some(def))) => Ok(def),
				Ok(_) => Err(format!("-- {} wasn't found.\n", ssmw_tsql::comment_text(&name))),
				Err(e) => Err(format!(
					"-- Couldn't read the table: {}\n",
					ssmw_tsql::comment_text(&e.message)
				)),
			};
			let part = is_table_part(reference.kind).then(|| reference.child.clone()).flatten();
			let text = match definition {
				Err(comment) => comment,
				Ok(def) if part.is_some() => {
					let part = part.unwrap_or_default();
					ssmw_scripting::table::script_part(&def, &part, create, drop)
						.unwrap_or_else(|e| format!("-- {}\n", ssmw_tsql::comment_text(&format!("Can't script {part}: {e}"))))
				}
				Ok(def) => {
					let created = ssmw_scripting::table::create_table(&def);
					let dropped = ssmw_scripting::table::drop_table(&schema, &name, def.system_versioned);
					match (create, drop, created, dropped) {
						(true, true, Ok(c), Ok(d)) => format!("{d}{c}"),
						(true, false, Ok(c), _) => c,
						(false, true, _, Ok(d)) => d,
						(true, _, Err(e), _) | (_, true, _, Err(e)) => {
							format!("-- {}\n", ssmw_tsql::comment_text(&format!("Can't script {name}: {e}")))
						}
						(false, false, ..) => String::new(),
					}
				}
			};
			docs.open_query(connection, server, reference.database.clone(), Some(text));
		});
	};
	// Logins, users, roles, schemas, synonyms, sequences, types: the server composes the script (never a password or
	// SID).
	let script_object = move |action: ScriptAction| {
		let (server, reference) = target.get_value();
		spawn_local(async move {
			let name = reference.name.clone().unwrap_or_default();
			let call = ExplorerCall::ScriptObject {
				connection,
				node: reference.clone(),
				action,
			};
			let text = match api.call(call).await {
				Ok(Reply::ObjectScript(script)) => script,
				Ok(_) => String::new(),
				Err(e) => format!(
					"-- {}\n",
					ssmw_tsql::comment_text(&format!("Can't script {name}: {}", e.message))
				),
			};
			docs.open_query(connection, server, reference.database.clone(), Some(text));
		});
	};
	// One line of the "Script as" submenu.
	let object =
		|icon: &'static str, label: &str, action: ScriptAction| MenuItem::new(icon, label, move || script_object(action));
	let table = |label: &str, create: bool, drop: bool| MenuItem::new("", label, move || script_table(create, drop));
	let module = |label: &str, how: ScriptAs| MenuItem::new("", label, move || script_as(how));

	let kind = node.reference.kind;
	let database = node.reference.database.clone();
	let mut items = Vec::new();
	let mut runs = None;
	// Readers select rows too (a query that reads); editing them needs an operator.
	if can_query && is_row_source(kind) {
		items.push(MenuItem::new(
			"table-2",
			t!("Select Top {TOP_ROWS} Rows", TOP_ROWS = TOP_ROWS),
			move || script(true),
		));
		runs =
			crate::features::explorer::tree::drag_name(&node).map(|name| format!("SELECT TOP ({TOP_ROWS}) … FROM {name}"));
		if can_write && kind == ObjectKind::Table {
			let r = node.reference.clone();
			items.push(MenuItem::new("pencil-line", t!("Edit Top 200 Rows"), move || {
				if let (Some(db), Some(schema), Some(name)) = (r.database.clone(), r.schema.clone(), r.name.clone()) {
					docs.open_edit_rows(connection, db, schema, name);
				}
			}));
		}
		if matches!(kind, ObjectKind::Table | ObjectKind::View)
			&& let (Some(db), Some(schema), Some(name)) = (
				database.clone(),
				node.reference.schema.clone(),
				node.reference.name.clone(),
			) {
			if can_write && kind == ObjectKind::Table {
				let (db, table) = (db.clone(), Some((schema.clone(), name.clone())));
				items.push(MenuItem::new("file-input", t!("Import Data…"), move || {
					docs.open_movement(connection, db.clone(), Tool::Import { table: table.clone() });
				}));
			}
			items.push(MenuItem::new("download", t!("Export Data…"), move || {
				let (schema, name) = (schema.clone(), name.clone());
				docs.open_movement(connection, db.clone(), Tool::Export { schema, name });
			}));
		}
		// Readers may look at it.
		if kind == ObjectKind::Table {
			let r = node.reference.clone();
			items.push(MenuItem::new("columns-3", t!("Design"), move || {
				if let (Some(db), Some(schema)) = (r.database.clone(), r.schema.clone()) {
					docs.open_table_design(connection, db, schema, r.name.clone());
				}
			}));
		}
		items.push(MenuItem::Rule);
	}
	// Everyone may look at a login; changing it needs an operator (and the dialog says so).
	if kind == ObjectKind::Login {
		let login = node.reference.name.clone();
		items.push(MenuItem::new("user", t!("Properties"), move || {
			docs.open_login(connection, login.clone());
		}));
		items.push(MenuItem::Rule);
	}
	if matches!(kind, ObjectKind::ServerRole | ObjectKind::DatabaseRole)
		&& let Some(role) = node.reference.name.clone()
	{
		let db = (kind == ObjectKind::DatabaseRole)
			.then(|| node.reference.database.clone())
			.flatten();
		items.push(MenuItem::new("users", t!("Properties"), move || {
			docs.open_role(connection, db.clone(), Some(role.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	if matches!(kind, ObjectKind::Credential | ObjectKind::ScopedCredential)
		&& let Some(name) = node.reference.name.clone()
	{
		let db = (kind == ObjectKind::ScopedCredential)
			.then(|| node.reference.database.clone())
			.flatten();
		items.push(MenuItem::new("key-round", t!("Properties"), move || {
			docs.open_credential(connection, db.clone(), Some(name.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	let key_kind = match kind {
		ObjectKind::Certificate => Some(ssmw_domain::keys::KeyKind::Certificate),
		ObjectKind::AsymmetricKey => Some(ssmw_domain::keys::KeyKind::AsymmetricKey),
		ObjectKind::SymmetricKey => Some(ssmw_domain::keys::KeyKind::SymmetricKey),
		_ => None,
	};
	if let (Some(key_kind), Some(db), Some(name)) =
		(key_kind, node.reference.database.clone(), node.reference.name.clone())
	{
		items.push(MenuItem::new("key-round", t!("Properties"), move || {
			docs.open_key(connection, db.clone(), key_kind, name.clone());
		}));
		items.push(MenuItem::Rule);
	}
	if kind == ObjectKind::Schema
		&& let (Some(db), Some(schema)) = (node.reference.database.clone(), node.reference.name.clone())
	{
		items.push(MenuItem::new("layers", t!("Properties"), move || {
			docs.open_schema(connection, db.clone(), Some(schema.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	if kind == ObjectKind::User
		&& let (Some(db), Some(user)) = (node.reference.database.clone(), node.reference.name.clone())
	{
		let (db2, user2) = (db.clone(), user.clone());
		items.push(MenuItem::new("user", t!("Properties"), move || {
			docs.open_user(connection, db.clone(), Some(user.clone()));
		}));
		items.push(MenuItem::new("shield-check", t!("Securables"), move || {
			docs.open_permissions(connection, Some(db2.clone()), Subject::Grantee(user2.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	// Fixed roles take no permissions (SQL Server's own are theirs).
	if kind == ObjectKind::DatabaseRole
		&& node.detail.as_deref() != Some("fixed")
		&& let (Some(db), Some(role)) = (node.reference.database.clone(), node.reference.name.clone())
	{
		items.push(MenuItem::new("shield-check", t!("Securables"), move || {
			docs.open_permissions(connection, Some(db.clone()), Subject::Grantee(role.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	// Azure SQL Database has no server permissions to change.
	if matches!(kind, ObjectKind::Login | ObjectKind::ServerRole)
		&& backups_here
		&& node.detail.as_deref() != Some("fixed")
		&& let Some(name) = node.reference.name.clone()
	{
		items.push(MenuItem::new("shield-check", t!("Securables"), move || {
			docs.open_permissions(connection, None, Subject::Grantee(name.clone()));
		}));
		items.push(MenuItem::Rule);
	}
	if can_write {
		if kind == ObjectKind::TablesFolder
			&& let Some(db) = node.reference.database.clone()
		{
			items.push(MenuItem::new("table-2", t!("New Table…"), move || {
				docs.open_table_design(connection, db.clone(), "dbo".to_owned(), None);
			}));
		}
		if kind == ObjectKind::LoginsFolder {
			items.push(MenuItem::new("user-plus", t!("New Login…"), move || {
				docs.open_login(connection, None);
			}));
		}
		if kind == ObjectKind::UsersFolder
			&& let Some(db) = node.reference.database.clone()
		{
			items.push(MenuItem::new("user-plus", t!("New User…"), move || {
				docs.open_user(connection, db.clone(), None);
			}));
		}
		if kind == ObjectKind::ServerRolesFolder {
			items.push(MenuItem::new("users", t!("New Server Role…"), move || {
				docs.open_role(connection, None, None);
			}));
		}
		if kind == ObjectKind::DatabaseRolesFolder
			&& let Some(db) = node.reference.database.clone()
		{
			items.push(MenuItem::new("users", t!("New Database Role…"), move || {
				docs.open_role(connection, Some(db.clone()), None);
			}));
		}
		if kind == ObjectKind::SchemasFolder
			&& let Some(db) = node.reference.database.clone()
		{
			items.push(MenuItem::new("layers", t!("New Schema…"), move || {
				docs.open_schema(connection, db.clone(), None);
			}));
		}
		if kind == ObjectKind::CredentialsFolder {
			items.push(MenuItem::new("key-round", t!("New Credential…"), move || {
				docs.open_credential(connection, None, None);
			}));
		}
		if kind == ObjectKind::ScopedCredentialsFolder
			&& let Some(db) = node.reference.database.clone()
		{
			items.push(MenuItem::new(
				"key-round",
				t!("New Database Scoped Credential…"),
				move || {
					docs.open_credential(connection, Some(db.clone()), None);
				},
			));
		}
		// Linked servers (SQL Server and Managed Instance; the folder isn't there on Azure SQL Database).
		if kind == ObjectKind::LinkedServersFolder {
			items.push(MenuItem::new("link", t!("New Linked Server…"), move || {
				docs.open_linked_server(connection, None);
			}));
		}
		if kind == ObjectKind::LinkedServer
			&& let Some(name) = node.reference.name.clone()
		{
			items.push(MenuItem::new("link", t!("Properties"), move || {
				docs.open_linked_server(connection, Some(name.clone()));
			}));
			items.push(MenuItem::Rule);
		}
		// A database's Security folder: masking and row-level security, which have no folder of their own.
		if kind == ObjectKind::DatabaseSecurityFolder
			&& let Some(db) = node.reference.database.clone()
		{
			let db2 = db.clone();
			items.push(MenuItem::new("eye", t!("Data Masking…"), move || {
				docs.open_data_security(connection, db.clone(), false);
			}));
			items.push(MenuItem::new("list-filter", t!("Row-Level Security…"), move || {
				docs.open_data_security(connection, db2.clone(), true);
			}));
		}
		if kind == ObjectKind::DatabasesFolder {
			items.push(MenuItem::new("database", t!("New Database…"), move || {
				docs.open_new_database(connection);
			}));
		}
		{
			let db = database.clone();
			items.push(
				MenuItem::new("file-code", t!("New Query"), move || {
					docs.open_query(connection, target.with_value(|t| t.0.clone()), db.clone(), None);
				})
				.keys("Ctrl Alt N"),
			);
		}
		// "Script as": only what applies to this kind of object.
		let mut script_as_items = Vec::new();
		if is_row_source(kind) {
			script_as_items.extend([
				MenuItem::new("", t!("Script as SELECT"), move || script(false)),
				object("", t!("Script as INSERT"), ScriptAction::Insert),
				object("", t!("Script as UPDATE"), ScriptAction::Update),
				object("", t!("Script as DELETE"), ScriptAction::Delete),
				MenuItem::Rule,
			]);
		}
		if kind == ObjectKind::Table || is_table_part(kind) {
			script_as_items.extend([
				table(t!("Script as CREATE"), true, false),
				table(t!("Script as DROP"), false, true),
				table(t!("Script as DROP and CREATE"), true, true),
			]);
		}
		if is_server_scripted(kind) {
			script_as_items.extend([
				object("", t!("Script as CREATE"), ScriptAction::Create),
				object("", t!("Script as DROP"), ScriptAction::Drop),
				object("", t!("Script as DROP and CREATE"), ScriptAction::DropAndCreate),
			]);
		}
		if module_kind(kind).is_some() {
			script_as_items.extend([
				module(t!("Script as CREATE"), ScriptAs::Create),
				module(t!("Script as ALTER"), ScriptAs::Alter),
				module(t!("Script as DROP"), ScriptAs::Drop),
			]);
			if kind == ObjectKind::StoredProcedure {
				script_as_items.push(object("", t!("Script as EXECUTE"), ScriptAction::Execute));
			}
		}
		if !script_as_items.is_empty() {
			items.push(MenuItem::sub("file-code", t!("Script as"), script_as_items));
		}
		if moves_between_schemas(kind)
			&& let (Some(db), Some(schema), Some(name)) = (
				node.reference.database.clone(),
				node.reference.schema.clone(),
				node.reference.name.clone(),
			) && schema != "sys"
		{
			items.push(MenuItem::new("layers", t!("Move to Another Schema…"), move || {
				docs.open_move_objects(connection, db.clone(), schema.clone(), Some(name.clone()));
			}));
		}
		items.push(MenuItem::Rule);

		let db = StoredValue::new(database.clone());
		if kind == ObjectKind::Database && backups_here {
			items.extend([
				MenuItem::new("archive", t!("Back Up…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_backup(connection, db);
					}
				}),
				MenuItem::new("archive-restore", t!("Restore…"), move || {
					docs.open_restore(connection, db.get_value());
				}),
				MenuItem::new("history", t!("Backup History…"), move || {
					docs.open_backup_history(connection, db.get_value());
				}),
				MenuItem::Rule,
			]);
		}
		if kind == ObjectKind::DatabasesFolder && on_premises {
			items.push(MenuItem::new("plug", t!("Attach…"), move || {
				docs.open_attach(connection);
			}));
		}
		if kind == ObjectKind::DatabasesFolder && backups_here {
			items.extend([
				MenuItem::new("archive-restore", t!("Restore Database…"), move || {
					docs.open_restore(connection, None);
				}),
				MenuItem::new("archive", t!("Back Up Databases…"), move || {
					docs.open_multi_backup(connection);
				}),
				MenuItem::new("history", t!("Backup History…"), move || {
					docs.open_backup_history(connection, None);
				}),
				MenuItem::Rule,
			]);
		}
		if kind == ObjectKind::Database {
			items.extend([
				MenuItem::new("database", t!("Properties"), move || {
					if let Some(db) = db.get_value() {
						docs.open_database_properties(connection, db);
					}
				}),
				MenuItem::new("workflow", t!("Database Diagram"), move || {
					if let Some(db) = db.get_value() {
						docs.open_movement(connection, db, Tool::Diagram);
					}
				}),
				MenuItem::new("file-code", t!("Generate Scripts…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_movement(connection, db, Tool::Scripts);
					}
				}),
				MenuItem::new("columns-2", t!("Compare…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_movement(connection, db, Tool::Compare);
					}
				}),
			]);
			if can_write {
				items.push(MenuItem::new("file-input", t!("Import Data…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_movement(connection, db, Tool::Import { table: None });
					}
				}));
			}
			items.extend([
				MenuItem::sub("wrench", t!("Tasks"), database_tasks(docs, connection, db, on_premises)),
				MenuItem::new("pencil", t!("Rename…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_database_task(connection, db, ssmw_domain::database::TaskKind::Rename);
					}
				}),
				MenuItem::new("trash-2", t!("Delete…"), move || {
					if let Some(db) = db.get_value() {
						docs.open_database_task(connection, db, ssmw_domain::database::TaskKind::Delete);
					}
				}),
				MenuItem::new("gauge", t!("Query Store"), move || {
					if let Some(db) = db.get_value() {
						docs.open_query_store(connection, db);
					}
				}),
				MenuItem::new("chart-column", t!("Reports"), move || {
					if let Some(db) = db.get_value() {
						docs.open_reports(connection, db);
					}
				}),
				MenuItem::new("lock-keyhole", t!("Database Encryption"), move || {
					if let Some(db) = db.get_value() {
						docs.open_encryption(connection, db);
					}
				}),
			]);
		}
		if kind == ObjectKind::Server {
			// Azure SQL Database's logical server has none of these.
			if backups_here {
				items.push(MenuItem::new("server-cog", t!("Properties"), move || {
					target.with_value(|t| docs.open_server_properties(connection, &t.0));
				}));
			}
			items.push(MenuItem::new("activity", t!("Activity Monitor"), move || {
				target.with_value(|t| docs.open_activity_monitor(connection, &t.0));
			}));
			items.push(MenuItem::new("chart-column", t!("Server reports"), move || {
				target.with_value(|t| docs.open_server_reports(connection, &t.0));
			}));
			if backups_here {
				items.push(MenuItem::new(
					"sliders-horizontal",
					t!("Server Configuration"),
					move || {
						target.with_value(|t| docs.open_server_config(connection, &t.0));
					},
				));
			}
		}
		// An index: its maintenance statement in a query window (Rebuild also enables a disabled index).
		if kind == ObjectKind::Index {
			let maintain = move |action: Option<IndexAction>| {
				let (server, r) = target.get_value();
				let (schema, table, index) = (
					r.schema.clone().unwrap_or_default(),
					r.name.clone().unwrap_or_default(),
					r.child.clone().unwrap_or_default(),
				);
				let text = match action {
					Some(action) => index_maintenance(&schema, &table, &index, action, false),
					None => disable_index(&schema, &table, &index),
				}
				.unwrap_or_else(|e| {
					format!(
						"-- {}\n",
						ssmw_tsql::comment_text(&format!("Can't script {index}: {e}"))
					)
				});
				docs.open_query(connection, server, r.database.clone(), Some(text));
			};
			items.extend([
				MenuItem::new("wrench", t!("Rebuild"), move || maintain(Some(IndexAction::Rebuild))),
				MenuItem::new("refresh-cw", t!("Reorganize"), move || {
					maintain(Some(IndexAction::Reorganize));
				}),
				MenuItem::new("ban", t!("Disable"), move || maintain(None)),
				MenuItem::Rule,
			]);
		}
		// sa (also renamed: the server refuses it) and SQL Server's own ##…## logins stay.
		if kind == ObjectKind::Login
			&& let Some(login) = node.reference.name.clone()
			&& login != "sa"
			&& !(login.starts_with("##") && login.ends_with("##"))
		{
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					drop_login(api, docs, confirm, open, reload, connection, login.clone());
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		if kind == ObjectKind::User
			&& let (Some(db), Some(user)) = (node.reference.database.clone(), node.reference.name.clone())
			&& !built_in_user(&user)
		{
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					drop_user(api, docs, confirm, open, reload, connection, db.clone(), user.clone());
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		if matches!(kind, ObjectKind::ServerRole | ObjectKind::DatabaseRole)
			&& let Some(role) = node.reference.name.clone()
			// The fixed roles (the tree marks them) and public stay; the server refuses them anyway.
			&& node.detail.as_deref() != Some("fixed")
			&& role != "public"
		{
			let db = (kind == ObjectKind::DatabaseRole)
				.then(|| node.reference.database.clone())
				.flatten();
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					drop_role(api, docs, confirm, open, reload, connection, db.clone(), role.clone());
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		if kind == ObjectKind::Schema
			&& let (Some(db), Some(schema)) = (node.reference.database.clone(), node.reference.name.clone())
			// The schemas every database has (by id, as SQL Server numbers them) stay.
			&& !node.reference.object_id.is_some_and(built_in_schema)
		{
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					drop_schema(api, docs, confirm, open, reload, connection, db.clone(), schema.clone());
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		if matches!(kind, ObjectKind::Credential | ObjectKind::ScopedCredential)
			&& let Some(name) = node.reference.name.clone()
			// SQL Server's own ##…## credentials stay.
			&& !name.starts_with("##")
		{
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			let db = (kind == ObjectKind::ScopedCredential)
				.then(|| node.reference.database.clone())
				.flatten();
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					drop_credential(api, docs, confirm, open, reload, connection, db.clone(), name.clone());
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		if kind == ObjectKind::JobsFolder {
			items.push(MenuItem::new("plus", t!("New Job…"), move || {
				docs.open_job(connection, None, None);
			}));
		}
		if kind == ObjectKind::Job
			&& let Some(name) = node.reference.name.clone()
		{
			items.push(MenuItem::new("calendar-clock", t!("Properties"), move || {
				docs.open_job(connection, None, Some(name.clone()));
			}));
			items.push(MenuItem::Rule);
		}
		// Database Mail and Resource Governor open their page.
		if kind == ObjectKind::DatabaseMail {
			items.push(MenuItem::new(
				"message-square-text",
				t!("Configure Database Mail…"),
				move || {
					docs.open_database_mail(connection);
				},
			));
		}
		if kind == ObjectKind::ResourceGovernor {
			items.push(MenuItem::new("gauge", t!("Properties"), move || {
				docs.open_resource_governor(connection);
			}));
		}
		// Extended Events: New Session… on the folder; on a session Properties, Watch Live Data, Start / Stop and
		// Delete….
		if kind == ObjectKind::ExtendedEventsFolder {
			items.push(MenuItem::new("plus", t!("New Session…"), move || {
				docs.open_xe_session(connection, None);
			}));
		}
		if kind == ObjectKind::XeSession
			&& let Some(name) = node.reference.name.clone()
		{
			let running = node.state == ssmw_domain::objects::NodeState::Normal;
			let system = ssmw_domain::xevents::is_system_session(&name);
			let confirm = ssmw_ui_kit::use_confirm();
			let reload = use_context::<crate::features::explorer::tree::ExplorerReload>();
			let (shown, watched) = (name.clone(), name.clone());
			items.push(MenuItem::new("settings-2", t!("Properties"), move || {
				docs.open_xe_session(connection, Some(shown.clone()));
			}));
			items.push(MenuItem::new("activity", t!("Watch Live Data"), move || {
				docs.open_xe_data(connection, watched.clone());
			}));
			let switched = name.clone();
			let switch = move || {
				let name = switched.clone();
				spawn_local(async move {
					let call = ssmw_protocol::DiagnosticsCall::XeState {
						connection,
						name: name.clone(),
						start: !running,
					};
					match api.call(call).await {
						Ok(_) => {
							let text = if running {
								t!("Session {0} stopped.", 0 = name)
							} else {
								t!("Session {0} started.", 0 = name)
							};
							crate::notices::tell(crate::notices::Kind::Ok, &text, "");
							if let Some(reload) = reload {
								reload.folder(connection, ObjectKind::ExtendedEventsFolder);
							}
						}
						Err(e) => crate::notices::tell(
							crate::notices::Kind::Bad,
							&t!("Couldn't change the session {0}", 0 = name),
							&e.message,
						),
					}
				});
			};
			// On a production server every start and stop asks; SQL Server's own sessions ask everywhere.
			let (label, icon_name, verb) = if running {
				(t!("Stop Session"), "square", t!("Stop"))
			} else {
				(t!("Start Session"), "play", t!("Start"))
			};
			let asked = name.clone();
			items.push(MenuItem::new(icon_name, label, move || {
				let question = match (running, system) {
					(true, true) => t!(
						"Stop the session {0}? It is SQL Server's own: support relies on what it keeps.",
						0 = asked.clone()
					),
					(true, false) => t!("Stop the session {0}?", 0 = asked.clone()),
					(false, _) => t!("Start the session {0}?", 0 = asked.clone()),
				};
				crate::workspace::confirm_change(
					confirm,
					open,
					connection,
					&question,
					verb,
					running && system,
					switch.clone(),
				);
			}));
			items.push(
				MenuItem::new("trash-2", t!("Delete…"), move || {
					let question = crate::features::monitoring::xe_session::delete_question(&name);
					let script = ssmw_scripting::xevents::xe_drop_script(&name);
					let server = target.with_value(|t| t.0.clone());
					crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
						docs.open_query_and_run_then(connection, server, None, script, ObjectKind::ExtendedEventsFolder);
					});
				})
				.danger(),
			);
			items.push(MenuItem::Rule);
		}
		// Operators, alerts and proxies: New… on their folder, Properties and Delete… on one.
		let agent_object = match kind {
			ObjectKind::AlertsFolder | ObjectKind::Alert => Some((ObjectKind::Alert, t!("New Alert…"))),
			ObjectKind::OperatorsFolder | ObjectKind::Operator => Some((ObjectKind::Operator, t!("New Operator…"))),
			ObjectKind::ProxiesFolder | ObjectKind::Proxy => Some((ObjectKind::Proxy, t!("New Proxy…"))),
			_ => None,
		};
		if let Some((object, new)) = agent_object {
			let confirm = ssmw_ui_kit::use_confirm();
			if kind == object
				&& let Some(name) = node.reference.name.clone()
			{
				let shown = name.clone();
				items.push(MenuItem::new("settings-2", t!("Properties"), move || {
					docs.open_agent_object(connection, object, Some(shown.clone()));
				}));
				items.push(
					MenuItem::new("trash-2", t!("Delete…"), move || {
						let (question, script) = match object {
							ObjectKind::Alert => (
								t!("Delete the alert {0}?", 0 = name.clone()),
								ssmw_scripting::agent_objects::alert_drop_script(&name),
							),
							ObjectKind::Operator => (
								t!(
									"Delete the operator {0}? The alerts and jobs that tell it stop telling anyone.",
									0 = name.clone()
								),
								ssmw_scripting::agent_objects::operator_drop_script(&name),
							),
							_ => (
								t!(
									"Delete the proxy {0}? SQL Server refuses while job steps run in it.",
									0 = name.clone()
								),
								ssmw_scripting::agent_objects::proxy_drop_script(&name),
							),
						};
						let server = target.with_value(|t| t.0.clone());
						let folder = match object {
							ObjectKind::Alert => ObjectKind::AlertsFolder,
							ObjectKind::Operator => ObjectKind::OperatorsFolder,
							_ => ObjectKind::ProxiesFolder,
						};
						crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
							docs.open_query_and_run_then(connection, server, Some("msdb".into()), script, folder);
						});
					})
					.danger(),
				);
				items.push(MenuItem::Rule);
			} else if kind != object {
				items.push(MenuItem::new("plus", new, move || {
					docs.open_agent_object(connection, object, None);
				}));
			}
		}
		if matches!(kind, ObjectKind::AgentFolder | ObjectKind::JobsFolder) {
			items.extend([
				MenuItem::new("calendar-clock", t!("Job Activity Monitor"), move || {
					target.with_value(|t| docs.open_job_activity(connection, &t.0));
				}),
				MenuItem::new("file-text", t!("View Agent Log"), move || {
					docs.open_log(connection, LogKind::Agent, 0);
				}),
			]);
		}
		if matches!(kind, ObjectKind::ErrorLogsFolder | ObjectKind::ErrorLog) {
			let archive = (kind == ObjectKind::ErrorLog)
				.then(|| node.reference.object_id.and_then(|id| i32::try_from(id).ok()))
				.flatten()
				.unwrap_or(0);
			items.push(MenuItem::new("file-text", t!("View SQL Server Log"), move || {
				docs.open_log(connection, LogKind::SqlServer, archive);
			}));
		}
	}
	items.push(MenuItem::Rule);
	if kind.is_folder() && node.expandable {
		let key = StoredValue::new((connection, node.reference.clone()));
		items.push(MenuItem::new("funnel", t!("Filter…"), move || {
			filters.update(|f| {
				f.entry(key.get_value()).or_default();
			});
		}));
		if filters.with_untracked(|f| key.with_value(|k| f.contains_key(k))) {
			items.push(MenuItem::new("x", t!("Remove filter"), move || {
				filters.update(|f| {
					key.with_value(|k| f.remove(k));
				});
			}));
		}
	}
	if kind == ObjectKind::Server {
		items.push(MenuItem::new("unplug", t!("Disconnect"), move || {
			crate::workspace::disconnect(api, open, docs, connection);
		}));
	}
	if let Some(on) = securable(&node.reference).filter(|s| !s.kind.on_server() || backups_here) {
		let db = node.reference.database.clone();
		items.push(MenuItem::new("shield-check", t!("Permissions"), move || {
			let db = db.clone().filter(|_| !on.kind.on_server());
			docs.open_permissions(connection, db, Subject::Securable(on.clone()));
		}));
	}
	let details = StoredValue::new(node);
	items.push(
		MenuItem::new("list", t!("Details"), move || {
			docs.open_details(connection, details.get_value());
		})
		.keys("F7"),
	);

	view! {
		<Menu items=items at=(x, y) label=t!("Object actions") on_close=Callback::new(move |()| menu.set(None)) runs=runs />
	}
	.into_any()
}

/// A database's Tasks submenu; `on_premises`: SQL Server itself (Azure has no offline or detach).
fn database_tasks(
	docs: crate::documents::Documents,
	connection: ConnectionId,
	db: StoredValue<Option<String>>,
	on_premises: bool,
) -> Vec<MenuItem> {
	use ssmw_domain::database::TaskKind;
	let open = move |kind: TaskKind| {
		move || {
			if let Some(db) = db.get_value() {
				docs.open_database_task(connection, db, kind);
			}
		}
	};
	let mut items = Vec::new();
	if on_premises {
		items.push(MenuItem::new(
			"power-off",
			t!("Take Offline / Bring Online…"),
			open(TaskKind::OfflineOnline),
		));
	}
	items.push(MenuItem::new("scissors", t!("Shrink…"), open(TaskKind::Shrink)));
	if on_premises {
		items.push(MenuItem::new("unplug", t!("Detach…"), open(TaskKind::Detach)));
	}
	items
}
