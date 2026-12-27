//! Driven ports: what the application needs from the outside world.

mod audit;
mod browse;
mod catalog;
mod entra;
mod history;
#[cfg(test)]
pub(crate) mod no_answers;
mod scripts;
mod sessions;
mod settings;
mod sign_in;
mod sql;
mod system;
mod users;
mod vault;

pub use audit::{AuditEntry, AuditQuery, AuditTrail, StoredAudit};
pub use browse::{
	AgentJobs, BackupCatalog, ObjectBrowser, ServerDiagnostics, ServerFiles, ServerManagement, ServerSecurity,
};
pub use catalog::{ConnectionCatalog, SharedRegistration};
pub use entra::{EntraLogin, EntraPlace, EntraService, EntraToken, EntraWay, StartedSignIn};
pub use history::{HISTORY_LIMIT, QueryHistory, StoredHistory};
pub use scripts::{ScriptQuota, ScriptStore, StoredScript};
pub use sessions::{Session, SessionStore, TokenHash};
pub use settings::SettingsStore;
pub use sign_in::{BegunSignIn, Person, SignInService};
pub use sql::{
	BatchOutcome, ConnectRequest, QuerySink, Rows, ServerSession, SqlCredential, SqlParam, SqlSession, SqlSessionFactory,
	Value,
};
pub use system::{Clock, IdGenerator};
pub use users::{KnownAs, StoredUser, TokenStore, UserStore};
pub use vault::{BundleCipher, PasswordHasher, SealedKind, SealedRecord, SealedSecret, SealedStore, SecretVault};
