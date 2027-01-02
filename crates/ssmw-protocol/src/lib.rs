//! SSMW browser ↔ server protocol.
//!
//! One WebSocket per browser tab carries binary frames encoded with `postcard`. The server serves the
//! WebAssembly it was built with, so both sides share this crate's exact version. The handshake enforces that: a
//! browser whose protocol version **or build** differs (a tab left open across an upgrade) is refused and reloads
//! to fetch the matching UI. The build check is what keeps a stale tab from sending calls the server would decode
//! as something else — postcard encodes enum variants by index.
//!
//! Compatibility rule: bump [`PROTOCOL_VERSION`] for any change to the frames themselves ([`ClientFrame`],
//! [`ServerFrame`]): those must stay decodable across builds for the handshake to work.

use serde::{Deserialize, Serialize};
use ssmw_domain::RegistrationId;
use ssmw_domain::connection::{Offers, ServerGroup, ServerRegistration};
use ssmw_domain::objects::ObjectNode;
use ssmw_domain::query::{ExecSummary, HistoryEntry, QueryEvent};
use ssmw_domain::server::ServerInfo as SqlServerInfo;

pub mod calls;
pub mod http;
mod packed;

pub use calls::{
	AccountCall, AgentCall, BackupCall, CatalogCall, DiagnosticsCall, ExplorerCall, QueryCall, SecurityCall, ServerCall,
};
pub use packed::Packed;

/// Version of the wire protocol. Bump on any incompatible change.
pub const PROTOCOL_VERSION: u16 = 5;

/// Largest frame either side accepts, in bytes.
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

/// Correlates a call with its reply.
pub type CallId = u32;

/// Frames sent by the browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::large_enum_variant,
	reason = "short-lived frames; boxing would add an allocation per message"
)]
pub enum ClientFrame {
	/// First frame on every connection. `resume`: the token of the last [`ServerFrame::Welcome`], when the socket
	/// was lost and the page wants its SQL Server connections back (see `Welcome::resumed`).
	Hello {
		protocol: u16,
		build: String,
		resume: Option<String>,
	},
	/// A request; answered by exactly one [`ServerFrame::Reply`] with the same id.
	Call { id: CallId, call: Call },
	/// Ask the server to stop work started by a call (e.g. a running query).
	Cancel { id: CallId },
	/// The page is going away for good (closed, reloaded, signed out): close its SQL Server connections now instead
	/// of keeping them for a reconnect.
	Bye,
}

/// Frames sent by the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(
	clippy::large_enum_variant,
	reason = "short-lived frames; boxing would add an allocation per message"
)]
pub enum ServerFrame {
	/// Answer to [`ClientFrame::Hello`]. `resume` is the token to send in the next `Hello` if this socket is lost.
	/// `resumed`: the connections of the lost socket are back — connection and query ids are still valid, open
	/// transactions and temporary tables are still there. Otherwise this is a fresh start and old ids are gone.
	Welcome {
		protocol: u16,
		server: ServerInfo,
		resume: String,
		resumed: bool,
	},
	/// The connection is refused or ended by the server and closes after this frame. `reload`: loading the page
	/// again helps (the UI is from another build, or the session ended and the sign-in screen is next).
	Rejected { reason: String, reload: bool },
	/// Result of a call.
	Reply {
		id: CallId,
		result: Result<Reply, ApiError>,
	},
	/// Progress of a running call ([`QueryCall::Execute`]); always before that call's [`ServerFrame::Reply`].
	Event { id: CallId, event: QueryEvent },
}

/// Information about the SSMW server shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
	pub version: String,
	pub build: String,
	/// How this one can sign in to SQL Server.
	pub offers: Offers,
}

/// Identifies an open SQL Server connection within one browser tab.
pub type ConnectionId = u32;

/// Identifies a query window's connection within one browser tab.
pub type QueryId = u32;

/// Requests the browser can make: one variant per bounded context (see [`calls`]). Build one from its group —
/// `BackupCall::Report { connection }.into()`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
	clippy::large_enum_variant,
	reason = "short-lived frames; boxing would add an allocation per message"
)]
pub enum Call {
	/// Round-trip check; answered with [`Reply::Pong`].
	Ping {
		nonce: u64,
	},
	Catalog(CatalogCall),
	Query(QueryCall),
	Explorer(ExplorerCall),
	Backup(BackupCall),
	Diagnostics(DiagnosticsCall),
	Agent(AgentCall),
	Server(ServerCall),
	Account(AccountCall),
	Security(SecurityCall),
}

