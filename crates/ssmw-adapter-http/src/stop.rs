//! Stopping: sockets live in tasks of their own, which outlast the server that accepted them.

use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use tokio_util::task::task_tracker::TaskTrackerToken;

/// Tells every socket to end, and waits until the SQL Server connections behind them are closed.
#[derive(Debug, Clone, Default)]
pub struct Stop {
	asked: CancellationToken,
	sockets: TaskTracker,
}

/// Held while a socket (or what it left) is open.
pub(crate) type Guard = TaskTrackerToken;

impl Stop {
	/// SSMW is stopping: pages are told nothing, their connections close.
	pub fn begin(&self) {
		self.asked.cancel();
		self.sockets.close();
	}

	/// Until [`Stop::begin`].
	pub async fn begun(&self) {
		self.asked.cancelled().await;
	}

	/// After [`Stop::begin`]: until the last socket is gone.
	pub async fn finished(&self) {
		self.sockets.wait().await;
	}

	pub(crate) fn guard(&self) -> Guard {
		self.sockets.token()
	}
}
