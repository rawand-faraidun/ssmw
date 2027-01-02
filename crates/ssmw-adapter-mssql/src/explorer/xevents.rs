//! Extended Events sessions: the Session page's data, the events a session's target keeps, start and stop. Events
//! come as XML (a ring buffer's target data, an event file's `event_data`):
//! `<event name="…" timestamp="…"><data name="…"><value>…</value><text>…</text></data><action name="…">…</action>`.

use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use ssmw_application::ports::{SqlParam, SqlSession};
use ssmw_application::{Error, Result};
use ssmw_domain::xevents::{
	XeCursor, XeEvent, XeEventBatch, XeEventRow, XeField, XeObjectInfo, XeOptions, XePartition, XeRead, XeRetention,
	XeSessionDefinition, XeSessionForm, XeTarget,
};

use super::Row;

fn attr(e: &BytesStart<'_>, name: &str) -> String {
	e.attributes()
		.filter_map(Result::ok)
		.find(|a| a.key.as_ref() == name)
		.map(|a| {
			a.normalized_value(XmlVersion::Implicit1_0)
				.map_or_else(|_| a.value.clone().into_owned(), std::borrow::Cow::into_owned)
		})
		.unwrap_or_default()
}

/// XML text without its entities (`&lt;`, `&#10;` …).
fn unescape(raw: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	let mut rest = raw;
	while let Some(at) = rest.find('&') {
		out.push_str(&rest[..at]);
		let after = &rest[at + 1..];
		let Some(end) = after.find(';') else {
			out.push_str(&rest[at..]);
			return out;
		};
		let entity = &after[..end];
		let c = match entity {
			"lt" => Some('<'),
			"gt" => Some('>'),
			"amp" => Some('&'),
			"quot" => Some('"'),
			"apos" => Some('\''),
			_ => entity
				.strip_prefix("#x")
				.and_then(|h| u32::from_str_radix(h, 16).ok())
				.or_else(|| entity.strip_prefix('#').and_then(|d| d.parse().ok()))
				.and_then(char::from_u32),
		};
		match c {
			Some(c) => out.push(c),
			None => out.push_str(&rest[at..=at + 1 + end]),
		}
		rest = &after[end + 1..];
	}
	out.push_str(rest);
	out
}

/// What a `<value>` or `<text>` holds: its text (`CDATA` sections as they are), or the XML inside it as it is (a
/// deadlock graph).
fn content(raw: &str) -> String {
	let mut out = String::new();
	let mut rest = raw;
	loop {
		let (plain, cdata) = rest.split_once("<![CDATA[").unwrap_or((rest, ""));
		if plain.contains('<') {
			return raw.trim().to_owned();
		}
		out.push_str(&unescape(plain));
		if cdata.is_empty() && !rest.contains("<![CDATA[") {
			return out;
		}
		let (inside, after) = cdata.split_once("]]>").unwrap_or((cdata, ""));
		out.push_str(inside);
		rest = after;
	}
}

