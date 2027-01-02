//! Extended Events sessions: `CREATE EVENT SESSION` for a new one, the `ALTER EVENT SESSION` statements for what
//! changed, start / stop and `DROP`. SQL Server takes none of them inside a transaction: each statement stands on its
//! own, and `XACT_ABORT` stops the batch at the first one that fails.

use std::fmt::Write as _;

use ssmw_domain::xevents::{XeEvent, XeField, XeOptions, XeSessionDefinition, XeTarget};
use ssmw_tsql::{quote_ident, quote_string};

fn ident(name: &str) -> String {
	quote_ident(name).unwrap_or_else(|_| "[]".to_owned())
}

/// `[sqlserver].[error_reported]`.
fn object(package: &str, name: &str) -> String {
	format!("{}.{}", ident(package), ident(name))
}

/// `package.name` (an action) as `[package].[name]`.
fn dotted(full: &str) -> String {
	let (package, name) = full.split_once('.').unwrap_or(("", full));
	object(package, name)
}

/// A field's name goes into `SET` without brackets (SQL Server takes no others): only letters, digits and `_`.
fn field_name(name: &str) -> Option<&str> {
	(!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some(name)
}

fn field_value(f: &XeField) -> String {
	if f.text {
		quote_string(&f.value)
	} else {
		let digits = f.value.trim();
		let number = !digits.is_empty() && digits.trim_start_matches('-').chars().all(|c| c.is_ascii_digit());
		format!("({})", if number { digits } else { "0" })
	}
}

/// `SET a=(1), b=N'x'` (empty when there are none).
fn set_clause(fields: &[XeField]) -> String {
	let parts: Vec<String> = fields
		.iter()
		.filter_map(|f| field_name(&f.name).map(|n| format!("{n}={}", field_value(f))))
		.collect();
	if parts.is_empty() {
		String::new()
	} else {
		format!("SET {}", parts.join(", "))
	}
}

fn event_clause(e: &XeEvent) -> String {
	let mut parts = Vec::new();
	let set = set_clause(&e.fields);
	if !set.is_empty() {
		parts.push(set);
	}
	if !e.actions.is_empty() {
		let actions: Vec<String> = e.actions.iter().map(|a| dotted(a)).collect();
		parts.push(format!("ACTION({})", actions.join(", ")));
	}
	let predicate = e.predicate.trim();
	if !predicate.is_empty() {
		parts.push(format!("WHERE ({predicate})"));
	}
	let name = object(&e.package, &e.name);
	if parts.is_empty() {
		format!("ADD EVENT {name}")
	} else {
		format!("ADD EVENT {name}(\n\t{})", parts.join("\n\t"))
	}
}

fn number(name: &str, value: i64) -> Option<XeField> {
	(value > 0).then(|| XeField {
		name: name.to_owned(),
		value: value.to_string(),
		text: false,
	})
}

fn target_clause(t: &XeTarget) -> String {
	let fields: Vec<XeField> = match t {
		XeTarget::EventFile {
			file,
			max_file_size_mb,
			max_rollover_files,
		} => [
			Some(XeField {
				name: "filename".to_owned(),
				value: file.trim().to_owned(),
				text: true,
			}),
			number("max_file_size", *max_file_size_mb),
			number("max_rollover_files", *max_rollover_files),
		]
		.into_iter()
		.flatten()
		.collect(),
		XeTarget::RingBuffer {
			max_memory_kb,
			max_events,
		} => [
			number("max_memory", *max_memory_kb),
			number("max_events_limit", *max_events),
		]
		.into_iter()
		.flatten()
		.collect(),
		XeTarget::Other { fields, .. } => fields.clone(),
	};
	let (package, name) = t
		.full_name()
		.split_once('.')
		.map(|(p, n)| (p.to_owned(), n.to_owned()))
		.unwrap_or_default();
	let set = set_clause(&fields);
	if set.is_empty() {
		format!("ADD TARGET {}", object(&package, &name))
	} else {
		format!("ADD TARGET {}({set})", object(&package, &name))
	}
}

fn on_off(on: bool) -> &'static str {
	if on { "ON" } else { "OFF" }
}