impl Call {
	/// Whether the call only reads from a SQL Server, so abandoning it half-way loses nothing. The browser cancels
	/// such calls when the screen that made them closes, and the server stops them when the browser cancels or goes
	/// away. Every other call — anything that changes something — runs to its end once started (within its
	/// deadline): closing a tab must not leave a kill, a job start or a new credential half done.
	///
	/// Which call this is, whatever its arguments: its context and its variant there (the first two bytes of its
	/// encoding). The browser uses it to keep a screen's replies to the same kind of read in order.
	pub fn kind(&self) -> u16 {
		let bytes = postcard::to_allocvec(self).unwrap_or_default();
		let byte = |i: usize| bytes.get(i).copied().unwrap_or_default();
		u16::from_be_bytes([byte(0), byte(1)])
	}

	/// A call is listed as read-only explicitly; a new one is not until someone decides it is.
	pub const fn read_only(&self) -> bool {
		match self {
			Self::Ping { .. } => false,
			Self::Catalog(call) => call.read_only(),
			Self::Query(call) => call.read_only(),
			Self::Explorer(call) => call.read_only(),
			Self::Backup(call) => call.read_only(),
			Self::Diagnostics(call) => call.read_only(),
			Self::Agent(call) => call.read_only(),
			Self::Server(call) => call.read_only(),
			Self::Account(call) => call.read_only(),
			Self::Security(call) => call.read_only(),
		}
	}
}

