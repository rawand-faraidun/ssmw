//! Resource Governor: what the Resource Governor page shows and changes — whether it is on, the classifier function
//! that puts each new session in a workload group, the resource pools and the workload groups that use them.

use serde::{Deserialize, Serialize};

/// SQL Server's own pool and group (`internal` can't be changed; `default` can be changed, not dropped).
pub const INTERNAL: &str = "internal";
pub const DEFAULT: &str = "default";

/// A resource pool: a share of the server's CPU, memory and IO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourcePool {
	/// 0: a new one.
	pub id: i32,
	pub name: String,
	/// Percentages.
	pub min_cpu: i32,
	pub max_cpu: i32,
	pub cap_cpu: i32,
	pub min_memory: i32,
	pub max_memory: i32,
	/// IO operations per second per volume (0: no limit).
	pub min_iops: i32,
	pub max_iops: i32,
}

impl ResourcePool {
	/// A new pool's settings (SQL Server's defaults).
	pub fn new(name: &str) -> Self {
		Self {
			id: 0,
			name: name.to_owned(),
			min_cpu: 0,
			max_cpu: 100,
			cap_cpu: 100,
			min_memory: 0,
			max_memory: 100,
			min_iops: 0,
			max_iops: 0,
		}
	}
}

/// A workload group: the sessions the classifier puts in it, and their limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkloadGroup {
	/// 0: a new one.
	pub id: i32,
	pub name: String,
	/// The pool it uses.
	pub pool: String,
	/// `LOW`, `MEDIUM` or `HIGH`.
	pub importance: String,
	/// Percent of the pool's memory one request may be granted (less than 1% reads as 0).
	pub max_memory_grant: i32,
	/// Seconds of CPU a request may use before an event is raised (0: no limit).
	pub max_cpu_time_s: i32,
	/// Seconds a request waits for a memory grant (0: the server decides).
	pub grant_timeout_s: i32,
	/// 0: the server's setting.
	pub max_dop: i32,
	/// Requests running at once (0: no limit).
	pub max_requests: i32,
}

impl WorkloadGroup {
	/// A new group's settings (SQL Server's defaults).
	pub fn new(name: &str, pool: &str) -> Self {
		Self {
			id: 0,
			name: name.to_owned(),
			pool: pool.to_owned(),
			importance: "MEDIUM".to_owned(),
			max_memory_grant: 25,
			max_cpu_time_s: 0,
			grant_timeout_s: 0,
			max_dop: 0,
			max_requests: 0,
		}
	}
}

/// Resource Governor as it is, or as it should be.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GovernorSettings {
	pub enabled: bool,
	/// `[schema].[function]` in master (`None`: every session goes to the default group).
	pub classifier: Option<String>,
	pub pools: Vec<ResourcePool>,
	pub groups: Vec<WorkloadGroup>,
}

/// What the Resource Governor page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GovernorForm {
	pub settings: GovernorSettings,
	/// Functions in master that can classify (schema bound, returning `sysname`): `[schema].[function]`.
	pub functions: Vec<String>,
	/// Changes wait for `ALTER RESOURCE GOVERNOR RECONFIGURE`.
	pub pending: bool,
	/// CONTROL SERVER.
	pub can_change: bool,
}

fn percent(v: i32) -> bool {
	(0..=100).contains(&v)
}

impl GovernorSettings {
	/// What has to be fixed before it can be applied, naming the pool or group. `was`: as read (minimums that already
	/// add up to more there may: pools can be bound to different schedulers).
	pub fn problems(&self, was: Option<&Self>) -> Vec<String> {
		let mut out = self.pool_problems(was);
		out.extend(self.group_problems());
		out
	}

