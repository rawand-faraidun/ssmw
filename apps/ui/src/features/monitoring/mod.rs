//! What a server does and did: activity, Query Store, reports, logs, Extended Events.

pub(crate) mod activity;
pub(crate) mod activity_active;
pub(crate) mod activity_blocking;
pub(crate) mod activity_locks;
pub(crate) mod activity_stats;
pub(crate) mod log_viewer;
pub(crate) mod query_store;
pub(crate) mod reports;
pub(crate) mod server_reports;
pub(crate) mod xe_data;
pub(crate) mod xe_session;