/// Successful results.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Reply {
	Pong {
		nonce: u64,
	},
	Home {
		servers: Vec<ServerRegistration>,
		groups: Vec<ServerGroup>,
		/// The servers are in an order chosen by hand, not by last use.
		by_hand: bool,
		/// Which of them others may use.
		sharing: Vec<(RegistrationId, ssmw_domain::connection::Audience)>,
		/// Servers others share with the user.
		shared: Vec<ssmw_domain::connection::SharedServer>,
	},
	ServerSaved(ServerRegistration),
	GroupSaved(ServerGroup),
	/// Generic success without data.
	Done,
	Tested(SqlServerInfo),
	/// The connection test failed at `stage`.
	TestFailed {
		stage: ssmw_domain::connection::ConnectStage,
		message: String,
	},
	/// What the user does to sign in to Microsoft Entra; [`CatalogCall::EntraWait`] says when they did.
	EntraPrompt {
		id: u32,
		prompt: ssmw_domain::entra::Prompt,
	},
	/// Find object's matches, and whether there were more than shown.
	Found(Vec<ObjectNode>, bool),
	Reachability(Vec<(ssmw_domain::RegistrationId, ssmw_domain::connection::Reachability)>),
	Connected {
		connection: ConnectionId,
		server: RegistrationId,
		info: SqlServerInfo,
		database: String,
	},
	Children(Vec<ObjectNode>),
	Properties(Vec<(String, String)>),
	/// A file for the browser to save.
	File {
		name: String,
		bytes: Vec<u8>,
	},
	Imported {
		servers: u32,
		groups: u32,
		warnings: Vec<String>,
	},
	QueryOpened {
		query: QueryId,
		database: String,
		spid: i32,
	},
	Executed(ExecSummary),
	/// Where a query window stands ([`QueryCall::State`]).
	QueryState(ssmw_domain::query::WindowState),
	DatabaseChanged {
		database: String,
	},
	QueryHistory(Vec<HistoryEntry>),
	QueryHistoryEntry(HistoryEntry),
	Metadata(ssmw_domain::metadata::DatabaseMetadata),
	Definition(Option<ssmw_domain::metadata::ModuleDefinition>),
	ServerPaths(ssmw_domain::server::ServerPaths),
	BackupSets(Vec<ssmw_domain::backup::BackupSet>),
	BackupFiles(Vec<ssmw_domain::backup::BackupFile>),
	ServerFolder(ssmw_domain::server::ServerFolder),
	Drives(Vec<ssmw_domain::server::ServerDrive>),
	BackupReport(Vec<ssmw_domain::backup::BackupHealth>),
	BackupRecords(Vec<ssmw_domain::backup::BackupRecord>),
	BackupEncryptors(Vec<ssmw_domain::backup::BackupEncryptor>),
	BackupCredentials(Vec<ssmw_domain::credential::BackupCredential>),
	BackupOperations(ssmw_domain::backup::BackupActivity),
	Stopped(ssmw_domain::backup::StopOutcome),
	SuspectPages(Vec<ssmw_domain::backup::SuspectPage>),
	TableDefinition(Option<Box<ssmw_domain::metadata::TableDefinition>>),
	TableForm(Packed<ssmw_domain::design::TableForm>),
	Outline(Packed<ssmw_domain::outline::Outline>),
	Diagram(Packed<ssmw_domain::diagram::Diagram>),
	Plan(Box<ssmw_domain::plan::Plan>),
	Processes(ssmw_domain::activity::Processes),
	Killed(ssmw_domain::activity::KillOutcome),
	TopQueries(ssmw_domain::querystore::TopQueries),
	QueryPlans(Vec<ssmw_domain::querystore::StoredPlan>),
	DiskUsage(ssmw_domain::reports::DiskUsage),
	IndexStats(ssmw_domain::reports::IndexReport),
	LivePlan(Option<Box<ssmw_domain::plan::Plan>>),
	ServerStats(ssmw_domain::activity::ServerStats),
	EditRows(ssmw_domain::edit::EditTable),
	LogArchives(Vec<ssmw_domain::logs::LogArchive>),
	Configurations(ssmw_domain::server::Configurations),
	LogPage(ssmw_domain::logs::LogPage),
	Jobs(Vec<ssmw_domain::agent::Job>),
	JobHistory(Vec<ssmw_domain::agent::JobRun>),
	Scripts(Vec<ssmw_domain::scripts::ScriptInfo>),
	Script(ssmw_domain::scripts::SavedScript),
	ScriptSaved(ssmw_domain::scripts::ScriptInfo),
	Settings(ssmw_domain::settings::UserSettings),
	MetadataVersion(String),
	ObjectScript(String),
	Templates(Vec<ssmw_domain::scripts::Template>),
	Snippets(Vec<ssmw_domain::scripts::Template>),
	MediaLabels(Vec<ssmw_domain::backup::MediaLabel>),
	LogMarks(Vec<ssmw_domain::backup::LogMark>),
	/// Whether SQL Server Agent runs (`None`: the login can't tell).
	AgentRunning(Option<bool>),
	DatabaseFiles(ssmw_domain::backup::DatabaseFiles),
	Locks(ssmw_domain::activity::Locks),
	CachedQueries(ssmw_domain::reports::CachedQueries),
	ServerReport(ssmw_domain::reports::ServerReportData),
	Users(Vec<ssmw_domain::identity::User>),
	User(ssmw_domain::identity::User),
	/// The newest first.
	ApiTokens(Vec<ssmw_domain::identity::ApiToken>),
	/// The only time its text is shown.
	TokenMade {
		token: ssmw_domain::identity::ApiToken,
		text: ssmw_domain::Secret,
	},
	/// `None`: the result isn't one table's.
	ResultSource(Option<ssmw_domain::edit::ResultSource>),
	Audit(ssmw_domain::audit::AuditPage),
	LoginForm(Packed<ssmw_domain::security::LoginForm>),
	UserForm(Packed<ssmw_domain::database_user::UserForm>),
	RoleForm(Packed<ssmw_domain::roles::RoleForm>),
	SchemaForm(Packed<ssmw_domain::schemas::SchemaForm>),
	SchemaContents(Packed<ssmw_domain::schemas::SchemaContents>),
	PermissionsForm(Packed<ssmw_domain::permissions::PermissionsForm>),
	EffectivePermissions(Packed<ssmw_domain::permissions::EffectivePermissions>),
	CredentialForm(Packed<ssmw_domain::credential::CredentialForm>),
	KeyProperties(Packed<ssmw_domain::keys::KeyProperties>),
	DatabaseEncryption(Packed<ssmw_domain::keys::DatabaseEncryption>),
	DatabaseProperties(Packed<ssmw_domain::database::DatabaseProperties>),
	MaskingForm(Packed<ssmw_domain::data_security::MaskingForm>),
	PolicyForm(Packed<ssmw_domain::data_security::PolicyForm>),
	ServerProperties(Packed<ssmw_domain::server::ServerProperties>),
	LinkedServerForm(Packed<ssmw_domain::linked::LinkedServerForm>),
	JobForm(Packed<ssmw_domain::agent::JobForm>),
	JobSteps(Vec<(i32, String)>),
	OperatorForm(Packed<ssmw_domain::agent_objects::OperatorForm>),
	AlertForm(Packed<ssmw_domain::agent_objects::AlertForm>),
	ProxyForm(Packed<ssmw_domain::agent_objects::ProxyForm>),
	XeSessionForm(Packed<ssmw_domain::xevents::XeSessionForm>),
	XeEvents(Packed<ssmw_domain::xevents::XeEventBatch>),
	MailForm(Packed<ssmw_domain::mail::MailForm>),
	GovernorForm(Packed<ssmw_domain::governor::GovernorForm>),
}

/// Error returned to the browser. Messages are safe to show to users and never include secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{kind:?}: {message}")]
pub struct ApiError {
	pub kind: ErrorKind,
	pub message: String,
}

/// Broad error categories the UI reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ErrorKind {
	BadRequest,
	Unauthorized,
	Forbidden,
	NotFound,
	Cancelled,
	Timeout,
	Database,
	Internal,
}