	fn pool_problems(&self, was: Option<&Self>) -> Vec<String> {
		let mut out = Vec::new();
		let mut names: Vec<String> = Vec::new();
		for p in &self.pools {
			let name = p.name.trim();
			if name.is_empty() {
				out.push("Give every pool a name.".to_owned());
			} else if name.encode_utf16().count() > 128 {
				out.push(format!("Pool {name}: a name has at most 128 characters."));
			} else if names.contains(&name.to_lowercase()) {
				out.push(format!("Two pools are named {name}."));
			}
			names.push(name.to_lowercase());
			if ![p.min_cpu, p.max_cpu, p.cap_cpu, p.min_memory, p.max_memory]
				.into_iter()
				.all(percent)
				|| p.max_cpu == 0
				|| p.cap_cpu == 0
				|| p.max_memory == 0
			{
				out.push(format!(
					"Pool {name}: percentages go from 0 to 100 (the maximums from 1)."
				));
			} else if p.min_cpu > p.max_cpu || p.min_cpu > p.cap_cpu || p.min_memory > p.max_memory {
				out.push(format!("Pool {name}: a minimum is more than its maximum."));
			}
			if p.min_iops < 0 || p.max_iops < 0 || (p.max_iops > 0 && p.min_iops > p.max_iops) {
				out.push(format!(
					"Pool {name}: IOPS go from 0 up, the minimum not over the maximum."
				));
			}
		}
		let total = |of: &Self, get: fn(&ResourcePool) -> i32| {
			of.pools
				.iter()
				.filter(|p| !p.name.trim().eq_ignore_ascii_case(INTERNAL))
				.map(|p| i64::from(get(p)))
				.sum::<i64>()
		};
		let too_much = |get: fn(&ResourcePool) -> i32| total(self, get) > was.map_or(0, |w| total(w, get)).max(100);
		if too_much(|p| p.min_cpu) {
			out.push("The pools' minimum CPU adds up to more than 100%.".to_owned());
		}
		if too_much(|p| p.min_memory) {
			out.push("The pools' minimum memory adds up to more than 100%.".to_owned());
		}
		out
	}

	fn group_problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		let mut names: Vec<String> = Vec::new();
		for g in &self.groups {
			let name = g.name.trim();
			if name.is_empty() {
				out.push("Give every workload group a name.".to_owned());
			} else if name.encode_utf16().count() > 128 {
				out.push(format!("Workload group {name}: a name has at most 128 characters."));
			} else if names.contains(&name.to_lowercase()) {
				out.push(format!("Two workload groups are named {name}."));
			}
			names.push(name.to_lowercase());
			if !self
				.pools
				.iter()
				.any(|p| p.name.trim().eq_ignore_ascii_case(g.pool.trim()))
			{
				out.push(format!("Workload group {name}: its pool isn't there."));
			}
			if !["LOW", "MEDIUM", "HIGH"].contains(&g.importance.as_str()) {
				out.push(format!("Workload group {name}: importance is low, medium or high."));
			}
			if !percent(g.max_memory_grant)
				|| g.max_cpu_time_s < 0
				|| g.grant_timeout_s < 0
				|| !(0..=64).contains(&g.max_dop)
				|| g.max_requests < 0
			{
				out.push(format!(
					"Workload group {name}: the memory grant goes from 0 to 100%, MAXDOP from 0 to 64, the others from 0."
				));
			}
		}
		out
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn pools_and_groups_have_to_fit() {
		let mut s = GovernorSettings {
			pools: vec![ResourcePool::new(DEFAULT), ResourcePool::new("reports")],
			groups: vec![WorkloadGroup::new("reporting", "reports")],
			..GovernorSettings::default()
		};
		assert_eq!(s.problems(None), Vec::<String>::new());
		s.pools[1].min_cpu = 60;
		s.pools[0].min_cpu = 50;
		assert_eq!(
			s.problems(None),
			vec!["The pools' minimum CPU adds up to more than 100%.".to_owned()]
		);
		let read = s.clone();
		assert_eq!(s.problems(Some(&read)), Vec::<String>::new(), "SQL Server took it");
		s.pools[0].min_cpu = 0;
		s.groups[0].pool = "gone".into();
		s.groups.push(WorkloadGroup::new("Reporting", DEFAULT));
		assert_eq!(s.problems(None).len(), 2, "{:?}", s.problems(None));
	}

	#[test]
	fn a_problem_names_its_pool_and_a_blank_number_is_one() {
		let mut s = GovernorSettings {
			pools: vec![ResourcePool::new(DEFAULT), ResourcePool::new("reports")],
			groups: vec![WorkloadGroup::new("reporting", "reports")],
			..GovernorSettings::default()
		};
		// The page's blank cell.
		s.pools[0].min_cpu = i32::MIN;
		s.pools[1].min_cpu = i32::MIN;
		s.groups[0].max_dop = i32::MIN;
		let problems = s.problems(None);
		assert_eq!(problems.len(), 3, "{problems:?}");
		assert!(problems[1].starts_with("Pool reports: percentages"), "{problems:?}");
		assert!(problems[2].starts_with("Workload group reporting:"), "{problems:?}");
	}
}
