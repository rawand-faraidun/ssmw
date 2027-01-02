//! Extended Events sessions on the server: the events they collect (with actions and a filter), where they keep
//! them (an event file, a ring buffer in memory) and their options, as `sys.server_event_sessions` keeps them; and
//! the events read back from a session's target.

use serde::{Deserialize, Serialize};

/// A customizable field of an event or a target: `SET name = (value)`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeField {
	pub name: String,
	pub value: String,
	/// A string (`N'…'`), not a number.
	pub text: bool,
}

/// An event a session collects.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeEvent {
	pub package: String,
	pub name: String,
	/// `package.action`, in order.
	pub actions: Vec<String>,
	/// The filter, as `WHERE` takes it (empty: none). SQL Server keeps it as `([field]>(5))`.
	pub predicate: String,
	/// Its customizable fields (`collect_statement` …), kept as they are.
	pub fields: Vec<XeField>,
}

impl XeEvent {
	pub fn new(package: &str, name: &str) -> Self {
		Self {
			package: package.to_owned(),
			name: name.to_owned(),
			..Self::default()
		}
	}

	/// `sqlserver.error_reported`.
	pub fn full_name(&self) -> String {
		format!("{}.{}", self.package, self.name)
	}
}

/// Where a session keeps what it collects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum XeTarget {
	/// `package0.event_file`: `.xel` files; a name without a folder goes to the error log's folder.
	EventFile {
		file: String,
		/// MB; 0: SQL Server's default (1 GB).
		max_file_size_mb: i64,
		/// 0: SQL Server's default (5).
		max_rollover_files: i64,
	},
	/// `package0.ring_buffer`: the latest events in memory.
	RingBuffer {
		/// KB; 0: no limit but the session's memory.
		max_memory_kb: i64,
		/// 0: SQL Server's default (1000).
		max_events: i64,
	},
	/// Any other target (histogram, pair matching …): kept as it is.
	Other {
		package: String,
		name: String,
		fields: Vec<XeField>,
	},
}

impl XeTarget {
	/// `package0.event_file`.
	pub fn full_name(&self) -> String {
		match self {
			Self::EventFile { .. } => "package0.event_file".to_owned(),
			Self::RingBuffer { .. } => "package0.ring_buffer".to_owned(),
			Self::Other { package, name, .. } => format!("{package}.{name}"),
		}
	}
}

/// What a session may drop when it can't keep up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum XeRetention {
	#[default]
	SingleEventLoss,
	MultipleEventLoss,
	NoEventLoss,
}

impl XeRetention {
	pub const fn sql(self) -> &'static str {
		match self {
			Self::SingleEventLoss => "ALLOW_SINGLE_EVENT_LOSS",
			Self::MultipleEventLoss => "ALLOW_MULTIPLE_EVENT_LOSS",
			Self::NoEventLoss => "NO_EVENT_LOSS",
		}
	}
}

/// How a session's buffers are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum XePartition {
	#[default]
	None,
	PerNode,
	PerCpu,
}

impl XePartition {
	pub const fn sql(self) -> &'static str {
		match self {
			Self::None => "NONE",
			Self::PerNode => "PER_NODE",
			Self::PerCpu => "PER_CPU",
		}
	}
}

/// A session's options (`WITH (…)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XeOptions {
	pub max_memory_kb: i64,
	pub retention: XeRetention,
	/// Seconds; 0: `INFINITE`.
	pub max_dispatch_latency_s: i64,
	pub max_event_size_kb: i64,
	pub partition: XePartition,
	pub track_causality: bool,
	/// Starts with the server.
	pub startup: bool,
}

impl Default for XeOptions {
	fn default() -> Self {
		Self {
			max_memory_kb: 4096,
			retention: XeRetention::SingleEventLoss,
			max_dispatch_latency_s: 30,
			max_event_size_kb: 0,
			partition: XePartition::None,
			track_causality: false,
			startup: false,
		}
	}
}

/// A session.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeSessionDefinition {
	pub name: String,
	pub events: Vec<XeEvent>,
	pub targets: Vec<XeTarget>,
	pub options: XeOptions,
}

/// An event or action SQL Server offers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeObjectInfo {
	pub package: String,
	pub name: String,
	pub description: String,
}

impl XeObjectInfo {
	pub fn full_name(&self) -> String {
		format!("{}.{}", self.package, self.name)
	}
}

/// What the Session page needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeSessionForm {
	/// `None`: a new one.
	pub session: Option<XeSessionDefinition>,
	pub running: bool,
	/// The events and actions that can be added (not private ones).
	pub events: Vec<XeObjectInfo>,
	pub actions: Vec<XeObjectInfo>,
	/// Every session's name.
	pub names: Vec<String>,
	/// Where an event file without a folder goes (the error log's folder).
	pub log_folder: String,
}