/// Encoding/decoding failure.
#[derive(Debug, thiserror::Error)]
pub enum CodecError {
	#[error("frame is larger than {MAX_FRAME_LEN} bytes")]
	TooLarge,
	#[error("malformed frame: {0}")]
	Malformed(#[from] postcard::Error),
}

/// Encodes a frame to bytes.
pub fn encode<T: Serialize>(frame: &T) -> Result<Vec<u8>, CodecError> {
	let bytes = postcard::to_allocvec(frame)?;
	if bytes.len() > MAX_FRAME_LEN {
		return Err(CodecError::TooLarge);
	}
	Ok(bytes)
}

/// Decodes a frame from bytes.
pub fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, CodecError> {
	if bytes.len() > MAX_FRAME_LEN {
		return Err(CodecError::TooLarge);
	}
	Ok(postcard::from_bytes(bytes)?)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn round_trip<T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug>(value: &T) {
		let bytes = encode(value).expect("encode");
		let back: T = decode(&bytes).expect("decode");
		assert_eq!(&back, value);
	}

	/// A packed reply survives its frame, and the value inside comes back equal.
	fn round_trip_packed<T>(value: &T, wrap: fn(Packed<T>) -> Reply)
	where
		T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
	{
		round_trip(&wrap(Packed::new(value)));
		assert_eq!(&Packed::new(value).open().expect("open"), value);
	}

	#[test]
	fn database_mail_round_trip() {
		use ssmw_domain::mail as m;
		round_trip(&Call::Server(crate::ServerCall::SaveMailAccount {
			connection: 1,
			change: Box::new(m::MailAccountChange {
				original: Some("ops".into()),
				account: m::MailAccount {
					auth: m::MailAuth::Basic { user: "sql".into() },
					..m::MailAccount::new()
				},
				password: Some(ssmw_domain::Secret("x".into())),
			}),
			seen: None,
		}));
		round_trip_packed(
			&m::MailForm {
				available: true,
				profiles: vec![m::MailProfile {
					accounts: vec!["ops".into()],
					..m::MailProfile::default()
				}],
				..m::MailForm::default()
			},
			Reply::MailForm,
		);
		round_trip(&Call::Server(crate::ServerCall::GovernorForm { connection: 1 }));
		round_trip_packed(
			&ssmw_domain::governor::GovernorForm {
				settings: ssmw_domain::governor::GovernorSettings {
					pools: vec![ssmw_domain::governor::ResourcePool::new("reports")],
					..ssmw_domain::governor::GovernorSettings::default()
				},
				..ssmw_domain::governor::GovernorForm::default()
			},
			Reply::GovernorForm,
		);
	}

	#[test]
	fn extended_events_round_trip() {
		use ssmw_domain::xevents as x;
		round_trip(&Call::Diagnostics(DiagnosticsCall::XeRead {
			connection: 1,
			name: "errors".into(),
			read: x::XeRead::EventFile {
				after: x::XeCursor {
					buffer: Some(("/var/opt/mssql/log/errors_0_1.xel".into(), 4096)),
					skip: 3,
				},
			},
		}));
		round_trip(&Call::Diagnostics(DiagnosticsCall::XeState {
			connection: 1,
			name: "errors".into(),
			start: false,
		}));
		round_trip_packed(
			&x::XeSessionForm {
				session: Some(x::XeTemplate::Errors.session("errors")),
				running: true,
				log_folder: "/var/opt/mssql/log/".into(),
				..x::XeSessionForm::default()
			},
			Reply::XeSessionForm,
		);
		round_trip_packed(
			&x::XeEventBatch {
				events: vec![x::XeEventRow {
					name: "error_reported".into(),
					timestamp: "2026-12-25T14:23:23.099Z".into(),
					fields: vec![("severity".into(), "16".into())],
				}],
				more: true,
				..x::XeEventBatch::default()
			},
			Reply::XeEvents,
		);
	}

	#[test]
	fn agent_object_forms_round_trip() {
		use ssmw_domain::agent_objects as a;
		round_trip(&Call::Agent(AgentCall::AlertForm {
			connection: 1,
			name: Some("Severity 19".into()),
		}));
		round_trip_packed(
			&a::AlertForm {
				alert: Some(a::AlertDefinition {
					name: "Severity 19".into(),
					kind: a::AlertKind::Severity,
					severity: 19,
					notifications: vec![a::AlertNotification {
						operator: "DBA".into(),
						email: true,
						pager: false,
						net_send: false,
					}],
					..a::AlertDefinition::default()
				}),
				counters: vec![(
					"General Statistics".into(),
					vec![("User Connections".into(), Vec::new())],
				)],
				..a::AlertForm::default()
			},
			Reply::AlertForm,
		);
		round_trip_packed(
			&a::OperatorForm {
				operator: Some(a::OperatorDefinition {
					name: "DBA".into(),
					pager_days: 62,
					..a::OperatorDefinition::default()
				}),
				alerts: vec![("Severity 19".into(), 1)],
				..a::OperatorForm::default()
			},
			Reply::OperatorForm,
		);
		round_trip_packed(
			&a::ProxyForm {
				proxy: Some(a::ProxyDefinition {
					name: "Files".into(),
					principals: vec![a::ProxyPrincipal::MsdbRole("etl".into())],
					..a::ProxyDefinition::default()
				}),
				..a::ProxyForm::default()
			},
			Reply::ProxyForm,
		);
	}

	#[test]
	fn job_form_and_steps_round_trip() {
		use ssmw_domain::metadata::{JobDefinition, JobSchedule, JobStep};
		round_trip(&Call::Agent(AgentCall::JobForm {
			connection: 1,
			job_id: Some("6f9619ff-8b86-d011-b42d-00c04fc964ff".into()),
			name: None,
		}));
		round_trip(&Call::Agent(AgentCall::JobSteps {
			connection: 1,
			job_id: "6f9619ff-8b86-d011-b42d-00c04fc964ff".into(),
		}));
		round_trip(&Reply::JobSteps(vec![(1, "one".into())]));
		round_trip_packed(
			&ssmw_domain::agent::JobForm {
				job: Some(JobDefinition {
					name: "Nightly".into(),
					version: 3,
					steps: vec![JobStep {
						id: 1,
						name: "one".into(),
						..JobStep::default()
					}],
					schedules: vec![JobSchedule {
						id: 7,
						version: 2,
						name: "Daily".into(),
						..JobSchedule::default()
					}],
					..JobDefinition::default()
				}),
				proxies: vec![("Files".into(), vec!["CmdExec".into()])],
				running: true,
				..ssmw_domain::agent::JobForm::default()
			},
			Reply::JobForm,
		);
	}

	#[test]
	fn frames_round_trip() {
		round_trip(&ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "abc".into(),
			resume: Some("token".into()),
		});
		round_trip(&ClientFrame::Bye);
		round_trip(&ClientFrame::Call {
			id: 7,
			call: Call::Ping { nonce: u64::MAX },
		});
		round_trip(&ClientFrame::Cancel { id: 7 });
		round_trip(&ServerFrame::Welcome {
			protocol: PROTOCOL_VERSION,
			server: ServerInfo {
				version: "0.0.0".into(),
				build: "dev".into(),
				offers: Offers {
					own_user: Some(ssmw_domain::connection::OwnUser::Kerberos),
					managed_identity: true,
				},
			},
			resume: "token".into(),
			resumed: false,
		});
		round_trip(&ServerFrame::Rejected {
			reason: "built from another commit".into(),
			reload: true,
		});
		round_trip(&ServerFrame::Reply {
			id: 7,
			result: Ok(Reply::Pong { nonce: 1 }),
		});
		round_trip(&ServerFrame::Reply {
			id: 8,
			result: Err(ApiError {
				kind: ErrorKind::Forbidden,
				message: "read-only mode".into(),
			}),
		});
		round_trip(&ClientFrame::Call {
			id: 9,
			call: QueryCall::Execute {
				query: 1,
				batches: vec![ssmw_domain::query::ExecBatch {
					text: "SELECT 1".into(),
					start_line: 3,
					repeat: 2,
					stop_on_error: true,
					always: false,
				}],
				max_rows: 200_000,
			}
			.into(),
		});
		round_trip(&ServerFrame::Event {
			id: 9,
			event: QueryEvent::Rows({
				let mut batch = ssmw_domain::query::RowBatch::new(2);
				batch.push(&[ssmw_domain::query::Value::Float(1.5), ssmw_domain::query::Value::Null]);
				batch
			}),
		});
		let path = ssmw_domain::scripts::ScriptPath::new("Daily/blocking").expect("path");
		round_trip(&ClientFrame::Call {
			id: 10,
			call: QueryCall::SaveScript {
				path: path.clone(),
				text: "EXEC sp_who2;".into(),
				replace: true,
			}
			.into(),
		});
		let info = ssmw_domain::scripts::ScriptInfo {
			id: ssmw_domain::Id::from_u128(5),
			path,
			size: 13,
			updated_at: ssmw_domain::Timestamp(1),
		};
		round_trip(&ServerFrame::Reply {
			id: 10,
			result: Ok(Reply::Scripts(vec![info.clone()])),
		});
		round_trip(&ServerFrame::Reply {
			id: 11,
			result: Ok(Reply::Script(ssmw_domain::scripts::SavedScript {
				info,
				text: "EXEC sp_who2;".into(),
			})),
		});
	}

