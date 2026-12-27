//! WebSocket call dispatcher: protocol [`Call`]s → application use cases, one function per bounded context.

use async_trait::async_trait;
use ssmw_application::Error;
use ssmw_application::auth::UserChange;
use ssmw_application::connections::Workspace;
use ssmw_application::ports::QuerySink;
use ssmw_application::scope::CallScope;
use ssmw_domain::query::QueryEvent;
use ssmw_protocol::{
	AccountCall, AgentCall, ApiError, BackupCall, Call, CallId, CatalogCall, DiagnosticsCall, ExplorerCall, Packed,
	QueryCall, Reply, SecurityCall, ServerCall, ServerFrame,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::AppState;
use crate::api::api_error;

/// Longest history search text.
const MAX_SEARCH: usize = 200;

/// Where a call runs: its id, the socket's outbox for progress events, and its cancellation.
pub(crate) struct CallContext<'a> {
	pub(crate) id: CallId,
	pub(crate) outbox: &'a mpsc::Sender<ServerFrame>,
	pub(crate) cancel: &'a CancellationToken,
}

/// Streams query events to the socket; a full outbox slows the query down (backpressure up to SQL Server).
struct SocketSink {
	id: CallId,
	outbox: mpsc::Sender<ServerFrame>,
	/// The socket may come back (reconnect grace): a script goes on without it, and what it would have shown
	/// meanwhile is dropped. Otherwise a lost socket stops the script.
	outlives_socket: bool,
}

#[async_trait]
impl QuerySink for SocketSink {
	async fn send(&mut self, event: QueryEvent) -> bool {
		let delivered = self
			.outbox
			.send(ServerFrame::Event { id: self.id, event })
			.await
			.is_ok();
		delivered || self.outlives_socket
	}
}

pub(crate) async fn dispatch(
	state: &AppState,
	workspace: &Workspace,
	call: Call,
	ctx: CallContext<'_>,
) -> Result<Reply, ApiError> {
	run(state, workspace, call, ctx).await.map_err(api_error)
}

async fn run(state: &AppState, workspace: &Workspace, call: Call, ctx: CallContext<'_>) -> Result<Reply, Error> {
	// Everything SSMW itself asks a SQL Server runs in this scope: permission check, pooled session, deadline, and —
	// for reads — the browser's cancel. A call that changes something isn't abandoned half-way because the browser
	// cancelled or went away: once started it runs to its end (or its deadline).
	let uninterrupted = CancellationToken::new();
	let cancel = if call.read_only() { ctx.cancel } else { &uninterrupted };
	let scope = CallScope::new(workspace, cancel);
	match call {
		Call::Ping { nonce } => Ok(Reply::Pong { nonce }),
		Call::Catalog(call) => catalog_call(state, &scope, call).await,
		Call::Query(call) => query_call(state, &scope, call, ctx).await,
		Call::Explorer(call) => explorer_call(state, &scope, call).await,
		Call::Backup(call) => backup_call(state, &scope, call).await,
		Call::Diagnostics(call) => diagnostics_call(state, &scope, call).await,
		Call::Agent(call) => agent_call(state, &scope, call).await,
		Call::Server(call) => server_call(state, &scope, call).await,
		Call::Account(call) => account_call(state, &scope, call).await,
		Call::Security(call) => security_call(state, &scope, call).await,
	}
}

/// A script's text in the audit viewer, at most (bytes); the CSV export has it all.
const AUDIT_PREVIEW: usize = 8 * 1024;