/// Adds the events `xml` holds to `out`, in order. A field's map text is taken over its key.
pub(crate) fn read_events(xml: &str, out: &mut Vec<XeEventRow>) -> Result<(), String> {
	let mut reader = Reader::from_str(xml);
	let mut row: Option<XeEventRow> = None;
	// The field being read: its name, value and text.
	let mut field: Option<(String, String, String)> = None;
	// Inside a `<value>` (false) or `<text>` (true): where its content starts, and its depth.
	let mut capture: Option<(bool, usize, usize)> = None;
	let mut depth = 0_usize;
	loop {
		let event = reader.read_event().map_err(|e| e.to_string())?;
		let at = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
		match event {
			Event::Start(e) => {
				depth += 1;
				if capture.is_some() {
					continue;
				}
				match e.local_name().as_ref() {
					"event" => {
						row = Some(XeEventRow {
							name: attr(&e, "name"),
							timestamp: attr(&e, "timestamp"),
							fields: Vec::new(),
						});
					}
					"data" | "action" if row.is_some() => field = Some((attr(&e, "name"), String::new(), String::new())),
					"value" if field.is_some() => capture = Some((false, at, depth)),
					"text" if field.is_some() => capture = Some((true, at, depth)),
					_ => {}
				}
			}
			Event::Empty(e) if capture.is_none() => match e.local_name().as_ref() {
				"event" => out.push(XeEventRow {
					name: attr(&e, "name"),
					timestamp: attr(&e, "timestamp"),
					fields: Vec::new(),
				}),
				"data" | "action" => {
					if let Some(r) = row.as_mut() {
						r.fields.push((attr(&e, "name"), String::new()));
					}
				}
				_ => {}
			},
			Event::End(e) => {
				match capture {
					Some((text, start, d)) if d == depth => {
						let end = at.saturating_sub(e.name().as_ref().len() + 3);
						let value = content(xml.get(start..end).unwrap_or_default());
						if let Some(f) = field.as_mut() {
							if text {
								f.2 = value;
							} else {
								f.1 = value;
							}
						}
						capture = None;
					}
					Some(_) => {}
					None => match e.local_name().as_ref() {
						"data" | "action" => {
							if let (Some((name, value, text)), Some(r)) = (field.take(), row.as_mut()) {
								r.fields.push((name, if text.is_empty() { value } else { text }));
							}
						}
						"event" => {
							if let Some(r) = row.take() {
								out.push(r);
							}
						}
						_ => {}
					},
				}
				depth = depth.saturating_sub(1);
			}
			Event::Eof => break,
			_ => {}
		}
	}
	Ok(())
}

/// Events read from an event file in one go (the rest waits for the next read).
const FILE_LIMIT: i64 = 2000;
/// Events kept from a ring buffer (its newest).
const RING_LIMIT: usize = 10_000;

fn retention(code: Option<&str>) -> XeRetention {
	match code {
		Some("M") => XeRetention::MultipleEventLoss,
		Some("N") => XeRetention::NoEventLoss,
		_ => XeRetention::SingleEventLoss,
	}
}

fn partition(code: Option<&str>) -> XePartition {
	match code {
		Some("N") => XePartition::PerNode,
		Some("C") => XePartition::PerCpu,
		_ => XePartition::None,
	}
}

/// A target SSMW edits when it sets only these fields, else kept as it is.
fn target(package: String, name: String, fields: Vec<XeField>) -> XeTarget {
	let only = |known: &[&str]| fields.iter().all(|f| known.contains(&f.name.as_str()));
	let number = |n: &str| {
		fields
			.iter()
			.find(|f| f.name == n)
			.and_then(|f| f.value.trim().parse().ok())
			.unwrap_or(0)
	};
	match (package.as_str(), name.as_str()) {
		("package0", "event_file") if only(&["filename", "max_file_size", "max_rollover_files"]) => XeTarget::EventFile {
			file: fields
				.iter()
				.find(|f| f.name == "filename")
				.map(|f| f.value.clone())
				.unwrap_or_default(),
			max_file_size_mb: number("max_file_size"),
			max_rollover_files: number("max_rollover_files"),
		},
		("package0", "ring_buffer") if only(&["max_memory", "max_events_limit"]) => XeTarget::RingBuffer {
			max_memory_kb: number("max_memory"),
			max_events: number("max_events_limit"),
		},
		_ => XeTarget::Other { package, name, fields },
	}
}

/// Events or actions that can be added.
fn catalog(rows: Option<&ssmw_application::ports::Rows>) -> Vec<XeObjectInfo> {
	rows
		.into_iter()
		.flat_map(|set| set.rows.iter().map(move |r| Row(set, r)))
		.filter_map(|r| {
			Some(XeObjectInfo {
				package: r.text("package")?,
				name: r.text("name")?,
				description: r.text("description").unwrap_or_default(),
			})
		})
		.collect()
}