	#[test]
	fn audit_round_trip() {
		use ssmw_domain::audit::{AuditLevel, AuditPage, AuditRecord};
		round_trip(&Call::Account(AccountCall::Audit {
			before: Some(42),
			text: "sign-in".into(),
		}));
		round_trip(&Reply::Audit(AuditPage {
			records: vec![AuditRecord {
				seq: 41,
				at: ssmw_domain::Timestamp(1_798_062_421_123),
				user: "ann".into(),
				action: "script run".into(),
				refused: false,
				details: "server=sql01".into(),
				statement: Some("SELECT 1".into()),
			}],
			more: true,
			level: AuditLevel::All,
			keep_days: 90,
		}));
	}

	#[test]
	#[allow(clippy::too_many_lines, reason = "every security call and reply, one after another")]
	fn login_round_trip() {
		let mut change = ssmw_domain::security::LoginChange::new_sql("app");
		change.password = Some(ssmw_domain::Secret("S3cret!".into()));
		round_trip(&Call::Security(SecurityCall::SaveLogin {
			connection: 3,
			change,
			seen: None,
		}));
		round_trip(&Call::Security(SecurityCall::SaveRole {
			connection: 3,
			change: ssmw_domain::roles::RoleChange::new_in(None),
			seen: None,
		}));
		round_trip_packed(
			&ssmw_domain::roles::RoleForm {
				principals: vec!["ann".into()],
				..Default::default()
			},
			Reply::RoleForm,
		);
		round_trip(&Call::Security(SecurityCall::SaveSchema {
			connection: 3,
			change: ssmw_domain::schemas::SchemaChange::new_in("Shop"),
			seen: None,
		}));
		round_trip(&Call::Security(SecurityCall::SavePermissions {
			connection: 3,
			change: ssmw_domain::permissions::PermissionsChange {
				database: Some("Shop".into()),
				subject: ssmw_domain::permissions::Subject::Grantee("app".into()),
				changes: vec![ssmw_domain::permissions::PermissionChange {
					grantee: "app".into(),
					securable: ssmw_domain::permissions::Securable::schema("sales"),
					column: None,
					permission: "SELECT".into(),
					grantor: Some("dbo".into()),
					whole: ssmw_domain::permissions::PermissionState::None,
					from: ssmw_domain::permissions::PermissionState::Grant,
					to: ssmw_domain::permissions::PermissionState::Deny,
				}],
			},
		}));
		round_trip(&Call::Security(SecurityCall::SaveCredential {
			connection: 3,
			change: ssmw_domain::credential::CredentialChange {
				name: "cred".into(),
				identity: "who".into(),
				secret: Some(ssmw_domain::Secret("s".into())),
				..Default::default()
			},
			seen: None,
		}));
		round_trip_packed(
			&ssmw_domain::credential::CredentialForm {
				logins: vec!["app".into()],
				proxies: None,
				..Default::default()
			},
			Reply::CredentialForm,
		);
		round_trip(&Call::Security(SecurityCall::KeyProperties {
			connection: 3,
			database: "Shop".into(),
			kind: ssmw_domain::keys::KeyKind::SymmetricKey,
			name: "k".into(),
		}));
		round_trip_packed(
			&ssmw_domain::keys::KeyProperties {
				key: Some(ssmw_domain::keys::KeyDetails {
					name: "k".into(),
					begin_dialog: Some(true),
					encrypted_by: vec![ssmw_domain::keys::KeyEncryption {
						how: "ENCRYPTION BY PASSWORD V2".into(),
						by: None,
						hidden: false,
					}],
					..Default::default()
				}),
				sees_all: true,
				..Default::default()
			},
			Reply::KeyProperties,
		);
		round_trip(&Call::Server(crate::ServerCall::DatabaseProperties {
			connection: 3,
			database: "Shop".into(),
		}));
		round_trip_packed(
			&ssmw_domain::database::DatabaseProperties {
				name: "Shop".into(),
				options: ssmw_domain::database::DatabaseOptions {
					recovery: Some(ssmw_domain::database::RecoveryModel::Simple),
					compatibility: 160,
					..Default::default()
				},
				files: vec![ssmw_domain::database::DatabaseFile {
					name: "Shop".into(),
					max_size_mb: None,
					..Default::default()
				}],
				sessions: Some(2),
				..Default::default()
			},
			Reply::DatabaseProperties,
		);
		round_trip_packed(
			&ssmw_domain::data_security::MaskingForm {
				grants: vec![ssmw_domain::data_security::UnmaskGrant {
					principal: "app".into(),
					scope: ssmw_domain::data_security::UnmaskScope::Schema("dbo".into()),
					denied: false,
					grantable: true,
				}],
				granular: true,
				..Default::default()
			},
			Reply::MaskingForm,
		);
		round_trip(&Call::Server(crate::ServerCall::ServerProperties { connection: 3 }));
		round_trip(&Call::Server(crate::ServerCall::SaveLinkedServer {
			connection: 3,
			change: Box::new(ssmw_domain::linked::LinkedServerChange {
				name: "remote".into(),
				logins: vec![ssmw_domain::linked::LinkedLogin {
					local: None,
					mapping: ssmw_domain::linked::LoginMapping::Remote {
						user: "app".into(),
						password: Some(ssmw_domain::Secret("pw".into())),
					},
				}],
				..Default::default()
			}),
			seen: None,
		}));
		round_trip_packed(
			&ssmw_domain::linked::LinkedServerForm {
				providers: vec!["MSOLEDBSQL".into()],
				..Default::default()
			},
			Reply::LinkedServerForm,
		);
		round_trip_packed(
			&ssmw_domain::server::ServerProperties {
				name: "s".into(),
				login_mode: Some(2),
				..Default::default()
			},
			Reply::ServerProperties,
		);
		round_trip_packed(
			&ssmw_domain::outline::Outline {
				database: "Shop".into(),
				needs: vec![(1, 0)],
				..Default::default()
			},
			Reply::Outline,
		);
		round_trip_packed(
			&ssmw_domain::diagram::Diagram {
				truncated: true,
				..Default::default()
			},
			Reply::Diagram,
		);
		round_trip_packed(
			&ssmw_domain::design::TableForm {
				table: Some(ssmw_domain::metadata::TableDefinition::new_in("dbo")),
				..Default::default()
			},
			Reply::TableForm,
		);
		round_trip_packed(
			&ssmw_domain::data_security::PolicyForm {
				schemas: vec!["rls".into()],
				..Default::default()
			},
			Reply::PolicyForm,
		);
		round_trip(&Call::Security(SecurityCall::DatabaseEncryption {
			connection: 3,
			database: "Shop".into(),
		}));
		round_trip_packed(
			&ssmw_domain::keys::DatabaseEncryption {
				encrypted: true,
				details: true,
				key: Some(ssmw_domain::keys::EncryptionKey {
					state: 2,
					percent: Some("37.5".into()),
					..Default::default()
				}),
				protector: Some(ssmw_domain::keys::Protector {
					name: "tde".into(),
					..Default::default()
				}),
				..Default::default()
			},
			Reply::DatabaseEncryption,
		);
		round_trip(&Call::Security(SecurityCall::EffectivePermissions {
			connection: 3,
			database: Some("Shop".into()),
			grantee: "app".into(),
			securable: ssmw_domain::permissions::Securable::schema("dbo"),
		}));
		round_trip_packed(
			&ssmw_domain::permissions::EffectivePermissions {
				permissions: vec![ssmw_domain::permissions::EffectivePermission {
					permission: "SELECT".into(),
					column: Some("id".into()),
				}],
				impersonated: true,
				windows_unresolved: false,
				total: 1,
			},
			Reply::EffectivePermissions,
		);
		round_trip_packed(
			&ssmw_domain::permissions::PermissionsForm {
				sees_all: true,
				..Default::default()
			},
			Reply::PermissionsForm,
		);
		round_trip_packed(
			&ssmw_domain::schemas::SchemaForm {
				owners: vec!["dbo".into()],
				objects: 3,
				..Default::default()
			},
			Reply::SchemaForm,
		);
		round_trip_packed(
			&ssmw_domain::schemas::SchemaContents {
				items: Vec::new(),
				schemas: vec!["dbo".into()],
			},
			Reply::SchemaContents,
		);
		round_trip(&Call::Security(SecurityCall::SaveUser {
			connection: 3,
			change: ssmw_domain::database_user::UserChange::new_in("Shop"),
			seen: None,
		}));
		round_trip_packed(
			&ssmw_domain::database_user::UserForm {
				contained: true,
				schemas: vec!["dbo".into()],
				..Default::default()
			},
			Reply::UserForm,
		);
		round_trip(&Call::Security(SecurityCall::LoginForm {
			connection: 3,
			name: Some("app".into()),
		}));
		round_trip_packed(
			&ssmw_domain::security::LoginForm {
				login: None,
				databases: vec!["master".into()],
				languages: vec!["us_english".into()],
				credentials: Vec::new(),
				mappings: vec![ssmw_domain::security::MappingRow {
					database: "master".into(),
					user: None,
					note: Some(ssmw_domain::security::MappingNote::NoPermission),
				}],
				server_roles: vec![ssmw_domain::roles::RoleMembership {
					role: "dbcreator".into(),
					member: true,
				}],
			},
			Reply::LoginForm,
		);
		assert!(
			Call::Security(SecurityCall::LoginForm {
				connection: 3,
				name: None
			})
			.read_only()
		);
	}