/// SSMW's own accounts and the audit trail: the use cases check that the caller administers SSMW.
async fn account_call(state: &AppState, scope: &CallScope<'_>, call: AccountCall) -> Result<Reply, Error> {
	let actor = &scope.workspace.user;
	let auth = &state.auth;
	Ok(match call {
		AccountCall::Users => Reply::Users(auth.users(actor).await?),
		AccountCall::CreateUser {
			username,
			display_name,
			role,
			password,
		} => Reply::User(
			auth
				.create_user(actor, &username, &display_name, role, password.expose())
				.await?,
		),
		AccountCall::ChangeUser {
			id,
			display_name,
			role,
			disabled,
		} => Reply::User(
			auth
				.change_user(
					actor,
					id,
					UserChange {
						display_name,
						role,
						disabled,
					},
				)
				.await?,
		),
		AccountCall::RenameUser { id, username } => Reply::User(auth.rename_user(actor, id, &username).await?),
		AccountCall::DeleteUser { id } => {
			auth.delete_user(actor, id).await?;
			Reply::Done
		}
		AccountCall::ResetPassword { id, password } => {
			auth.reset_password(actor, id, password.expose()).await?;
			Reply::Done
		}
		AccountCall::Tokens => Reply::ApiTokens(auth.api_tokens(actor).await?),
		AccountCall::CreateToken { name, days, reads_only } => {
			let made = auth.create_api_token(actor, &name, days, reads_only).await?;
			Reply::TokenMade {
				token: made.token,
				text: made.text,
			}
		}
		AccountCall::DeleteToken { id } => {
			auth.delete_api_token(actor, id).await?;
			Reply::Done
		}
		AccountCall::Audit { before, text } => {
			let actor = auth.current(actor).await?;
			Reply::Audit(
				state
					.audit
					.page(
						&actor,
						before,
						&text,
						ssmw_application::audit::PAGE,
						Some(AUDIT_PREVIEW),
					)
					.await?,
			)
		}
	})
}

/// Saved servers and folders, and opening connections to them.
async fn catalog_call(state: &AppState, scope: &CallScope<'_>, call: CatalogCall) -> Result<Reply, Error> {
	let workspace = scope.workspace;
	let user = &workspace.user;
	Ok(match call {
		CatalogCall::Home => {
			let home = state.catalog.home(user).await?;
			Reply::Home {
				servers: home.servers,
				groups: home.groups,
				by_hand: home.by_hand,
				sharing: home.sharing,
				shared: home.shared,
			}
		}
		CatalogCall::SaveServer { server, secrets } => {
			let secrets = secrets.into_iter().map(|(i, s)| (i as usize, s)).collect();
			Reply::ServerSaved(state.catalog.save_server(user, server, secrets).await?)
		}
		CatalogCall::DeleteServer { id } => {
			state.catalog.delete_server(user, id).await?;
			Reply::Done
		}
		CatalogCall::ShareServer { id, with } => {
			state.catalog.share_server(user, id, with).await?;
			Reply::Done
		}
		CatalogCall::OrderServers { servers } => {
			state.catalog.order_servers(user, &servers).await?;
			Reply::Done
		}
		CatalogCall::OrderGroups { groups } => {
			state.catalog.order_groups(user, &groups).await?;
			Reply::Done
		}
		CatalogCall::SaveGroup { group } => Reply::GroupSaved(state.catalog.save_group(user, group).await?),
		CatalogCall::DeleteGroup { id } => {
			state.catalog.delete_group(user, id).await?;
			Reply::Done
		}
		CatalogCall::TestConnection {
			address,
			options,
			login,
			secret,
		} => match state.connections.test(user, address, &options, &login, secret).await {
			Ok(info) => Reply::Tested(info),
			Err(ssmw_application::Error::Connect { stage, message }) => Reply::TestFailed { stage, message },
			Err(e) => return Err(e),
		},
		CatalogCall::EntraStart {
			address,
			auth,
			with_code,
		} => {
			let (id, prompt) = state.entra.start(user, &address, &auth, with_code).await?;
			Reply::EntraPrompt { id, prompt }
		}
		CatalogCall::EntraWait { id } => {
			state.entra.wait(user, id, scope.cancel).await?;
			Reply::Done
		}
		CatalogCall::Connect { server, login, secret } => {
			let conn = state.connections.connect(workspace, server, login, secret).await?;
			Reply::Connected {
				connection: conn.id,
				server: conn.registration,
				info: conn.info.clone(),
				database: conn.database.clone(),
			}
		}
		CatalogCall::Reach { servers } => Reply::Reachability(state.connections.reach(user, &servers).await?),
		CatalogCall::Disconnect { connection } => {
			workspace.close(connection).await?;
			Reply::Done
		}
		CatalogCall::Export { passphrase } => {
			let file = state.transfer.export(user, passphrase).await?;
			Reply::File {
				name: file.file_name,
				bytes: file.bytes,
			}
		}
		CatalogCall::Import { bytes, passphrase } => {
			let summary = state.transfer.import(user, &bytes, passphrase).await?;
			Reply::Imported {
				servers: summary.servers,
				groups: summary.groups,
				warnings: summary.warnings,
			}
		}
		CatalogCall::Settings => Reply::Settings(state.settings.get(scope).await?),
		CatalogCall::SaveSettings { settings } => Reply::Settings(state.settings.save(scope, settings).await?),
	})
}