/// A session SSMW offers to start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum XeTemplate {
	#[default]
	Empty,
	/// Deadlock graphs.
	Deadlocks,
	/// Batches and procedure calls that took more than a second.
	SlowQueries,
	/// Errors of severity 11 and over.
	Errors,
}

impl XeTemplate {
	pub const ALL: [Self; 4] = [Self::Empty, Self::Deadlocks, Self::SlowQueries, Self::Errors];

	/// A new session after it, keeping its events in a file named after the session.
	pub fn session(self, name: &str) -> XeSessionDefinition {
		let who = |mut e: XeEvent| {
			e.actions = [
				"sqlserver.client_app_name",
				"sqlserver.client_hostname",
				"sqlserver.database_name",
			]
			.into_iter()
			.chain(["sqlserver.session_id", "sqlserver.sql_text", "sqlserver.username"])
			.map(str::to_owned)
			.collect();
			e
		};
		let events = match self {
			Self::Empty => Vec::new(),
			Self::Deadlocks => vec![XeEvent::new("sqlserver", "xml_deadlock_report")],
			Self::SlowQueries => ["rpc_completed", "sql_batch_completed"]
				.into_iter()
				.map(|n| {
					let mut e = who(XeEvent::new("sqlserver", n));
					"[duration]>=(1000000)".clone_into(&mut e.predicate);
					e
				})
				.collect(),
			Self::Errors => {
				let mut e = who(XeEvent::new("sqlserver", "error_reported"));
				"[severity]>=(11)".clone_into(&mut e.predicate);
				vec![e]
			}
		};
		XeSessionDefinition {
			name: name.to_owned(),
			events,
			targets: vec![XeTarget::EventFile {
				file: default_file(name),
				max_file_size_mb: 0,
				max_rollover_files: 0,
			}],
			options: XeOptions::default(),
		}
	}
}

/// The event file a session named `name` writes by default: `name.xel` in the error log's folder (characters a file
/// name can't hold become `_`).
pub fn default_file(name: &str) -> String {
	let safe: String = name
		.trim()
		.chars()
		.map(|c| {
			if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect();
	format!("{safe}.xel")
}

/// SQL Server's own sessions: stopping or changing them loses what support relies on.
pub fn is_system_session(name: &str) -> bool {
	[
		"system_health",
		"AlwaysOn_health",
		"telemetry_xevents",
		"sp_server_diagnostics session",
		"hkenginexesession",
	]
	.iter()
	.any(|s| s.eq_ignore_ascii_case(name))
}

/// A filter's quotes, brackets and parentheses close, and nothing follows it: no `;`, no comment (it could hide one).
fn predicate_fits(text: &str) -> bool {
	let mut depth = 0_i32;
	let mut chars = text.chars().peekable();
	while let Some(c) = chars.next() {
		match c {
			// 'text' and "text" ('' and "" stay inside), [name] (]] stays inside).
			'\'' | '"' | '[' => {
				let close = if c == '[' { ']' } else { c };
				loop {
					match chars.next() {
						None => return false,
						Some(x) if x == close => {
							if chars.peek() == Some(&close) {
								chars.next();
							} else {
								break;
							}
						}
						Some(_) => {}
					}
				}
			}
			'-' if chars.peek() == Some(&'-') => return false,
			'/' if chars.peek() == Some(&'*') => return false,
			'(' => depth += 1,
			')' => {
				depth -= 1;
				if depth < 0 {
					return false;
				}
			}
			';' | ']' => return false,
			_ => {}
		}
	}
	depth == 0
}

impl XeSessionDefinition {
	/// What has to be fixed before it can be saved.
	pub fn problems(&self) -> Vec<String> {
		let mut out = Vec::new();
		if self.name.trim().is_empty() {
			out.push("Give it a name.".to_owned());
		} else if self.name.chars().count() > 128 {
			out.push("A name has at most 128 characters.".to_owned());
		}
		if self.events.is_empty() {
			out.push("Add an event.".to_owned());
		}
		let mut seen: Vec<String> = Vec::new();
		for e in &self.events {
			let full = e.full_name().to_lowercase();
			if seen.contains(&full) {
				out.push("An event is added once.".to_owned());
				break;
			}
			seen.push(full);
		}
		if self.events.iter().any(|e| !predicate_fits(&e.predicate)) {
			out.push(
				"A filter's quotes, brackets and parentheses have to close, without a semicolon or a comment.".to_owned(),
			);
		}
		if self.events.iter().any(|e| e.predicate.chars().count() > 3000) {
			out.push("A filter has at most 3000 characters.".to_owned());
		}
		let files = self
			.targets
			.iter()
			.filter(|t| matches!(t, XeTarget::EventFile { .. }))
			.count();
		let rings = self
			.targets
			.iter()
			.filter(|t| matches!(t, XeTarget::RingBuffer { .. }))
			.count();
		if files > 1 || rings > 1 {
			out.push("A session has one target of each kind.".to_owned());
		}
		for t in &self.targets {
			match t {
				XeTarget::EventFile {
					file,
					max_file_size_mb,
					max_rollover_files,
				} => {
					if file.trim().is_empty() {
						out.push("Give the event file a name.".to_owned());
					} else if file.chars().count() > 260 {
						out.push("An event file's path has at most 260 characters.".to_owned());
					}
					if *max_file_size_mb < 0 || *max_rollover_files < 0 {
						out.push("A file's size and count can't be negative.".to_owned());
					}
				}
				XeTarget::RingBuffer {
					max_memory_kb,
					max_events,
				} if *max_memory_kb < 0 || *max_events < 0 => {
					out.push("A ring buffer's memory and count can't be negative.".to_owned());
				}
				_ => {}
			}
		}
		let o = &self.options;
		if o.max_memory_kb < 200 {
			out.push("A session needs at least 200 KB of memory.".to_owned());
		}
		if o.max_event_size_kb > 0 && o.max_event_size_kb < o.max_memory_kb {
			out.push("A largest event size, when set, is at least the memory.".to_owned());
		}
		// A file holds at least one buffer (about a third of the memory).
		let buffer_kb = o.max_memory_kb / 3;
		if self.targets.iter().any(|t| {
			matches!(t, XeTarget::EventFile { max_file_size_mb, .. } if *max_file_size_mb > 0 && max_file_size_mb.saturating_mul(1024) <= buffer_kb)
		}) {
			out.push("An event file's size has to be more than a third of the memory.".to_owned());
		}
		if o.max_dispatch_latency_s < 0 || o.max_event_size_kb < 0 {
			out.push("The latency and event size can't be negative.".to_owned());
		}
		out
	}
}

/// One event read back from a target.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeEventRow {
	/// `sql_batch_completed`.
	pub name: String,
	/// As SQL Server writes it (UTC, ISO 8601).
	pub timestamp: String,
	/// Its data, then its actions: name and value (a map's text, not its key).
	pub fields: Vec<(String, String)>,
}

/// Where an event-file read goes on: after the buffer at `buffer` (file and offset; `None`: from the start), leaving
/// out the first `skip` events of the next one (a buffer holding more than one read takes).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeCursor {
	pub buffer: Option<(String, i64)>,
	pub skip: u32,
}