	#[test]
	fn settings_round_trip() {
		let settings = ssmw_domain::settings::UserSettings {
			theme: ssmw_domain::settings::Theme::Dark,
			hold_writes_on_production: true,
			..ssmw_domain::settings::UserSettings::default()
		};
		round_trip(&ClientFrame::Call {
			id: 12,
			call: CatalogCall::SaveSettings {
				settings: settings.clone(),
			}
			.into(),
		});
		round_trip(&ServerFrame::Reply {
			id: 12,
			result: Ok(Reply::Settings(settings)),
		});
	}

	#[test]
	fn object_script_round_trip() {
		round_trip(&ClientFrame::Call {
			id: 13,
			call: ExplorerCall::ScriptObject {
				connection: 1,
				node: ssmw_domain::objects::ObjectRef::server(),
				action: ssmw_domain::metadata::ScriptAction::Create,
			}
			.into(),
		});
		round_trip(&ServerFrame::Reply {
			id: 13,
			result: Ok(Reply::ObjectScript("CREATE LOGIN [x] FROM WINDOWS;".into())),
		});
	}

	#[test]
	fn templates_round_trip() {
		round_trip(&ClientFrame::Call {
			id: 14,
			call: QueryCall::Templates.into(),
		});
		round_trip(&ClientFrame::Call {
			id: 15,
			call: QueryCall::Snippets.into(),
		});
		round_trip(&ServerFrame::Reply {
			id: 14,
			result: Ok(Reply::Templates(vec![ssmw_domain::scripts::Template {
				folder: "Table".into(),
				name: "Create Table".into(),
				text: "CREATE TABLE [<schema, sysname, dbo>].[t] (id int);".into(),
			}])),
		});
	}