/// Query windows, their history, and saved scripts.
async fn query_call(
	state: &AppState,
	scope: &CallScope<'_>,
	call: QueryCall,
	ctx: CallContext<'_>,
) -> Result<Reply, Error> {
	let workspace = scope.workspace;
	Ok(match call {
		QueryCall::Open {
			connection,
			database,
			quiet,
		} => {
			let opened = state.queries.open(workspace, connection, database).await?;
			if quiet {
				workspace.keep_quiet(opened.id).await;
			}
			Reply::QueryOpened {
				query: opened.id,
				database: opened.database,
				spid: opened.spid,
			}
		}
		QueryCall::Execute {
			query,
			batches,
			max_rows,
		} => {
			let mut sink = SocketSink {
				id: ctx.id,
				outbox: ctx.outbox.clone(),
				outlives_socket: !state.config.session_grace.is_zero(),
			};
			Reply::Executed(
				state
					.queries
					.execute(workspace, query, &batches, max_rows, ctx.cancel, &mut sink)
					.await?,
			)
		}
		QueryCall::UseDatabase { query, database } => Reply::DatabaseChanged {
			database: state.queries.use_database(workspace, query, &database).await?,
		},
		QueryCall::History { search, limit } => {
			let search: String = search.chars().take(MAX_SEARCH).collect();
			Reply::QueryHistory(state.queries.history(workspace, &search, limit).await?)
		}
		QueryCall::ClearHistory => {
			state.queries.clear_history(workspace).await?;
			Reply::Done
		}
		QueryCall::SetOptions { query, options } => {
			state.queries.set_options(workspace, query, options).await?;
			Reply::Done
		}
		QueryCall::HistoryEntry { id } => Reply::QueryHistoryEntry(state.queries.history_entry(workspace, id).await?),
		QueryCall::Close { query } => {
			state.queries.close(workspace, query).await?;
			Reply::Done
		}
		QueryCall::State { query } => Reply::QueryState(state.queries.state(workspace, query, ctx.cancel).await?),
		QueryCall::Stop { query } => {
			state.queries.stop(workspace, query).await?;
			Reply::Done
		}
		QueryCall::ParsePlan { xml } => {
			let plan = ssmw_showplan::parse(&xml).map_err(|e| Error::Invalid(e.to_string()))?;
			Reply::Plan(Box::new(plan))
		}
		QueryCall::Scripts => Reply::Scripts(state.scripts.list(scope).await?),
		QueryCall::Templates => Reply::Templates(ssmw_application::templates::built_in(scope)?),
		QueryCall::Snippets => Reply::Snippets(state.scripts.snippets(scope).await?),
		QueryCall::OpenScript { id } => Reply::Script(state.scripts.open(scope, id).await?),
		QueryCall::SaveScript { path, text, replace } => {
			Reply::ScriptSaved(state.scripts.save(scope, path, &text, replace).await?)
		}
		QueryCall::RenameScript { id, path } => {
			state.scripts.rename(scope, id, &path).await?;
			Reply::Done
		}
		QueryCall::DeleteScript { id } => {
			state.scripts.delete(scope, id).await?;
			Reply::Done
		}
	})
}

