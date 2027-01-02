//! An [`Outline`] from the six result sets of `sql/script/outline.sql`.

use std::collections::HashMap;

use ssmw_application::ports::Rows;
use ssmw_domain::outline::{GrantState, Granted, GrantedOn, Outline, Part, PartKind, PartText};

use super::table::{flag, int, opt, text};

/// Most objects that are read.
pub(super) const MAX_PARTS: usize = 50_000;

fn number(rows: &Rows, row: &[ssmw_application::ports::Value], name: &str) -> Option<i64> {
	rows.column(name).and_then(|i| row[i].as_i64())
}

#[allow(clippy::too_many_lines, reason = "one answer, its result sets in order")]
pub(super) fn assemble(database: &str, sets: &[Rows]) -> Outline {
	let mut out = Outline {
		database: database.to_owned(),
		truncated: sets.iter().any(|s| s.rows.len() > MAX_PARTS),
		..Outline::default()
	};
	// The places of the objects, for who needs whom.
	let mut places: HashMap<i64, u32> = HashMap::new();
	if let Some(objects) = sets.first() {
		for row in &objects.rows {
			let Some(kind) = PartKind::from_code(&text(objects, row, "type")) else {
				continue;
			};
			let place = u32::try_from(out.parts.len()).unwrap_or(u32::MAX);
			places.insert(int(objects, row, "object_id"), place);
			let parent = opt(objects, row, "parent_schema").zip(opt(objects, row, "parent"));
			out.parts.push(Part {
				kind,
				schema: opt(objects, row, "schema"),
				name: text(objects, row, "name"),
				parent: parent.filter(|_| kind == PartKind::Trigger),
				rows: number(objects, row, "row_count"),
				modified: opt(objects, row, "modified"),
				text: None,
			});
		}
	}
	if let Some(others) = sets.get(1) {
		// Values of partition functions, and filegroups of schemes.
		let listed = |kind: &str, name: &str| -> Vec<(String, String)> {
			let Some(values) = sets.get(2) else { return Vec::new() };
			let mine = values
				.rows
				.iter()
				.filter(|r| text(values, r, "kind") == kind && text(values, r, "name") == name);
			mine
				.map(|r| (text(values, r, "value"), text(values, r, "type")))
				.collect()
		};
		for row in &others.rows {
			let code = text(others, row, "kind");
			let Some(kind) = PartKind::from_code(&code) else {
				continue;
			};
			let name = text(others, row, "name");
			let said = text(others, row, "text");
			let more = match kind {
				PartKind::XmlSchemas => Some(PartText::Xml(said)),
				PartKind::PartitionFunction => Some(PartText::Function {
					type_sql: said,
					right: flag(others, row, "side"),
					values: listed(&code, &name),
				}),
				PartKind::PartitionScheme => Some(PartText::Scheme {
					function: said,
					filegroups: listed(&code, &name).into_iter().map(|(group, _)| group).collect(),
				}),
				_ => None,
			};
			out.parts.push(Part {
				kind,
				schema: opt(others, row, "schema"),
				name,
				parent: None,
				rows: None,
				modified: None,
				text: more,
			});
		}
	}
	if let Some(needs) = sets.get(3) {
		for row in &needs.rows {
			let place = |name: &str| places.get(&int(needs, row, name)).copied();
			if let (Some(a), Some(b)) = (place("object_id"), place("needs")) {
				out.needs.push((a, b));
			}
		}
	}
	if let Some(granted) = sets.get(4) {
		for row in &granted.rows {
			let name = text(granted, row, "name");
			let on = match int(granted, row, "class") {
				0 => GrantedOn::Database,
				3 => GrantedOn::Schema(name),
				_ => GrantedOn::Object {
					schema: text(granted, row, "schema"),
					name,
					column: opt(granted, row, "column_name"),
				},
			};
			out.granted.push(Granted {
				on,
				state: match text(granted, row, "state").as_str() {
					"D" => GrantState::Deny,
					"W" => GrantState::WithGrantOption,
					_ => GrantState::Grant,
				},
				permission: text(granted, row, "permission"),
				to: text(granted, row, "grantee"),
			});
		}
	}
	if let Some(members) = sets.get(5) {
		let pairs = members
			.rows
			.iter()
			.map(|r| (text(members, r, "role"), text(members, r, "member")));
		out.members.extend(pairs);
	}
	out
}