	#[test]
	fn variant_indexes_are_stable() {
		// postcard encodes the variant index first; these bytes must never change for released variants.
		assert_eq!(encode(&ClientFrame::Cancel { id: 1 }).expect("encode"), [2, 1]);
		assert_eq!(encode(&Call::Ping { nonce: 0 }).expect("encode"), [0, 0]);
		// One index per context, in this order; inside a context the calls are numbered on their own.
		let contexts: [Call; 7] = [
			CatalogCall::Home.into(),
			QueryCall::ClearHistory.into(),
			ExplorerCall::Metadata {
				connection: 1,
				database: "d".into(),
			}
			.into(),
			BackupCall::Report { connection: 1 }.into(),
			DiagnosticsCall::Processes { connection: 1 }.into(),
			AgentCall::Jobs { connection: 1 }.into(),
			ServerCall::Drives { connection: 1 }.into(),
		];
		for (context, call) in contexts.iter().enumerate() {
			let first = encode(call).expect("encode")[0];
			assert_eq!(usize::from(first), context + 1, "{call:?}");
		}
		// The handshake frames are read by browsers of any build: `Hello` is variant 0 and starts with the version,
		// `Welcome` and `Rejected` are server variants 0 and 1.
		let hello = ClientFrame::Hello {
			protocol: PROTOCOL_VERSION,
			build: "b".into(),
			resume: None,
		};
		assert_eq!(encode(&hello).expect("encode"), [0, 5, 1, b'b', 0]);
		let rejected = ServerFrame::Rejected {
			reason: "r".into(),
			reload: true,
		};
		assert_eq!(encode(&rejected).expect("encode"), [1, 1, b'r', 1]);
	}