/// Object Explorer: the tree, properties, definitions, completion metadata, rows to edit.
async fn explorer_call(state: &AppState, scope: &CallScope<'_>, call: ExplorerCall) -> Result<Reply, Error> {
	let explorer = &state.explorer;
	Ok(match call {
		ExplorerCall::Children { connection, node } => Reply::Children(explorer.children(scope, connection, &node).await?),
		ExplorerCall::Find { connection, text } => {
			let (found, more) = explorer.find(scope, connection, &text).await?;
			Reply::Found(found, more)
		}
		ExplorerCall::Properties { connection, node } => {
			Reply::Properties(explorer.properties(scope, connection, &node).await?)
		}
		ExplorerCall::Metadata { connection, database } => {
			Reply::Metadata(explorer.metadata(scope, connection, &database).await?)
		}
		ExplorerCall::MetadataVersion { connection, database } => {
			Reply::MetadataVersion(explorer.metadata_version(scope, connection, &database).await?)
		}
		ExplorerCall::ScriptObject {
			connection,
			node,
			action,
		} => Reply::ObjectScript(explorer.script_object(scope, connection, &node, action).await?),
		ExplorerCall::TableDefinition { connection, node } => {
			Reply::TableDefinition(explorer.table_definition(scope, connection, &node).await?.map(Box::new))
		}
		ExplorerCall::Outline { connection, database } => {
			Reply::Outline(Packed::new(&explorer.outline(scope, connection, &database).await?))
		}
		ExplorerCall::Diagram { connection, database } => {
			Reply::Diagram(Packed::new(&explorer.diagram(scope, connection, &database).await?))
		}
		ExplorerCall::TableForm {
			connection,
			database,
			schema,
			name,
		} => Reply::TableForm(Packed::new(
			&explorer
				.table_form(scope, connection, &database, &schema, name.as_deref())
				.await?,
		)),
		ExplorerCall::Definition { connection, node } => {
			Reply::Definition(explorer.definition(scope, connection, &node).await?)
		}
		ExplorerCall::EditRows {
			connection,
			database,
			schema,
			table,
			top,
		} => Reply::EditRows(
			explorer
				.edit_rows(scope, connection, &database, &schema, &table, top)
				.await?,
		),
		ExplorerCall::ResultSource {
			connection,
			database,
			statement,
		} => Reply::ResultSource(explorer.result_source(scope, connection, &database, &statement).await?),
	})
}

/// Backup and restore: history, media, credentials, certificates, running operations.
async fn backup_call(state: &AppState, scope: &CallScope<'_>, call: BackupCall) -> Result<Reply, Error> {
	let backups = &state.backups;
	Ok(match call {
		BackupCall::History { connection, database } => {
			Reply::BackupSets(backups.history(scope, connection, &database).await?)
		}
		BackupCall::SuspectPages { connection, database } => {
			Reply::SuspectPages(backups.suspect_pages(scope, connection, &database).await?)
		}
		BackupCall::Operations { connection } => Reply::BackupOperations(backups.operations(scope, connection).await?),
		BackupCall::StopOperation {
			connection,
			session_id,
			started,
		} => Reply::Stopped(backups.stop_operation(scope, connection, session_id, &started).await?),
		BackupCall::Credentials { connection } => Reply::BackupCredentials(backups.credentials(scope, connection).await?),
		BackupCall::CreateCredential { connection, credential } => {
			backups.create_credential(scope, connection, &credential).await?;
			Reply::Done
		}
		BackupCall::Certificate { connection, backup } => {
			backups.backup_certificate(scope, connection, &backup).await?;
			Reply::Done
		}
		BackupCall::Encryptors { connection } => Reply::BackupEncryptors(backups.encryptors(scope, connection).await?),
		BackupCall::Report { connection } => Reply::BackupReport(backups.report(scope, connection).await?),
		BackupCall::Records {
			connection,
			database,
			days,
		} => Reply::BackupRecords(backups.records(scope, connection, database.as_deref(), days).await?),
		BackupCall::Sets { connection, files, url } => {
			Reply::BackupSets(backups.sets(scope, connection, &files, url).await?)
		}
		BackupCall::Files {
			connection,
			files,
			url,
			position,
		} => Reply::BackupFiles(backups.files(scope, connection, &files, url, position).await?),
		BackupCall::Labels { connection, files, url } => {
			Reply::MediaLabels(backups.labels(scope, connection, &files, url).await?)
		}
		BackupCall::Marks { connection, database } => Reply::LogMarks(backups.marks(scope, connection, &database).await?),
		BackupCall::DatabaseFiles { connection, database } => {
			Reply::DatabaseFiles(backups.database_files(scope, connection, &database).await?)
		}
	})
}