/// The options that differ from `before` (all of them without one), as `WITH (…)` takes them.
fn options(before: Option<&XeOptions>, o: &XeOptions) -> Vec<String> {
	let mut out = Vec::new();
	let changed = |f: fn(&XeOptions) -> String| before.is_none_or(|b| f(b) != f(o));
	let all: [fn(&XeOptions) -> String; 7] = [
		|o| format!("MAX_MEMORY = {} KB", o.max_memory_kb),
		|o| format!("EVENT_RETENTION_MODE = {}", o.retention.sql()),
		|o| {
			if o.max_dispatch_latency_s == 0 {
				"MAX_DISPATCH_LATENCY = INFINITE".to_owned()
			} else {
				format!("MAX_DISPATCH_LATENCY = {} SECONDS", o.max_dispatch_latency_s)
			}
		},
		|o| format!("MAX_EVENT_SIZE = {} KB", o.max_event_size_kb),
		|o| format!("MEMORY_PARTITION_MODE = {}", o.partition.sql()),
		|o| format!("TRACK_CAUSALITY = {}", on_off(o.track_causality)),
		|o| format!("STARTUP_STATE = {}", on_off(o.startup)),
	];
	for f in all {
		if changed(f) {
			out.push(f(o));
		}
	}
	out
}

fn session(name: &str) -> String {
	format!("EVENT SESSION {} ON SERVER", ident(name.trim()))
}

/// New Session (started right after when `start`).
pub fn xe_create_script(s: &XeSessionDefinition, start: bool) -> String {
	let mut out = format!("SET XACT_ABORT ON;\nCREATE {}\n", session(&s.name));
	let events: Vec<String> = s.events.iter().map(event_clause).collect();
	let _ = writeln!(out, "{}", events.join(",\n"));
	let targets: Vec<String> = s.targets.iter().map(target_clause).collect();
	if !targets.is_empty() {
		let _ = writeln!(out, "{}", targets.join(",\n"));
	}
	let _ = writeln!(out, "WITH ({});", options(None, &s.options).join(", "));
	if start {
		let _ = writeln!(out, "ALTER {} STATE = START;", session(&s.name));
	}
	out.push_str("SET XACT_ABORT OFF;\nGO\n");
	out
}

/// The statements that change `before`'s events and targets into `after`'s, and for each one dropped how to tell it
/// is gone and the clause that brings it back.
fn changes(before: &XeSessionDefinition, after: &XeSessionDefinition) -> (Vec<String>, Vec<(String, String)>) {
	let mut steps: Vec<String> = Vec::new();
	// What was dropped: how to tell it is gone, and the clause that brings it back.
	let mut undo: Vec<(String, String)> = Vec::new();
	let key = |e: &XeEvent| e.full_name().to_lowercase();
	for b in &before.events {
		let now = after.events.iter().find(|a| key(a) == key(b));
		if now != Some(b) {
			steps.push(format!("DROP EVENT {}", object(&b.package, &b.name)));
			undo.push((
				format!(
					"sys.server_event_session_events AS e ON e.event_session_id = s.event_session_id AND e.package = {} AND e.name = {}",
					quote_string(&b.package),
					quote_string(&b.name)
				),
				event_clause(b),
			));
		}
		if let Some(a) = now
			&& a != b
		{
			steps.push(event_clause(a));
		}
	}
	for a in &after.events {
		if !before.events.iter().any(|b| key(b) == key(a)) {
			steps.push(event_clause(a));
		}
	}
	let tkey = |t: &XeTarget| t.full_name().to_lowercase();
	for b in &before.targets {
		let now = after.targets.iter().find(|a| tkey(a) == tkey(b));
		if now != Some(b) {
			steps.push(format!("DROP TARGET {}", dotted(&b.full_name())));
			let full = b.full_name();
			let (package, target) = full.split_once('.').unwrap_or(("", &full));
			undo.push((
				format!(
					"sys.server_event_session_targets AS e ON e.event_session_id = s.event_session_id AND e.package = {} AND e.name = {}",
					quote_string(package),
					quote_string(target)
				),
				target_clause(b),
			));
		}
		if let Some(a) = now
			&& a != b
		{
			steps.push(target_clause(a));
		}
	}
	for a in &after.targets {
		if !before.targets.iter().any(|b| tkey(b) == tkey(a)) {
			steps.push(target_clause(a));
		}
	}
	(steps, undo)
}