/// Which target to read, and from where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum XeRead {
	/// The whole ring buffer.
	RingBuffer,
	/// The event files, after the last event read.
	EventFile { after: XeCursor },
}

/// What a read brought back.
#[allow(clippy::struct_excessive_bools, reason = "independent facts of one read")]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XeEventBatch {
	pub events: Vec<XeEventRow>,
	/// An event file's place after these events: the next read starts there.
	pub after: XeCursor,
	/// More events wait in the files (the read stopped at its limit).
	pub more: bool,
	/// The file the read was in is gone (rolled over): it started again from the oldest one, events between may be
	/// missing.
	pub restarted: bool,
	pub running: bool,
	/// The session has an event file / a ring buffer to read.
	pub has_file: bool,
	pub has_ring: bool,
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn templates_are_ready_to_save_and_empty_needs_an_event() {
		for t in XeTemplate::ALL {
			let s = t.session("probe");
			let problems = s.problems();
			if t == XeTemplate::Empty {
				assert_eq!(problems, vec!["Add an event.".to_owned()]);
			} else {
				assert!(problems.is_empty(), "{t:?}: {problems:?}");
			}
		}
	}

	#[test]
	fn filters_have_to_close() {
		assert!(predicate_fits("([severity]>=(11)) AND [message] like N'%a)b%'"));
		assert!(!predicate_fits("([severity]>=(11)"));
		assert!(!predicate_fits("[x]=(1)); DROP TABLE t"));
		assert!(!predicate_fits("[m]=N'open"));
		assert!(predicate_fits("[sqlserver].[database_name]=N'a]]''b' AND [x]=(1)"));
		assert!(!predicate_fits("[severity]>=(11) /*'*/)); SELECT 1/0; --'"));
		assert!(!predicate_fits("[severity]>=(11) -- note"));
		assert!(!predicate_fits("[a]]=(1)"));
		assert_eq!(default_file("a/b:c*"), "a_b_c_.xel");
	}

	#[test]
	fn duplicate_events_and_targets_are_problems() {
		let mut s = XeTemplate::Deadlocks.session("d");
		s.events.push(XeEvent::new("SQLServer", "XML_Deadlock_Report"));
		s.targets.push(s.targets[0].clone());
		let p = s.problems();
		assert!(p.contains(&"An event is added once.".to_owned()));
		assert!(p.contains(&"A session has one target of each kind.".to_owned()));
	}

	#[test]
	fn system_sessions_are_known() {
		assert!(is_system_session("System_Health"));
		assert!(!is_system_session("mine"));
	}
}