pub(super) async fn session_form(session: &mut dyn SqlSession, name: Option<&str>) -> Result<XeSessionForm> {
	let param = name.map_or(SqlParam::Null, |n| SqlParam::Text(n.to_owned()));
	let sets = session
		.query(
			include_str!("../../sql/xevents/session_form.sql"),
			&[("name", param)],
			20_000,
		)
		.await?;
	let rows = |i: usize| {
		sets
			.get(i)
			.into_iter()
			.flat_map(|rows| rows.rows.iter().map(move |r| Row(rows, r)))
	};
	let int = |r: Row<'_>, n: &str| r.0.column(n).and_then(|i| r.1[i].as_i64()).unwrap_or_default();
	let mut fields: Vec<(i64, XeField)> = rows(4)
		.filter_map(|r| {
			Some((
				int(r, "object_id"),
				XeField {
					name: r.text("name")?,
					value: r.text("value").unwrap_or_default(),
					text: r.flag("is_text"),
				},
			))
		})
		.collect();
	let mut take_fields = |id: i64| -> Vec<XeField> {
		let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut fields).into_iter().partition(|(o, _)| *o == id);
		fields = rest;
		mine.into_iter().map(|(_, f)| f).collect()
	};
	let actions: Vec<(i64, String)> = rows(2)
		.filter_map(|r| {
			Some((
				int(r, "event_id"),
				format!("{}.{}", r.text("package")?, r.text("name")?),
			))
		})
		.collect();
	let events: Vec<XeEvent> = rows(1)
		.filter_map(|r| {
			let id = int(r, "event_id");
			Some(XeEvent {
				package: r.text("package")?,
				name: r.text("name")?,
				actions: actions
					.iter()
					.filter(|(e, _)| *e == id)
					.map(|(_, a)| a.clone())
					.collect(),
				predicate: r.text("predicate").unwrap_or_default(),
				fields: take_fields(id),
			})
		})
		.collect();
	let targets: Vec<XeTarget> = rows(3)
		.filter_map(|r| {
			let id = int(r, "target_id");
			Some(target(r.text("package")?, r.text("name")?, take_fields(id)))
		})
		.collect();
	let head = rows(0).next();
	let running = head.is_some_and(|h| h.flag("running"));
	let definition = head.and_then(|h| {
		let latency = int(h, "max_dispatch_latency");
		Some(XeSessionDefinition {
			name: h.text("name")?,
			events: events.clone(),
			targets: targets.clone(),
			options: XeOptions {
				max_memory_kb: int(h, "max_memory"),
				retention: retention(h.text("event_retention_mode").as_deref()),
				// Milliseconds; SSMW sets whole seconds (0: infinite).
				max_dispatch_latency_s: if latency <= 0 { 0 } else { (latency + 999) / 1000 },
				max_event_size_kb: int(h, "max_event_size"),
				partition: partition(h.text("memory_partition_mode").as_deref()),
				track_causality: h.flag("track_causality"),
				startup: h.flag("startup_state"),
			},
		})
	});
	if name.is_some() && definition.is_none() {
		return Err(Error::NotFound);
	}
	Ok(XeSessionForm {
		session: definition,
		running,
		events: catalog(sets.get(5)),
		actions: catalog(sets.get(6)),
		names: rows(7).filter_map(|r| r.text("name")).collect(),
		log_folder: rows(8).next().and_then(|r| r.text("log_folder")).unwrap_or_default(),
	})
}

/// How many of a read's rows (event XML, file, buffer offset) to keep, and where the next read starts. A read that
/// stopped inside a buffer leaves that buffer's events for the next one (it starts after a buffer); a buffer bigger
/// than a read is read on from where this one stopped.
fn next_cursor(rows: &[(String, String, i64)], start: XeCursor, more: bool) -> (usize, XeCursor) {
	let buffer = |r: &(String, String, i64)| (r.1.clone(), r.2);
	if !more {
		let next = rows.last().map_or(start, |r| XeCursor {
			buffer: Some(buffer(r)),
			skip: 0,
		});
		return (rows.len(), next);
	}
	let last = rows.last().map(buffer);
	let whole = rows.iter().take_while(|r| Some(buffer(r)) != last).count();
	if whole == 0 {
		let skip = start.skip.saturating_add(u32::try_from(rows.len()).unwrap_or(u32::MAX));
		(
			rows.len(),
			XeCursor {
				buffer: start.buffer,
				skip,
			},
		)
	} else {
		(
			whole,
			XeCursor {
				buffer: Some(buffer(&rows[whole - 1])),
				skip: 0,
			},
		)
	}
}