/// Activity Monitor, live plans, Query Store and the standard reports.
async fn diagnostics_call(state: &AppState, scope: &CallScope<'_>, call: DiagnosticsCall) -> Result<Reply, Error> {
	let diagnostics = &state.diagnostics;
	Ok(match call {
		DiagnosticsCall::Processes { connection } => Reply::Processes(diagnostics.processes(scope, connection).await?),
		DiagnosticsCall::Locks { connection } => Reply::Locks(diagnostics.locks(scope, connection).await?),
		DiagnosticsCall::ServerStats { connection, expensive } => {
			Reply::ServerStats(diagnostics.server_stats(scope, connection, expensive).await?)
		}
		DiagnosticsCall::LivePlan { connection, session_id } => Reply::LivePlan(
			diagnostics
				.live_plan(scope, connection, session_id)
				.await?
				.map(Box::new),
		),
		DiagnosticsCall::KillSession {
			connection,
			session_id,
			login_time,
		} => Reply::Killed(
			diagnostics
				.kill_session(scope, connection, session_id, &login_time)
				.await?,
		),
		DiagnosticsCall::TopQueries {
			connection,
			database,
			report,
			metric,
			hours,
		} => Reply::TopQueries(
			diagnostics
				.top_queries(scope, connection, &database, report, metric, hours)
				.await?,
		),
		DiagnosticsCall::QueryPlans {
			connection,
			database,
			query_id,
			hours,
		} => Reply::QueryPlans(
			diagnostics
				.query_plans(scope, connection, &database, query_id, hours)
				.await?,
		),
		DiagnosticsCall::ForcePlan {
			connection,
			database,
			query_id,
			plan_id,
			force,
		} => {
			diagnostics
				.force_plan(scope, connection, &database, query_id, plan_id, force)
				.await?;
			Reply::Done
		}
		DiagnosticsCall::CachedQueries { connection, rank } => {
			Reply::CachedQueries(diagnostics.cached_queries(scope, connection, rank).await?)
		}
		DiagnosticsCall::ServerReport { connection, report } => {
			Reply::ServerReport(diagnostics.server_report(scope, connection, report).await?)
		}
		DiagnosticsCall::XeSessionForm { connection, name } => Reply::XeSessionForm(Packed::new(
			&diagnostics.xe_session_form(scope, connection, name.as_deref()).await?,
		)),
		DiagnosticsCall::XeRead { connection, name, read } => Reply::XeEvents(Packed::new(
			&diagnostics.xe_read(scope, connection, &name, &read).await?,
		)),
		DiagnosticsCall::XeState {
			connection,
			name,
			start,
		} => {
			diagnostics.xe_state(scope, connection, &name, start).await?;
			Reply::Done
		}
		DiagnosticsCall::DiskUsage { connection, database } => {
			Reply::DiskUsage(diagnostics.disk_usage(scope, connection, &database).await?)
		}
		DiagnosticsCall::IndexStats {
			connection,
			database,
			fragmentation,
		} => Reply::IndexStats(
			diagnostics
				.index_stats(scope, connection, &database, fragmentation)
				.await?,
		),
	})
}

/// SQL Server Agent jobs.
async fn agent_call(state: &AppState, scope: &CallScope<'_>, call: AgentCall) -> Result<Reply, Error> {
	let agent = &state.agent;
	Ok(match call {
		AgentCall::Jobs { connection } => Reply::Jobs(agent.jobs(scope, connection).await?),
		AgentCall::Status { connection } => Reply::AgentRunning(agent.running(scope, connection).await?),
		AgentCall::JobHistory { connection, job_id } => {
			Reply::JobHistory(agent.job_history(scope, connection, &job_id).await?)
		}
		AgentCall::ControlJob {
			connection,
			job_id,
			action,
			step,
		} => {
			agent
				.control_job(scope, connection, &job_id, action, step.as_deref())
				.await?;
			Reply::Done
		}
		AgentCall::JobForm {
			connection,
			job_id,
			name,
		} => Reply::JobForm(Packed::new(
			&agent
				.job_form(scope, connection, job_id.as_deref(), name.as_deref())
				.await?,
		)),
		AgentCall::JobSteps { connection, job_id } => Reply::JobSteps(agent.job_steps(scope, connection, &job_id).await?),
		AgentCall::OperatorForm { connection, name } => Reply::OperatorForm(Packed::new(
			&agent.operator_form(scope, connection, name.as_deref()).await?,
		)),
		AgentCall::AlertForm { connection, name } => Reply::AlertForm(Packed::new(
			&agent.alert_form(scope, connection, name.as_deref()).await?,
		)),
		AgentCall::ProxyForm { connection, name } => Reply::ProxyForm(Packed::new(
			&agent.proxy_form(scope, connection, name.as_deref()).await?,
		)),
	})
}

