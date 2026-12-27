//! A [`Diagram`] from the four result sets of `sql/script/diagram.sql`.

use std::collections::HashMap;

use ssmw_application::ports::Rows;
use ssmw_domain::diagram::{Diagram, DiagramColumn, DiagramTable, Relation};

use super::table::{flag, int, text};

/// Most tables, columns or keys that are read.
pub(super) const MOST: usize = 100_000;

fn place(at: usize) -> u32 {
	u32::try_from(at).unwrap_or(u32::MAX)
}

pub(super) fn assemble(sets: &[Rows]) -> Diagram {
	let mut out = Diagram {
		truncated: sets.iter().any(|s| s.rows.len() > MOST),
		..Diagram::default()
	};
	let [tables, columns, keys, pairs, ..] = sets else {
		return out;
	};
	let mut table_at: HashMap<i64, usize> = HashMap::new();
	for row in &tables.rows {
		table_at.insert(int(tables, row, "object_id"), out.tables.len());
		out.tables.push(DiagramTable {
			schema: text(tables, row, "schema"),
			name: text(tables, row, "name"),
			columns: Vec::new(),
		});
	}
	let mut column_at: HashMap<(i64, i64), u32> = HashMap::new();
	for row in &columns.rows {
		let id = int(columns, row, "object_id");
		let Some(table) = table_at.get(&id).and_then(|at| out.tables.get_mut(*at)) else {
			continue;
		};
		column_at.insert((id, int(columns, row, "column_id")), place(table.columns.len()));
		table.columns.push(DiagramColumn {
			name: text(columns, row, "name"),
			type_name: text(columns, row, "type_name"),
			nullable: flag(columns, row, "is_nullable"),
			primary: flag(columns, row, "is_primary"),
		});
	}
	// Each key with the ids of its tables, until its columns are known.
	let mut key_at: HashMap<i64, (usize, i64, i64)> = HashMap::new();
	for row in &keys.rows {
		let (from_id, to_id) = (int(keys, row, "from_id"), int(keys, row, "to_id"));
		let (Some(from), Some(to)) = (table_at.get(&from_id), table_at.get(&to_id)) else {
			continue;
		};
		key_at.insert(int(keys, row, "key_id"), (out.relations.len(), from_id, to_id));
		out.relations.push(Relation {
			name: text(keys, row, "name"),
			from: place(*from),
			to: place(*to),
			columns: Vec::new(),
			one: flag(keys, row, "is_one"),
			disabled: flag(keys, row, "is_disabled"),
			on_delete: text(keys, row, "on_delete"),
		});
	}
	for row in &pairs.rows {
		let Some((at, from, to)) = key_at.get(&int(pairs, row, "key_id")) else {
			continue;
		};
		let ends = (
			column_at.get(&(*from, int(pairs, row, "from_column"))),
			column_at.get(&(*to, int(pairs, row, "to_column"))),
		);
		if let (Some(from), Some(to)) = ends {
			out.relations[*at].columns.push((*from, *to));
		}
	}
	out
}