/// What changed in a session: events and targets changed are dropped and added again (SQL Server can't change one in
/// place), options are set. Options other than the startup state change only while it is stopped: a running session
/// (`running`, checked again on the server) is stopped first and started again at the end. A statement that fails
/// puts back what was dropped and starts the session again before the error is raised.
pub fn xe_alter_script(before: &XeSessionDefinition, after: &XeSessionDefinition, running: bool) -> String {
	let name = &before.name;
	let (steps, undo) = changes(before, after);
	let changed = options(Some(&before.options), &after.options);
	let restart = running && changed.iter().any(|o| !o.starts_with("STARTUP_STATE"));
	if steps.is_empty() && changed.is_empty() {
		return String::new();
	}
	let head = session(name);
	let quoted = quote_string(name.trim());
	let mut out = String::from(
		"SET XACT_ABORT ON;
",
	);
	if restart {
		let _ = writeln!(
			out,
			"DECLARE @running bit = IIF(EXISTS (SELECT 1 FROM sys.dm_xe_sessions WHERE name = {quoted}), 1, 0);"
		);
	}
	out.push_str(
		"BEGIN TRY
",
	);
	if restart {
		let _ = writeln!(
			out,
			"\t-- Its options change only while it is stopped: it starts again at the end.\n\tIF @running = 1 ALTER {head} STATE = STOP;"
		);
	}
	for s in steps {
		let _ = writeln!(out, "\tALTER {head}\n\t{};", s.replace('\n', "\n\t"));
	}
	if !changed.is_empty() {
		let _ = writeln!(out, "\tALTER {head}\n\tWITH ({});", changed.join(", "));
	}
	if restart {
		let _ = writeln!(out, "\tIF @running = 1 ALTER {head} STATE = START;");
	}
	out.push_str("END TRY\nBEGIN CATCH\n");
	if !undo.is_empty() {
		out.push_str("\t-- Puts back what was dropped.\n");
	}
	for (gone, clause) in undo {
		let _ = writeln!(
			out,
			"\tIF NOT EXISTS (SELECT 1 FROM sys.server_event_sessions AS s JOIN {} WHERE s.name = {quoted})\n\t\tALTER {head}\n\t\t{};",
			gone,
			clause.replace('\n', "\n\t\t")
		);
	}
	if restart {
		let _ = writeln!(
			out,
			"\tIF @running = 1 AND NOT EXISTS (SELECT 1 FROM sys.dm_xe_sessions WHERE name = {quoted})\n\t\tALTER {head} STATE = START;"
		);
	}
	out.push_str("\tSET XACT_ABORT OFF;\n\tTHROW;\nEND CATCH\nSET XACT_ABORT OFF;\nGO\n");
	out
}

/// Start Session / Stop Session.
pub fn xe_state_script(name: &str, start: bool) -> String {
	format!(
		"ALTER {} STATE = {};\nGO\n",
		session(name),
		if start { "START" } else { "STOP" }
	)
}

/// Delete (a running session stops first; its event files stay on disk).
pub fn xe_drop_script(name: &str) -> String {
	format!("DROP {};\nGO\n", session(name))
}

#[cfg(test)]
mod tests {
	use ssmw_domain::xevents::{XeTarget, XeTemplate};

	use super::*;

	#[test]
	fn a_new_session_has_its_events_targets_and_options() {
		let s = XeTemplate::Errors.session("errors]x");
		let script = xe_create_script(&s, true);
		assert!(script.contains("CREATE EVENT SESSION [errors]]x] ON SERVER\nADD EVENT [sqlserver].[error_reported]("));
		assert!(script.contains("ACTION([sqlserver].[client_app_name], "), "{script}");
		assert!(script.contains("WHERE ([severity]>=(11)))"), "{script}");
		assert!(
			script.contains("ADD TARGET [package0].[event_file](SET filename=N'errors]x.xel')"),
			"{script}"
		);
		assert!(script.contains("MAX_DISPATCH_LATENCY = 30 SECONDS"), "{script}");
		assert!(script.contains("STARTUP_STATE = OFF);\nALTER EVENT SESSION [errors]]x] ON SERVER STATE = START;"));
		assert!(!script.contains("BEGIN TRANSACTION"));
	}

