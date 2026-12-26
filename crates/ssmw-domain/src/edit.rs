//! Edit Top N Rows: a table's first rows to change in place, and the changes to apply.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools, reason = "independent sys.columns flags")]
pub struct EditColumn {
	pub name: String,
	/// The system type (`nvarchar` also for an alias type over it), lower case; empty for CLR types.
	pub base_type: String,
	/// As declared (an alias type keeps its name).
	pub type_name: String,
	pub max_length: i32,
	pub precision: i32,
	pub scale: i32,
	pub nullable: bool,
	pub identity: bool,
	pub computed: bool,
	/// GENERATED ALWAYS (temporal period, ledger) columns.
	pub generated_always: bool,
	/// Position in the key that addresses rows (1-based; 0 when not in it).
	pub key_ordinal: i32,
	/// For character columns: their collation (non-Unicode literals must be compared in it).
	pub collation: Option<String>,
	pub sparse: bool,
	/// The XML column set over sparse columns (writing it resets the sparse columns it doesn't name).
	pub column_set: bool,
	/// Dynamic data masking: the values read may be masked, so they can't prove a row is unchanged.
	pub masked: bool,
	/// Always Encrypted: what comes back is ciphertext.
	pub encrypted: bool,
	/// `(max)`, LOB or xml: read only up to 64 KB.
	pub large: bool,
}

/// How a column's values are written as T-SQL literals; `None`: not editable here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiteralKind {
	Integer,
	Decimal,
	Float,
	Bit,
	/// char, varchar, text: written `N'…'` (the column converts it with its own code page) and compared in the
	/// column's collation.
	Ansi,
	/// `N'…'` (nchar, nvarchar, ntext, xml, date / time types other than datetime).
	Unicode,
	/// datetime and smalldatetime, through datetime2 (reads ISO forms with a space or a `T` in any language).
	DateTime,
	Guid,
	/// `0x…` (binary types; rowversion only to compare).
	Binary,
}

impl EditColumn {
	pub fn literal_kind(&self) -> Option<LiteralKind> {
		Some(match self.base_type.as_str() {
			"tinyint" | "smallint" | "int" | "bigint" => LiteralKind::Integer,
			"decimal" | "numeric" | "money" | "smallmoney" => LiteralKind::Decimal,
			"float" | "real" => LiteralKind::Float,
			"bit" => LiteralKind::Bit,
			"char" | "varchar" | "text" => LiteralKind::Ansi,
			"nchar" | "nvarchar" | "ntext" | "sysname" | "xml" | "date" | "time" | "datetime2" | "datetimeoffset" => {
				LiteralKind::Unicode
			}
			"datetime" | "smalldatetime" => LiteralKind::DateTime,
			"uniqueidentifier" => LiteralKind::Guid,
			"binary" | "varbinary" | "image" | "timestamp" => LiteralKind::Binary,
			_ => return None,
		})
	}

	/// `rowversion` (`timestamp`): changes whenever the row does, so comparing it proves nothing else changed.
	pub fn is_rowversion(&self) -> bool {
		self.base_type == "timestamp"
	}

	/// Can be given a value (UPDATE / INSERT): not identity, computed, GENERATED ALWAYS, rowversion, a graph
	/// pseudo-column, the sparse column set, encrypted, or a type without a literal form here (`sql_variant`, CLR).
	pub fn editable(&self) -> bool {
		!self.identity
			&& !self.computed
			&& !self.generated_always
			&& !self.is_rowversion()
			&& !self.column_set
			&& !self.encrypted
			&& !self.name.starts_with('$')
			&& self.literal_kind().is_some()
	}

	/// Its value as read can be compared to tell whether someone else changed the row since (optimistic
	/// concurrency): not approximate, LOB, xml, masked, encrypted or the column set.
	pub fn comparable(&self) -> bool {
		!matches!(self.literal_kind(), None | Some(LiteralKind::Float))
			&& !matches!(self.base_type.as_str(), "text" | "ntext" | "image" | "xml")
			&& !self.large
			&& !self.masked
			&& !self.encrypted
			&& !self.column_set
	}

	pub const fn in_key(&self) -> bool {
		self.key_ordinal > 0
	}
}