	#[test]
	fn a_calls_kind_ignores_its_arguments() {
		let metadata = |database: &str| -> Call {
			ExplorerCall::Metadata {
				connection: 1,
				database: database.into(),
			}
			.into()
		};
		assert_eq!(metadata("a").kind(), metadata("another database").kind());
		let jobs: Call = AgentCall::Jobs { connection: 1 }.into();
		let report: Call = BackupCall::Report { connection: 1 }.into();
		let records: Call = BackupCall::Records {
			connection: 1,
			database: None,
			days: 7,
		}
		.into();
		let kinds = [metadata("a").kind(), jobs.kind(), report.kind(), records.kind()];
		for (i, a) in kinds.iter().enumerate() {
			assert!(kinds.iter().skip(i + 1).all(|b| a != b), "{kinds:?}");
		}
	}

	#[test]
	fn only_reads_may_be_abandoned() {
		let reads: [Call; 4] = [
			ExplorerCall::Metadata {
				connection: 1,
				database: "d".into(),
			}
			.into(),
			BackupCall::Report { connection: 1 }.into(),
			DiagnosticsCall::Processes { connection: 1 }.into(),
			AgentCall::Jobs { connection: 1 }.into(),
		];
		assert!(reads.iter().all(Call::read_only));
		let actions: [Call; 6] = [
			DiagnosticsCall::KillSession {
				connection: 1,
				session_id: 51,
				login_time: "t".into(),
			}
			.into(),
			DiagnosticsCall::ForcePlan {
				connection: 1,
				database: "d".into(),
				query_id: 1,
				plan_id: 1,
				force: true,
			}
			.into(),
			AgentCall::ControlJob {
				connection: 1,
				job_id: "j".into(),
				action: ssmw_domain::agent::JobAction::Start,
				step: None,
			}
			.into(),
			BackupCall::StopOperation {
				connection: 1,
				session_id: 51,
				started: "t".into(),
			}
			.into(),
			CatalogCall::Disconnect { connection: 1 }.into(),
			ServerCall::CreateFolder {
				connection: 1,
				path: "/b".into(),
			}
			.into(),
		];
		assert!(!actions.iter().any(Call::read_only));
	}

	#[test]
	fn rejects_garbage() {
		assert!(decode::<ClientFrame>(&[0xff, 0xff, 0xff]).is_err());
	}
}
