//! A database's tables with their columns and what connects them: what a diagram shows.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagramColumn {
	pub name: String,
	/// `nvarchar(200)`.
	pub type_name: String,
	pub nullable: bool,
	/// Part of the primary key.
	pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagramTable {
	pub schema: String,
	pub name: String,
	pub columns: Vec<DiagramColumn>,
}

impl DiagramTable {
	pub fn label(&self) -> String {
		format!("{}.{}", self.schema, self.name)
	}
}

/// A foreign key. Tables and columns are their places in the lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
	pub name: String,
	pub from: u32,
	pub to: u32,
	/// A column of `from` and the one of `to` it points at.
	pub columns: Vec<(u32, u32)>,
	/// A row of `to` has at most one of `from`: the key's columns are unique there.
	pub one: bool,
	pub disabled: bool,
	/// `NO_ACTION`, `CASCADE`, `SET_NULL`, `SET_DEFAULT`.
	pub on_delete: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagram {
	pub tables: Vec<DiagramTable>,
	pub relations: Vec<Relation>,
	/// There are more tables or columns than were read.
	pub truncated: bool,
}

impl Diagram {
	/// A row of `from` can be without one of `to`: a column of the key may be NULL.
	pub fn is_optional(&self, relation: &Relation) -> bool {
		let Some(from) = self.tables.get(relation.from as usize) else {
			return false;
		};
		let mut columns = relation
			.columns
			.iter()
			.filter_map(|(c, _)| from.columns.get(*c as usize));
		columns.any(|c| c.nullable)
	}

	/// The tables beside `table`: those it points at and those that point at it.
	pub fn neighbours(&self, table: usize) -> impl Iterator<Item = usize> {
		self.relations.iter().filter_map(move |r| {
			let (from, to) = (r.from as usize, r.to as usize);
			if from == table {
				Some(to)
			} else {
				(to == table).then_some(from)
			}
		})
	}

	/// The `most` tables with the most keys to and from others.
	pub fn most_connected(&self, most: usize) -> Vec<usize> {
		let mut keys = vec![0_usize; self.tables.len()];
		for r in &self.relations {
			for end in [r.from, r.to] {
				if let Some(n) = keys.get_mut(end as usize) {
					*n += 1;
				}
			}
		}
		let mut order: Vec<usize> = (0..self.tables.len()).collect();
		order.sort_by_key(|i| std::cmp::Reverse(keys[*i]));
		order.truncate(most);
		order.sort_unstable();
		order
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn relation(from: u32, to: u32) -> Relation {
		Relation {
			name: format!("FK_{from}_{to}"),
			from,
			to,
			columns: vec![(0, 0)],
			one: false,
			disabled: false,
			on_delete: "NO_ACTION".into(),
		}
	}

	#[test]
	fn neighbours_and_the_most_connected() {
		let table = |name: &str, nullable| DiagramTable {
			schema: "dbo".into(),
			name: name.into(),
			columns: vec![DiagramColumn {
				name: "Id".into(),
				type_name: "int".into(),
				nullable,
				primary: !nullable,
			}],
		};
		let d = Diagram {
			tables: vec![
				table("Alone", false),
				table("Order", true),
				table("Customer", false),
				table("Line", false),
			],
			relations: vec![relation(1, 2), relation(3, 1)],
			truncated: false,
		};
		assert_eq!(d.neighbours(1).collect::<Vec<_>>(), [2, 3]);
		assert_eq!(d.most_connected(3), [1, 2, 3]);
		assert_eq!(d.most_connected(1), [1]);
		assert!(d.is_optional(&d.relations[0]));
		assert!(!d.is_optional(&d.relations[1]));
	}
}