/// The rows as text (`None`: NULL), and how they can be addressed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditTable {
	/// The key that addresses rows (`None`: view only).
	pub key: Option<String>,
	/// DML runs WITH (SNAPSHOT) inside the script's transaction.
	pub memory_optimized: bool,
	/// Why the table can only be viewed here (`FileTable`, history table, ledger table).
	pub read_only: Option<String>,
	pub columns: Vec<EditColumn>,
	pub rows: Vec<Vec<Option<String>>>,
	/// Cells (row, column) over 64 KB: read as NULL, not editable, never compared.
	pub truncated: Vec<(usize, usize)>,
	/// Without a rowversion, an UPDATE compares every comparable original value, not only the changed ones: rows
	/// changed from a query result may come from a join of the table with itself or a derived table, where the key
	/// and the changed value alone could find another row.
	pub compare_all: bool,
}

impl EditTable {
	/// Rows can be changed: a key whose columns all have a literal form, and nothing that makes the table read-only.
	pub fn addressable(&self) -> bool {
		self.key.is_some()
			&& self.read_only.is_none()
			&& self
				.columns
				.iter()
				.filter(|c| c.in_key())
				// A masked or encrypted key reads as something else: it would address another row.
				.all(|c| c.literal_kind().is_some() && !c.masked && !c.encrypted)
	}
}

/// One change. Rows are identified by their values as read (`original`): the key, plus the compared values that prove
/// nobody changed the row since. `opaque`: columns of this row not to compare (truncated cells).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowEdit {
	/// New values by column index.
	Update {
		original: Vec<Option<String>>,
		changes: Vec<(usize, Option<String>)>,
		opaque: Vec<usize>,
	},
	/// Values the user gave (NULL included); other columns take their default.
	Insert { values: Vec<(usize, Option<String>)> },
	Delete {
		original: Vec<Option<String>>,
		opaque: Vec<usize>,
	},
}

/// Where the rows of a query's result come from, when it is one table (SQL Server's description of the statement in
/// browse mode): its cells can then be changed in place, like Edit Top N Rows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultSource {
	pub database: String,
	pub schema: String,
	pub table: String,
	/// The table as Edit Top N Rows sees it, without rows.
	pub info: EditTable,
	/// For each column of the result: the table column it shows (`None`: an expression, or another table's).
	pub columns: Vec<Option<String>>,
	/// The described result's column names and types, to check it is the result that arrived: a batch's first
	/// result at run time isn't always the first it can produce (a statement that failed, a code path).
	pub shape: Vec<(String, String)>,
}

/// Why a result can't be changed in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotEditable {
	/// The table has no key that addresses rows, or is read-only here.
	NoKey,
	ReadOnly(String),
	/// Key columns the result leaves out.
	KeyMissing(Vec<String>),
}

/// A result mapped onto its table: what a change of its cells becomes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultEdit {
	/// The table reduced to the columns the result shows (in table order): a rowversion it leaves out can't be compared,
	/// so the changed values are.
	pub table: EditTable,
	/// For each result column: its column in `table` (the first result column showing a table column only).
	pub at: Vec<Option<usize>>,
}

impl ResultSource {
	pub fn editing(&self) -> Result<ResultEdit, NotEditable> {
		if let Some(why) = &self.info.read_only {
			return Err(NotEditable::ReadOnly(why.clone()));
		}
		if !self.info.addressable() {
			return Err(NotEditable::NoKey);
		}
		let shown = |name: &str| self.columns.iter().any(|c| c.as_deref() == Some(name));
		let missing: Vec<String> = self
			.info
			.columns
			.iter()
			.filter(|c| c.in_key() && !shown(&c.name))
			.map(|c| c.name.clone())
			.collect();
		if !missing.is_empty() {
			return Err(NotEditable::KeyMissing(missing));
		}
		let columns: Vec<EditColumn> = self.info.columns.iter().filter(|c| shown(&c.name)).cloned().collect();
		let mut taken = vec![false; columns.len()];
		let at = self
			.columns
			.iter()
			.map(|name| {
				let i = columns.iter().position(|c| Some(c.name.as_str()) == name.as_deref())?;
				(!std::mem::replace(&mut taken[i], true)).then_some(i)
			})
			.collect();
		Ok(ResultEdit {
			table: EditTable {
				columns,
				rows: Vec::new(),
				truncated: Vec::new(),
				compare_all: true,
				..self.info.clone()
			},
			at,
		})
	}
}