	#[test]
	fn only_changes_are_sent_and_options_restart_a_running_session() {
		let before = XeTemplate::SlowQueries.session("slow");
		assert_eq!(xe_alter_script(&before, &before, true), "");
		let mut after = before.clone();
		after.events[0].predicate = "[duration]>=(5000000)".into();
		after.events.push(XeEvent::new("sqlserver", "xml_deadlock_report"));
		after.targets.push(XeTarget::RingBuffer {
			max_memory_kb: 0,
			max_events: 500,
		});
		let script = xe_alter_script(&before, &after, true);
		assert!(
			script.contains("DROP EVENT [sqlserver].[rpc_completed];\n\tALTER EVENT SESSION [slow] ON SERVER\n\tADD EVENT")
		);
		assert!(script.contains("WHERE ([duration]>=(5000000))"), "{script}");
		assert!(
			!script.contains("DROP EVENT [sqlserver].[sql_batch_completed]"),
			"{script}"
		);
		assert!(
			script.contains("ADD EVENT [sqlserver].[xml_deadlock_report];"),
			"{script}"
		);
		assert!(
			script.contains("ADD TARGET [package0].[ring_buffer](SET max_events_limit=(500));"),
			"{script}"
		);
		assert!(!script.contains("STATE = STOP"), "{script}");
		// A failure puts the dropped event back.
		assert!(
			script.contains("AND e.package = N'sqlserver' AND e.name = N'rpc_completed' WHERE s.name = N'slow')\n\t\tALTER EVENT SESSION [slow] ON SERVER\n\t\tADD EVENT [sqlserver].[rpc_completed]"),
			"{script}"
		);
		assert!(
			script.ends_with("\tTHROW;\nEND CATCH\nSET XACT_ABORT OFF;\nGO\n"),
			"{script}"
		);

		let mut started = before.clone();
		started.options.startup = true;
		let script = xe_alter_script(&before, &started, true);
		assert_eq!(
			script,
			"SET XACT_ABORT ON;\nBEGIN TRY\n\tALTER EVENT SESSION [slow] ON SERVER\n\tWITH (STARTUP_STATE = ON);\nEND TRY\nBEGIN \
			 CATCH\n\tSET XACT_ABORT OFF;\n\tTHROW;\nEND CATCH\nSET XACT_ABORT OFF;\nGO\n"
		);

		let mut bigger = before.clone();
		bigger.options.max_memory_kb = 8192;
		let script = xe_alter_script(&before, &bigger, true);
		assert!(script.contains(
			"IF @running = 1 ALTER EVENT SESSION [slow] ON SERVER STATE = STOP;\n\tALTER EVENT SESSION [slow] ON \
			 SERVER\n\tWITH (MAX_MEMORY = 8192 KB);\n\tIF @running = 1 ALTER EVENT SESSION [slow] ON SERVER STATE = \
			 START;\nEND TRY"
		));
		assert!(script.contains("IF @running = 1 AND NOT EXISTS"), "{script}");
		assert!(!xe_alter_script(&before, &bigger, false).contains("STATE ="));
	}

	#[test]
	fn fields_keep_their_kind_and_odd_names_are_left_out() {
		let mut e = XeEvent::new("sqlserver", "sql_statement_completed");
		e.fields = vec![
			XeField {
				name: "collect_statement".into(),
				value: "1".into(),
				text: false,
			},
			XeField {
				name: "bad name=(1)); DROP".into(),
				value: "1".into(),
				text: false,
			},
			XeField {
				name: "note".into(),
				value: "it's".into(),
				text: true,
			},
		];
		assert_eq!(
			event_clause(&e),
			"ADD EVENT [sqlserver].[sql_statement_completed](\n\tSET collect_statement=(1), note=N'it''s')"
		);
	}

	#[test]
	fn state_and_drop() {
		assert_eq!(
			xe_state_script("s", false),
			"ALTER EVENT SESSION [s] ON SERVER STATE = STOP;\nGO\n"
		);
		assert_eq!(xe_drop_script("s"), "DROP EVENT SESSION [s] ON SERVER;\nGO\n");
	}
}