/// Server security: logins, users, roles, schemas and permissions (one arm per call).
#[allow(clippy::too_many_lines, reason = "one arm per call, each a line or two")]
async fn security_call(state: &AppState, scope: &CallScope<'_>, call: SecurityCall) -> Result<Reply, Error> {
	let security = &state.security;
	Ok(match call {
		SecurityCall::LoginForm { connection, name } => Reply::LoginForm(Packed::new(
			&security.login_form(scope, connection, name.as_deref()).await?,
		)),
		SecurityCall::SaveLogin {
			connection,
			change,
			seen,
		} => {
			security.save_login(scope, connection, &change, seen.as_ref()).await?;
			Reply::Done
		}
		SecurityCall::DropLogin { connection, name } => {
			security.drop_login(scope, connection, &name).await?;
			Reply::Done
		}
		SecurityCall::UserForm {
			connection,
			database,
			name,
		} => Reply::UserForm(Packed::new(
			&security
				.user_form(scope, connection, &database, name.as_deref())
				.await?,
		)),
		SecurityCall::SaveUser {
			connection,
			change,
			seen,
		} => {
			security.save_user(scope, connection, &change, seen.as_ref()).await?;
			Reply::Done
		}
		SecurityCall::DropUser {
			connection,
			database,
			name,
		} => {
			security.drop_user(scope, connection, &database, &name).await?;
			Reply::Done
		}
		SecurityCall::RoleForm {
			connection,
			database,
			name,
		} => Reply::RoleForm(Packed::new(
			&security
				.role_form(scope, connection, database.as_deref(), name.as_deref())
				.await?,
		)),
		SecurityCall::SaveRole {
			connection,
			change,
			seen,
		} => {
			security.save_role(scope, connection, &change, seen.as_ref()).await?;
			Reply::Done
		}
		SecurityCall::DropRole {
			connection,
			database,
			name,
		} => {
			security
				.drop_role(scope, connection, database.as_deref(), &name)
				.await?;
			Reply::Done
		}
		SecurityCall::SchemaForm {
			connection,
			database,
			name,
		} => Reply::SchemaForm(Packed::new(
			&security
				.schema_form(scope, connection, &database, name.as_deref())
				.await?,
		)),
		SecurityCall::SaveSchema {
			connection,
			change,
			seen,
		} => {
			security.save_schema(scope, connection, &change, seen.as_ref()).await?;
			Reply::Done
		}
		SecurityCall::SchemaContents {
			connection,
			database,
			schema,
		} => Reply::SchemaContents(Packed::new(
			&security.schema_contents(scope, connection, &database, &schema).await?,
		)),
		SecurityCall::MoveObjects { connection, change } => {
			security.move_objects(scope, connection, &change).await?;
			Reply::Done
		}
		SecurityCall::DropSchema {
			connection,
			database,
			name,
		} => {
			security.drop_schema(scope, connection, &database, &name).await?;
			Reply::Done
		}
		SecurityCall::PermissionsForm {
			connection,
			database,
			subject,
		} => Reply::PermissionsForm(Packed::new(
			&security
				.permissions_form(scope, connection, database.as_deref(), &subject)
				.await?,
		)),
		SecurityCall::SavePermissions { connection, change } => {
			security.save_permissions(scope, connection, &change).await?;
			Reply::Done
		}
		SecurityCall::MaskingForm { connection, database } => {
			Reply::MaskingForm(Packed::new(&security.masking_form(scope, connection, &database).await?))
		}
		SecurityCall::PolicyForm { connection, database } => {
			Reply::PolicyForm(Packed::new(&security.policy_form(scope, connection, &database).await?))
		}
		SecurityCall::DatabaseEncryption { connection, database } => Reply::DatabaseEncryption(Packed::new(
			&security.database_encryption(scope, connection, &database).await?,
		)),
		SecurityCall::KeyProperties {
			connection,
			database,
			kind,
			name,
		} => Reply::KeyProperties(Packed::new(
			&security
				.key_properties(scope, connection, &database, kind, &name)
				.await?,
		)),
		SecurityCall::CredentialForm {
			connection,
			database,
			name,
		} => Reply::CredentialForm(Packed::new(
			&security
				.credential_form(scope, connection, database.as_deref(), name.as_deref())
				.await?,
		)),
		SecurityCall::SaveCredential {
			connection,
			change,
			seen,
		} => {
			security
				.save_credential(scope, connection, &change, seen.as_ref())
				.await?;
			Reply::Done
		}
		SecurityCall::DropCredential {
			connection,
			database,
			name,
		} => {
			security
				.drop_credential(scope, connection, database.as_deref(), &name)
				.await?;
			Reply::Done
		}
		SecurityCall::EffectivePermissions {
			connection,
			database,
			grantee,
			securable,
		} => Reply::EffectivePermissions(Packed::new(
			&security
				.effective_permissions(scope, connection, database.as_deref(), &grantee, &securable)
				.await?,
		)),
	})
}

