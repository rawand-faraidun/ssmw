//! Resource Governor: the statements that turn what it is into what it should be — minimums that go down (so the sum
//! never passes 100% on the way), new pools, changed pools, new and changed workload groups (a group moves to its new pool before an old one goes), groups and pools that go, the
//! classifier, and `RECONFIGURE` (or `DISABLE`). SQL Server takes none of them inside a transaction: `XACT_ABORT`
//! stops the batch at the first one it refuses, and those before it stay done.

use std::fmt::Write as _;

use ssmw_domain::governor::{GovernorSettings, ResourcePool, WorkloadGroup};
use ssmw_tsql::quote_ident;

fn ident(name: &str) -> String {
	quote_ident(name.trim()).unwrap_or_else(|_| "[]".to_owned())
}

fn same(a: &str, b: &str) -> bool {
	a.trim().eq_ignore_ascii_case(b.trim())
}

/// An option's name and how to read it.
type Setting<T> = (&'static str, fn(&T) -> i32);

/// The pool options that differ from `before` (all of them for a new pool, SQL Server's defaults left out).
fn pool_options(before: Option<&ResourcePool>, p: &ResourcePool) -> Vec<String> {
	let fresh = ResourcePool::new(&p.name);
	let base = before.unwrap_or(&fresh);
	let all: [Setting<ResourcePool>; 7] = [
		("MIN_CPU_PERCENT", |p| p.min_cpu),
		("MAX_CPU_PERCENT", |p| p.max_cpu),
		("CAP_CPU_PERCENT", |p| p.cap_cpu),
		("MIN_MEMORY_PERCENT", |p| p.min_memory),
		("MAX_MEMORY_PERCENT", |p| p.max_memory),
		("MIN_IOPS_PER_VOLUME", |p| p.min_iops),
		("MAX_IOPS_PER_VOLUME", |p| p.max_iops),
	];
	all
		.iter()
		.filter(|(_, get)| get(base) != get(p))
		.map(|(name, get)| format!("{name} = {}", get(p)))
		.collect()
}

fn group_options(before: Option<&WorkloadGroup>, g: &WorkloadGroup) -> Vec<String> {
	let fresh = WorkloadGroup::new(&g.name, &g.pool);
	let base = before.unwrap_or(&fresh);
	let mut out = Vec::new();
	if base.importance != g.importance {
		out.push(format!("IMPORTANCE = {}", g.importance));
	}
	let all: [Setting<WorkloadGroup>; 5] = [
		("REQUEST_MAX_MEMORY_GRANT_PERCENT", |g| g.max_memory_grant),
		("REQUEST_MAX_CPU_TIME_SEC", |g| g.max_cpu_time_s),
		("REQUEST_MEMORY_GRANT_TIMEOUT_SEC", |g| g.grant_timeout_s),
		("MAX_DOP", |g| g.max_dop),
		("GROUP_MAX_REQUESTS", |g| g.max_requests),
	];
	out.extend(
		all
			.iter()
			.filter(|(_, get)| get(base) != get(g))
			.map(|(name, get)| format!("{name} = {}", get(g))),
	);
	out
}

fn with(options: &[String]) -> String {
	if options.is_empty() {
		String::new()
	} else {
		format!("\nWITH ({})", options.join(", "))
	}
}

/// What changes Resource Governor from `before` to `after`; empty when nothing does. `pending`: earlier changes wait
/// for `RECONFIGURE`, which is then worth running alone.
pub fn governor_script(before: &GovernorSettings, after: &GovernorSettings, pending: bool) -> String {
	let mut steps: Vec<String> = Vec::new();
	let group_was = |g: &WorkloadGroup| before.groups.iter().find(|b| same(&b.name, &g.name));
	// SQL Server refuses a statement that takes the pools' minimums over 100%: what gives some back goes first.
	let mut lowered = before.pools.clone();
	for b in &mut lowered {
		let was = b.clone();
		let kept = after.pools.iter().find(|p| same(&p.name, &was.name));
		b.min_cpu = b.min_cpu.min(kept.map_or(0, |p| p.min_cpu));
		b.min_memory = b.min_memory.min(kept.map_or(0, |p| p.min_memory));
		let changed = pool_options(Some(&was), b);
		if !changed.is_empty() {
			steps.push(format!("ALTER RESOURCE POOL {}{};", ident(&b.name), with(&changed)));
		}
	}
	let pool_was = |p: &ResourcePool| lowered.iter().find(|b| same(&b.name, &p.name));
	for p in &after.pools {
		match pool_was(p) {
			None => steps.push(format!(
				"CREATE RESOURCE POOL {}{};",
				ident(&p.name),
				with(&pool_options(None, p))
			)),
			Some(b) => {
				let changed = pool_options(Some(b), p);
				if !changed.is_empty() {
					steps.push(format!("ALTER RESOURCE POOL {}{};", ident(&b.name), with(&changed)));
				}
			}
		}
	}
	for g in &after.groups {
		match group_was(g) {
			None => steps.push(format!(
				"CREATE WORKLOAD GROUP {}{}\nUSING {};",
				ident(&g.name),
				with(&group_options(None, g)),
				ident(&g.pool)
			)),
			Some(b) => {
				let changed = group_options(Some(b), g);
				let moved = !same(&b.pool, &g.pool);
				if !changed.is_empty() || moved {
					steps.push(format!(
						"ALTER WORKLOAD GROUP {}{}{};",
						ident(&b.name),
						with(&changed),
						if moved {
							format!("\nUSING {}", ident(&g.pool))
						} else {
							String::new()
						}
					));
				}
			}
		}
	}
	for b in before
		.groups
		.iter()
		.filter(|b| !after.groups.iter().any(|g| same(&g.name, &b.name)))
	{
		steps.push(format!("DROP WORKLOAD GROUP {};", ident(&b.name)));
	}
	for b in before
		.pools
		.iter()
		.filter(|b| !after.pools.iter().any(|p| same(&p.name, &b.name)))
	{
		steps.push(format!("DROP RESOURCE POOL {};", ident(&b.name)));
	}
	if before.classifier != after.classifier {
		steps.push(format!(
			"ALTER RESOURCE GOVERNOR WITH (CLASSIFIER_FUNCTION = {});",
			after.classifier.as_deref().unwrap_or("NULL")
		));
	}
	let changed = !steps.is_empty();
	if after.enabled && (changed || pending || !before.enabled) {
		steps.push("-- Puts the changes to work (and turns it on).\nALTER RESOURCE GOVERNOR RECONFIGURE;".to_owned());
	} else if !after.enabled && before.enabled {
		steps.push("ALTER RESOURCE GOVERNOR DISABLE;".to_owned());
	}
	if steps.is_empty() {
		return String::new();
	}
	let mut out = String::from("USE [master];\nSET XACT_ABORT ON;\n");
	for s in steps {
		let _ = writeln!(out, "{s}");
	}
	// In its own batch: it also runs after a refused statement ended the one before.
	out.push_str("GO\nSET XACT_ABORT OFF;\nGO\n");
	out
}

#[cfg(test)]
mod tests {
	use ssmw_domain::governor::DEFAULT;

	use super::*;

	#[test]
	fn changes_go_in_an_order_sql_server_takes() {
		let before = GovernorSettings {
			enabled: true,
			classifier: None,
			pools: vec![ResourcePool::new(DEFAULT), ResourcePool::new("old")],
			groups: vec![WorkloadGroup::new(DEFAULT, DEFAULT), WorkloadGroup::new("etl", "old")],
		};
		assert_eq!(governor_script(&before, &before, false), "");
		let mut after = before.clone();
		after.pools.retain(|p| p.name != "old");
		let mut reports = ResourcePool::new("reports");
		reports.max_cpu = 40;
		after.pools.push(reports);
		after.groups[1].pool = "reports".into();
		after.groups[1].max_dop = 2;
		after.classifier = Some("[dbo].[classify]".into());
		let script = governor_script(&before, &after, false);
		let at = |s: &str| script.find(s).unwrap_or_else(|| panic!("{s} missing: {script}"));
		assert!(at("CREATE RESOURCE POOL [reports]\nWITH (MAX_CPU_PERCENT = 40);") < at("ALTER WORKLOAD GROUP [etl]"));
		assert!(at("ALTER WORKLOAD GROUP [etl]\nWITH (MAX_DOP = 2)\nUSING [reports];") < at("DROP RESOURCE POOL [old];"));
		assert!(at("CLASSIFIER_FUNCTION = [dbo].[classify]") < at("ALTER RESOURCE GOVERNOR RECONFIGURE;"));
		let mut off = before.clone();
		off.enabled = false;
		assert!(governor_script(&before, &off, false).contains("ALTER RESOURCE GOVERNOR DISABLE;"));
		assert!(governor_script(&off, &before, false).contains("RECONFIGURE"));
		// Changes made earlier wait: RECONFIGURE alone, and nothing while it stays off.
		assert!(governor_script(&before, &before, true).contains("ALTER RESOURCE GOVERNOR RECONFIGURE;"));
		assert_eq!(governor_script(&off, &off, true), "");
	}

	#[test]
	fn minimums_that_go_down_go_first() {
		let pool = |name: &str, cpu: i32, memory: i32| {
			let mut p = ResourcePool::new(name);
			p.min_cpu = cpu;
			p.min_memory = memory;
			p
		};
		let with_pools = |pools: Vec<ResourcePool>| GovernorSettings {
			enabled: true,
			pools,
			..GovernorSettings::default()
		};
		// Two pools swap, the one that grows listed first.
		let script = governor_script(
			&with_pools(vec![pool("b", 40, 0), pool("a", 60, 0)]),
			&with_pools(vec![pool("b", 60, 0), pool("a", 40, 0)]),
			false,
		);
		let at = |s: &str| script.find(s).unwrap_or_else(|| panic!("{s} missing: {script}"));
		assert!(
			at("ALTER RESOURCE POOL [a]\nWITH (MIN_CPU_PERCENT = 40);")
				< at("ALTER RESOURCE POOL [b]\nWITH (MIN_CPU_PERCENT = 60);")
		);
		assert_eq!(script.matches("ALTER RESOURCE POOL").count(), 2, "{script}");
		// One pool replaces another.
		let script = governor_script(
			&with_pools(vec![pool("old", 0, 60)]),
			&with_pools(vec![pool("new", 0, 60)]),
			false,
		);
		let at = |s: &str| script.find(s).unwrap_or_else(|| panic!("{s} missing: {script}"));
		assert!(
			at("ALTER RESOURCE POOL [old]\nWITH (MIN_MEMORY_PERCENT = 0);")
				< at("CREATE RESOURCE POOL [new]\nWITH (MIN_MEMORY_PERCENT = 60);")
		);
		at("DROP RESOURCE POOL [old];");
	}
}
