//! What every use case on an open server starts with: who is calling, from which browser tab, and whether they
//! still want the answer. It is the one place that checks permissions, hands out pooled sessions, and bounds
//! SSMW's own calls with a deadline and the caller's cancellation.

use std::sync::Arc;
use std::time::Duration;

use ssmw_domain::identity::Permission;
use tokio_util::sync::CancellationToken;

use crate::audit::TARGET as AUDIT;
use crate::connections::{ConnectionId, OpenConnection, Workspace};
use crate::pool::Pooled;
use crate::{Error, Result};

/// Deadline of an ordinary metadata call. Catalog queries answer in milliseconds; one that takes this long is
/// stuck behind a lock or a struggling server, and the tree must not hang on it.
pub const QUICK: Duration = Duration::from_secs(30);

/// Deadline of calls that read a lot by nature (index fragmentation, error logs, backup media, `msdb` history,
/// Query Store).
pub const HEAVY: Duration = Duration::from_secs(300);

/// One call from a browser tab.
#[derive(Debug, Clone, Copy)]
pub struct CallScope<'a> {
	pub workspace: &'a Workspace,
	/// Fires when the browser cancels the call or goes away.
	pub cancel: &'a CancellationToken,
}

impl<'a> CallScope<'a> {
	pub const fn new(workspace: &'a Workspace, cancel: &'a CancellationToken) -> Self {
		Self { workspace, cancel }
	}

	/// The name of the user, for audit lines.
	pub fn user(&self) -> &str {
		self.workspace.user.username.as_str()
	}

	/// # Errors
	/// [`Error::Forbidden`] when the user's role doesn't allow `permission`.
	pub fn require(&self, permission: Permission) -> Result<()> {
		if self.workspace.user.role.allows(permission) {
			Ok(())
		} else {
			Err(Error::Forbidden)
		}
	}

	/// An open server of this tab, after the permission check.
	pub async fn connection(&self, id: ConnectionId, permission: Permission) -> Result<Arc<OpenConnection>> {
		self.require(permission)?;
		self.workspace.get(id).await
	}

	/// A pooled session on an open server of this tab, after the permission check. Waiting for a free session
	/// counts against [`QUICK`] and stops when the call is cancelled.
	pub async fn session(&self, id: ConnectionId, permission: Permission) -> Result<Pooled> {
		self.session_in(id, permission, None).await
	}

	/// Like [`Self::session`], for a call about `database` (`None`: about the server). On Azure SQL Database that is
	/// a session connected to that database, since a connection there reaches no other.
	pub async fn session_in(&self, id: ConnectionId, permission: Permission, database: Option<&str>) -> Result<Pooled> {
		let conn = self.connection(id, permission).await?;
		self.run(QUICK, conn.sessions.acquire_in(database)).await
	}

	/// Runs a call on a pooled session until it answers, `limit` passes or the browser cancels. Giving up drops the
	/// call half-way; its session then counts as broken and is closed instead of going back to the pool, which is
	/// what makes SQL Server stop the work.
	///
	/// # Errors
	/// [`Error::Timeout`] or [`Error::Cancelled`], besides the call's own.
	pub async fn run<T>(&self, limit: Duration, call: impl Future<Output = Result<T>>) -> Result<T> {
		tokio::select! {
			out = call => out,
			() = self.cancel.cancelled() => Err(Error::Cancelled),
			() = tokio::time::sleep(limit) => Err(Error::Timeout(format!(
				"SQL Server didn't answer within {} seconds; the request was stopped",
				limit.as_secs()
			))),
		}
	}
}

/// The audit trail of a secret-bearing action, success or refusal (never the secret itself).
pub(crate) fn audit_outcome(
	action: &str,
	workspace: &Workspace,
	connection: ConnectionId,
	what: &str,
	error: Option<&crate::Error>,
) {
	let user = workspace.user.username.as_str();
	match error {
		None => tracing::info!(target: AUDIT, user, connection, what, "{action}"),
		Some(e) => tracing::warn!(target: AUDIT, user, connection, what, error = %e, "{action}: refused"),
	}
}

#[cfg(test)]
pub(crate) mod testing {
	//! A tab with one open (fake) server, for the use-case tests.

	use ssmw_domain::connection::ConnectionOptions;
	use ssmw_domain::identity::{Role, User, Username};
	use ssmw_domain::{Id, RegistrationId, ServerAddress, UserId};

	use super::*;
	use crate::ports::{ConnectRequest, SqlCredential, SqlSessionFactory};
	use crate::testing::FakeFactory;

	pub(crate) async fn tab(role: Role) -> (Workspace, ConnectionId) {
		let workspace = Workspace::new(User {
			id: UserId(Id::from_u128(1)),
			username: Username::new("u1").expect("u"),
			display_name: "U".into(),
			role,
			disabled: false,
		});
		let request = ConnectRequest {
			address: ServerAddress::parse("sql01").expect("address"),
			options: ConnectionOptions::default(),
			credential: SqlCredential::AccessToken("t".into()),
			database: None,
		};
		let factory = Arc::new(FakeFactory::default());
		let mut session = factory.open(request.clone()).await.expect("open");
		let info = session.server_info().await.expect("info");
		let conn = workspace
			.add(RegistrationId(Id::from_u128(9)), info, session, request, factory)
			.await
			.expect("add");
		(workspace, conn.id)
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::identity::Role;

	use super::*;

	#[tokio::test]
	async fn sessions_need_the_permission_and_an_open_server() {
		let (workspace, connection) = testing::tab(Role::Reader).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		assert!(scope.session(connection, Permission::Browse).await.is_ok());
		assert!(matches!(
			scope.session(connection, Permission::Operate).await,
			Err(Error::Forbidden)
		));
		assert!(matches!(
			scope.session(connection + 1, Permission::Browse).await,
			Err(Error::NotFound)
		));
	}

	#[tokio::test(start_paused = true)]
	async fn calls_end_at_their_deadline_or_when_cancelled() {
		let (workspace, _) = testing::tab(Role::Operator).await;
		let cancel = CancellationToken::new();
		let scope = CallScope::new(&workspace, &cancel);
		let never = std::future::pending::<Result<()>>;
		assert!(matches!(scope.run(QUICK, never()).await, Err(Error::Timeout(_))));
		assert!(scope.run(QUICK, async { Ok(7) }).await.is_ok_and(|n| n == 7));
		cancel.cancel();
		assert!(matches!(scope.run(HEAVY, never()).await, Err(Error::Cancelled)));
	}
}