/// The server itself: configuration, logs, and its file system.
async fn server_call(state: &AppState, scope: &CallScope<'_>, call: ServerCall) -> Result<Reply, Error> {
	let server = &state.server_admin;
	Ok(match call {
		ServerCall::Configurations { connection } => Reply::Configurations(server.configurations(scope, connection).await?),
		ServerCall::LogArchives { connection, kind } => {
			Reply::LogArchives(server.log_archives(scope, connection, kind).await?)
		}
		ServerCall::ReadLog {
			connection,
			kind,
			archive,
			search,
			since_days,
		} => Reply::LogPage(
			server
				.read_log(scope, connection, kind, archive, search.as_deref(), since_days)
				.await?,
		),
		ServerCall::ListFolder { connection, path } => {
			Reply::ServerFolder(server.list_folder(scope, connection, &path).await?)
		}
		ServerCall::Drives { connection } => Reply::Drives(server.drives(scope, connection).await?),
		ServerCall::Paths { connection } => Reply::ServerPaths(server.server_paths(scope, connection).await?),
		ServerCall::LinkedServerForm { connection, name } => Reply::LinkedServerForm(Packed::new(
			&server.linked_server_form(scope, connection, name.as_deref()).await?,
		)),
		ServerCall::SaveLinkedServer {
			connection,
			change,
			seen,
		} => {
			server
				.save_linked_server(scope, connection, &change, seen.as_deref())
				.await?;
			Reply::Done
		}
		ServerCall::TestLinkedServer { connection, name } => {
			server.test_linked_server(scope, connection, &name).await?;
			Reply::Done
		}
		ServerCall::DropLinkedServer { connection, name } => {
			server.drop_linked_server(scope, connection, &name).await?;
			Reply::Done
		}
		ServerCall::GovernorForm { connection } => {
			Reply::GovernorForm(Packed::new(&server.governor_form(scope, connection).await?))
		}
		ServerCall::MailForm { connection } => Reply::MailForm(Packed::new(&server.mail_form(scope, connection).await?)),
		ServerCall::SaveMailAccount {
			connection,
			change,
			seen,
		} => {
			server
				.save_mail_account(scope, connection, &change, seen.as_deref())
				.await?;
			Reply::Done
		}
		ServerCall::ServerProperties { connection } => {
			Reply::ServerProperties(Packed::new(&server.server_properties(scope, connection).await?))
		}
		ServerCall::DatabaseProperties { connection, database } => Reply::DatabaseProperties(Packed::new(
			&server.database_properties(scope, connection, &database).await?,
		)),
		ServerCall::CreateFolder { connection, path } => {
			server.create_folder(scope, connection, &path).await?;
			Reply::Done
		}
	})
}