pub(super) async fn read(session: &mut dyn SqlSession, name: &str, what: &XeRead) -> Result<XeEventBatch> {
	let text = |v: &str| SqlParam::Text(v.to_owned());
	match what {
		XeRead::RingBuffer => {
			let sets = session
				.query(
					include_str!("../../sql/xevents/ring_buffer.sql"),
					&[("name", text(name))],
					1,
				)
				.await?;
			let head = sets.first().and_then(|rows| rows.rows.first().map(|r| Row(rows, r)));
			let mut events = Vec::new();
			if let Some(xml) = head.and_then(|h| h.text("target_data")) {
				read_events(&xml, &mut events).map_err(|e| Error::Invalid(format!("ring buffer: {e}")))?;
			}
			let cut = events.len().saturating_sub(RING_LIMIT);
			events.drain(..cut);
			Ok(XeEventBatch {
				events,
				after: XeCursor::default(),
				more: false,
				restarted: false,
				running: head.is_some_and(|h| h.flag("running")),
				has_file: head.is_some_and(|h| h.flag("has_file")),
				has_ring: head.is_some_and(|h| h.flag("has_ring")),
			})
		}
		XeRead::EventFile { after } => read_file(session, name, after).await,
	}
}

/// Event files from `after` on.
async fn read_file(session: &mut dyn SqlSession, name: &str, after: &XeCursor) -> Result<XeEventBatch> {
	let text = |v: &str| SqlParam::Text(v.to_owned());
	let (file, offset) = after
		.buffer
		.as_ref()
		.map_or((SqlParam::Null, SqlParam::Null), |(f, o)| (text(f), SqlParam::Int(*o)));
	let sets = session
		.query(
			include_str!("../../sql/xevents/event_file.sql"),
			&[
				("name", text(name)),
				("file", file),
				("offset", offset),
				("skip", SqlParam::Int(i64::from(after.skip))),
				("limit", SqlParam::Int(FILE_LIMIT)),
			],
			usize::try_from(FILE_LIMIT + 1 + i64::from(after.skip)).unwrap_or(usize::MAX),
		)
		.await?;
	let head = sets.first().and_then(|rows| rows.rows.first().map(|r| Row(rows, r)));
	// The last set says whether the read started again; the events are the one before it.
	let restarted = sets
		.last()
		.and_then(|rows| rows.rows.first().map(|r| Row(rows, r)))
		.is_some_and(|r| r.flag("restarted"));
	let skip = if restarted {
		0
	} else {
		usize::try_from(after.skip).unwrap_or(0)
	};
	let rows: Vec<(String, String, i64)> = sets
		.len()
		.checked_sub(2)
		.filter(|&i| i > 0)
		.and_then(|i| sets.get(i))
		.into_iter()
		.flat_map(|set| set.rows.iter().map(move |r| Row(set, r)))
		.filter_map(|r| {
			let offset = r.0.column("file_offset").and_then(|i| r.1[i].as_i64())?;
			Some((r.text("event_data")?, r.text("file_name")?, offset))
		})
		.skip(skip)
		.collect();
	let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > FILE_LIMIT;
	let start = if restarted { XeCursor::default() } else { after.clone() };
	let (keep, next) = next_cursor(&rows, start, more);
	let mut events = Vec::new();
	for (xml, _, _) in &rows[..keep] {
		read_events(xml, &mut events).map_err(|e| Error::Invalid(format!("event file: {e}")))?;
	}
	Ok(XeEventBatch {
		events,
		after: next,
		more,
		restarted,
		running: head.is_some_and(|h| h.flag("running")),
		has_file: head.is_some_and(|h| h.flag("has_file")),
		has_ring: head.is_some_and(|h| h.flag("has_ring")),
	})
}

