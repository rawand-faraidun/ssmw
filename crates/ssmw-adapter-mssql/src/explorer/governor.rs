//! Resource Governor: the page's data (changes run as a script in a query window).

use ssmw_application::ports::SqlSession;
use ssmw_application::{Error, Result};
use ssmw_domain::governor::{GovernorForm, GovernorSettings, ResourcePool, WorkloadGroup};

use super::Row;

pub(super) async fn governor_form(session: &mut dyn SqlSession) -> Result<GovernorForm> {
	let sets = session
		.query(include_str!("../../sql/server/governor_form.sql"), &[], 5_000)
		.await?;
	let rows = |i: usize| {
		sets
			.get(i)
			.into_iter()
			.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
	};
	let int = |r: Row<'_>, name: &str| super::int32(r, name).unwrap_or_default();
	// The catalog views give someone without the permission no rows at all, not an error.
	let Some(head) = rows(0).next() else {
		return Err(Error::Invalid(
			"Reading Resource Governor needs the VIEW ANY DEFINITION permission on this server.".into(),
		));
	};
	Ok(GovernorForm {
		settings: GovernorSettings {
			enabled: head.flag("enabled"),
			classifier: head.text("classifier"),
			pools: rows(1)
				.map(|r| ResourcePool {
					id: int(r, "pool_id"),
					name: r.text("name").unwrap_or_default(),
					min_cpu: int(r, "min_cpu"),
					max_cpu: int(r, "max_cpu"),
					cap_cpu: int(r, "cap_cpu"),
					min_memory: int(r, "min_memory"),
					max_memory: int(r, "max_memory"),
					min_iops: int(r, "min_iops"),
					max_iops: int(r, "max_iops"),
				})
				.collect(),
			groups: rows(2)
				.map(|r| WorkloadGroup {
					id: int(r, "group_id"),
					name: r.text("name").unwrap_or_default(),
					pool: r.text("pool").unwrap_or_default(),
					importance: r.text("importance").unwrap_or_default(),
					max_memory_grant: int(r, "max_memory_grant"),
					max_cpu_time_s: int(r, "max_cpu_time_s"),
					grant_timeout_s: int(r, "grant_timeout_s"),
					max_dop: int(r, "max_dop"),
					max_requests: int(r, "max_requests"),
				})
				.collect(),
		},
		functions: rows(3).filter_map(|r| r.text("name")).collect(),
		pending: head.flag("pending"),
		can_change: head.flag("can_change"),
	})
}