impl ResultEdit {
	/// The column behind result column `column`, when a value can be typed into it here (not identity, computed,
	/// rowversion…, nor a large value: those are edited with a script).
	pub fn column(&self, column: usize) -> Option<&EditColumn> {
		let c = self.table.columns.get((*self.at.get(column)?)?)?;
		// A value that can't be compared (float, masked) can't prove the row is the one read, unless the rowversion does.
		let proven = c.comparable() || self.table.columns.iter().any(EditColumn::is_rowversion);
		(c.editable() && !c.large && proven).then_some(c)
	}

	/// One row's changes as an UPDATE: `row` is the result row as edit text (`None`: NULL), `changes` the new values by
	/// result column.
	pub fn update(&self, row: &[Option<String>], changes: &[(usize, Option<String>)]) -> RowEdit {
		let mut original = vec![None; self.table.columns.len()];
		for (r, at) in self.at.iter().enumerate() {
			if let Some(i) = at {
				original[*i] = row.get(r).cloned().flatten();
			}
		}
		RowEdit::Update {
			original,
			changes: changes
				.iter()
				.filter_map(|(r, v)| Some(((*self.at.get(*r)?)?, v.clone())))
				.collect(),
			opaque: Vec::new(),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn column(name: &str, key: i32) -> EditColumn {
		EditColumn {
			name: name.into(),
			base_type: "int".into(),
			type_name: "int".into(),
			key_ordinal: key,
			..EditColumn::default()
		}
	}

	fn source(shown: &[Option<&str>]) -> ResultSource {
		ResultSource {
			database: "shop".into(),
			schema: "dbo".into(),
			table: "Orders".into(),
			info: EditTable {
				key: Some("PK_Orders".into()),
				columns: vec![
					column("Id", 1),
					column("Qty", 0),
					EditColumn {
						base_type: "timestamp".into(),
						..column("Version", 0)
					},
					EditColumn {
						identity: true,
						..column("Seq", 0)
					},
				],
				..EditTable::default()
			},
			columns: shown.iter().map(|c| c.map(str::to_owned)).collect(),
			shape: Vec::new(),
		}
	}

	#[test]
	fn a_result_with_its_key_maps_onto_the_table() {
		let edit = source(&[Some("Qty"), None, Some("Id"), Some("Qty"), Some("Seq")])
			.editing()
			.expect("editable");
		let names: Vec<&str> = edit.table.columns.iter().map(|c| c.name.as_str()).collect();
		// The rowversion the result leaves out isn't compared: the changed values are.
		assert_eq!(names, ["Id", "Qty", "Seq"]);
		assert_eq!(edit.at, [Some(1), None, Some(0), None, Some(2)]);
		assert!(edit.column(0).is_some());
		assert!(edit.column(1).is_none(), "an expression");
		assert!(edit.column(3).is_none(), "the same column a second time");
		assert!(edit.column(4).is_none(), "identity");
		let row = [
			Some("2".to_owned()),
			Some("x".to_owned()),
			Some("7".to_owned()),
			Some("2".to_owned()),
			None,
		];
		assert_eq!(
			edit.update(&row, &[(0, Some("5".into()))]),
			RowEdit::Update {
				original: vec![Some("7".into()), Some("2".into()), None],
				changes: vec![(1, Some("5".into()))],
				opaque: Vec::new(),
			}
		);
	}

	#[test]
	fn a_result_without_the_key_or_a_key_is_view_only() {
		assert_eq!(
			source(&[Some("Qty")]).editing(),
			Err(NotEditable::KeyMissing(vec!["Id".into()]))
		);
		let mut keyless = source(&[Some("Id")]);
		keyless.info.key = None;
		assert_eq!(keyless.editing(), Err(NotEditable::NoKey));
		let mut history = source(&[Some("Id")]);
		history.info.read_only = Some("a ledger table".into());
		assert_eq!(history.editing(), Err(NotEditable::ReadOnly("a ledger table".into())));
	}
}