/// Start Session / Stop Session.
pub(super) async fn set_state(session: &mut dyn SqlSession, name: &str, start: bool) -> Result<()> {
	let script = ssmw_scripting::xevents::xe_state_script(name, start);
	let statement = script.trim_end().trim_end_matches("GO").trim_end();
	session.query(statement, &[], 0).await?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_read_keeps_whole_buffers_and_reads_on_inside_a_big_one() {
		let row = |file: &str, at: i64| (String::new(), file.to_owned(), at);
		let start = XeCursor {
			buffer: Some(("a".into(), 0)),
			skip: 0,
		};
		let rows = [row("a", 1), row("a", 1), row("a", 2)];
		assert_eq!(
			next_cursor(&rows, start.clone(), true),
			(
				2,
				XeCursor {
					buffer: Some(("a".into(), 1)),
					skip: 0
				}
			)
		);
		// All of one buffer, and more of it waits: the next read skips what was taken.
		let rows = [row("a", 1), row("a", 1)];
		let (keep, next) = next_cursor(
			&rows,
			XeCursor {
				skip: 3,
				..start.clone()
			},
			true,
		);
		assert_eq!((keep, next.buffer.clone(), next.skip), (2, start.buffer.clone(), 5));
		assert_eq!(next_cursor(&[], start.clone(), false), (0, start));
	}

	#[test]
	fn ring_buffer_events_take_map_texts_and_keep_nested_xml() {
		let xml = r#"<RingBufferTarget eventCount="2"><event name="error_reported" package="sqlserver" timestamp="2026-12-25T14:23:23.099Z"><data name="error_number"><type name="int32" package="package0"/><value>50000</value></data><data name="category"><type name="error_category" package="sqlserver"/><value>2</value><text>SERVER</text></data><data name="message"><value>probe &lt;two&gt; &amp; "x"&#10;</value></data><data name="nsp"><value><![CDATA[a<b]]></value></data><action name="sql_text" package="sqlserver"><type name="unicode_string" package="package0"/><value>RAISERROR('a', 16, 1)</value></action></event><event name="xml_deadlock_report" package="sqlserver" timestamp="2026-12-25T15:00:00.000Z"><data name="xml_report"><type name="xml" package="package0"/><value><deadlock><victim-list><victimProcess id="p1"/></victim-list></deadlock></value></data><data name="empty"/></event></RingBufferTarget>"#;
		let mut out = Vec::new();
		read_events(xml, &mut out).expect("read");
		assert_eq!(out.len(), 2);
		assert_eq!(out[0].name, "error_reported");
		assert_eq!(out[0].timestamp, "2026-12-25T14:23:23.099Z");
		assert_eq!(
			out[0].fields,
			vec![
				("error_number".to_owned(), "50000".to_owned()),
				("category".to_owned(), "SERVER".to_owned()),
				("message".to_owned(), "probe <two> & \"x\"\n".to_owned()),
				("nsp".to_owned(), "a<b".to_owned()),
				("sql_text".to_owned(), "RAISERROR('a', 16, 1)".to_owned()),
			]
		);
		assert_eq!(
			out[1].fields,
			vec![
				(
					"xml_report".to_owned(),
					r#"<deadlock><victim-list><victimProcess id="p1"/></victim-list></deadlock>"#.to_owned()
				),
				("empty".to_owned(), String::new()),
			]
		);
	}

	#[test]
	fn a_broken_document_is_an_error_and_odd_entities_stay() {
		assert_eq!(unescape("a &bogus; b &amp c"), "a &bogus; b &amp c");
		let mut out = Vec::new();
		assert!(read_events("<event name=\"x\"><data name=\"a\"><value>1</data></event>", &mut out).is_err());
	}
}
