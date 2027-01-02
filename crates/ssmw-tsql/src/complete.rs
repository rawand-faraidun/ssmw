//! Context-aware completion over a database's metadata: what fits at the cursor (tables after `FROM`, procedures
//! after `EXEC`, columns of the statement's tables and aliases elsewhere, keywords and built-in functions).

use std::borrow::Cow;

use ssmw_domain::metadata::{DatabaseMetadata, DbColumn, DbObject, DbParameter, ObjectType};

use crate::lexer::{Token, TokenKind, tokenize};
use crate::quote::quote_ident;

/// What a suggestion is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
	Keyword,
	Function,
	Schema,
	Table,
	View,
	Procedure,
	ScalarFunction,
	TableFunction,
	Synonym,
	Column,
	/// A procedure's `@parameter`.
	Parameter,
	Database,
}

impl From<ObjectType> for ItemKind {
	fn from(t: ObjectType) -> Self {
		match t {
			ObjectType::Table => Self::Table,
			ObjectType::View => Self::View,
			ObjectType::Procedure => Self::Procedure,
			ObjectType::ScalarFunction => Self::ScalarFunction,
			ObjectType::TableFunction => Self::TableFunction,
			ObjectType::Synonym => Self::Synonym,
		}
	}
}

/// One suggestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
	/// What the list shows.
	pub label: String,
	/// What is inserted (brackets added when the name needs them).
	pub insert: String,
	pub kind: ItemKind,
	/// e.g. `nvarchar(200), not null` or `sales`.
	pub detail: String,
}

/// Suggestions replacing the text from `from` (byte offset) to the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Completion {
	pub from: usize,
	pub items: Vec<Item>,
	/// There were more than [`MAX_ITEMS`]: ask again when more is typed, instead of narrowing these down.
	pub more: bool,
	/// A database the statement names (`Db.` / `Db.schema.`) whose metadata the caller didn't pass: load it and ask
	/// again.
	pub missing: Option<String>,
}

/// Most suggestions returned.
pub const MAX_ITEMS: usize = 500;

const KEYWORDS: &[&str] = &[
	"ADD",
	"ALL",
	"ALTER",
	"AND",
	"ANY",
	"AS",
	"ASC",
	"BEGIN",
	"BETWEEN",
	"BREAK",
	"BY",
	"CASE",
	"CATCH",
	"CHECK",
	"CLOSE",
	"COLUMN",
	"COMMIT",
	"CONSTRAINT",
	"CONTINUE",
	"CREATE",
	"CROSS",
	"CURSOR",
	"DATABASE",
	"DEALLOCATE",
	"DECLARE",
	"DEFAULT",
	"DELETE",
	"DESC",
	"DISTINCT",
	"DROP",
	"ELSE",
	"END",
	"EXCEPT",
	"EXEC",
	"EXECUTE",
	"EXISTS",
	"FETCH",
	"FOR",
	"FOREIGN",
	"FROM",
	"FULL",
	"FUNCTION",
	"GO",
	"GOTO",
	"GRANT",
	"GROUP",
	"HAVING",
	"IDENTITY",
	"IF",
	"IN",
	"INDEX",
	"INNER",
	"INSERT",
	"INTERSECT",
	"INTO",
	"IS",
	"JOIN",
	"KEY",
	"LEFT",
	"LIKE",
	"MERGE",
	"NOCOUNT",
	"NOT",
	"NULL",
	"OF",
	"OFF",
	"OFFSET",
	"ON",
	"OPEN",
	"OPTION",
	"OR",
	"ORDER",
	"OUTER",
	"OUTPUT",
	"OVER",
	"PARTITION",
	"PRIMARY",
	"PRINT",
	"PROCEDURE",
	"RAISERROR",
	"REFERENCES",
	"RETURN",
	"RETURNS",
	"REVOKE",
	"RIGHT",
	"ROLLBACK",
	"ROWS",
	"SCHEMA",
	"SELECT",
	"SET",
	"TABLE",
	"THEN",
	"THROW",
	"TOP",
	"TRAN",
	"TRANSACTION",
	"TRIGGER",
	"TRUNCATE",
	"TRY",
	"UNION",
	"UNIQUE",
	"UPDATE",
	"USE",
	"VALUES",
	"VIEW",
	"WHEN",
	"WHERE",
	"WHILE",
	"WITH",
];

/// Built-in functions with their signatures.
const FUNCTIONS: &[(&str, &str)] = &[
	("ABS", "ABS(numeric)"),
	("AVG", "AVG([DISTINCT] expression)"),
	("CAST", "CAST(expression AS data_type)"),
	("CEILING", "CEILING(numeric)"),
	("CHARINDEX", "CHARINDEX(find, search [, start])"),
	("COALESCE", "COALESCE(value, …)"),
	("CONCAT", "CONCAT(value, value, …)"),
	("CONVERT", "CONVERT(data_type, expression [, style])"),
	("COUNT", "COUNT({* | [DISTINCT] expression})"),
	("COUNT_BIG", "COUNT_BIG({* | [DISTINCT] expression})"),
	("DATEADD", "DATEADD(part, number, date)"),
	("DATEDIFF", "DATEDIFF(part, start, end)"),
	("DATEFROMPARTS", "DATEFROMPARTS(year, month, day)"),
	("DATENAME", "DATENAME(part, date)"),
	("DATEPART", "DATEPART(part, date)"),
	("DB_ID", "DB_ID(['name'])"),
	("DB_NAME", "DB_NAME([id])"),
	("DENSE_RANK", "DENSE_RANK() OVER (…)"),
	("EOMONTH", "EOMONTH(date [, months])"),
	("FLOOR", "FLOOR(numeric)"),
	("FORMAT", "FORMAT(value, format [, culture])"),
	("GETDATE", "GETDATE()"),
	("GETUTCDATE", "GETUTCDATE()"),
	("IIF", "IIF(condition, true_value, false_value)"),
	("ISNULL", "ISNULL(expression, replacement)"),
	("ISJSON", "ISJSON(expression)"),
	("JSON_QUERY", "JSON_QUERY(expression [, path])"),
	("JSON_VALUE", "JSON_VALUE(expression, path)"),
	("LAG", "LAG(expression [, offset [, default]]) OVER (…)"),
	("LEAD", "LEAD(expression [, offset [, default]]) OVER (…)"),
	("LEFT", "LEFT(string, count)"),
	("LEN", "LEN(string)"),
	("LOWER", "LOWER(string)"),
	("LTRIM", "LTRIM(string)"),
	("MAX", "MAX(expression)"),
	("MIN", "MIN(expression)"),
	("NEWID", "NEWID()"),
	("NULLIF", "NULLIF(a, b)"),
	("OBJECT_ID", "OBJECT_ID('name' [, 'type'])"),
	("OBJECT_NAME", "OBJECT_NAME(id [, database_id])"),
	("RANK", "RANK() OVER (…)"),
	("REPLACE", "REPLACE(string, find, replacement)"),
	("REPLICATE", "REPLICATE(string, count)"),
	("RIGHT", "RIGHT(string, count)"),
	("ROUND", "ROUND(numeric, length [, function])"),
	("ROW_NUMBER", "ROW_NUMBER() OVER (…)"),
	("RTRIM", "RTRIM(string)"),
	("SCHEMA_NAME", "SCHEMA_NAME([id])"),
	("SCOPE_IDENTITY", "SCOPE_IDENTITY()"),
	("STRING_AGG", "STRING_AGG(expression, separator)"),
	("STRING_SPLIT", "STRING_SPLIT(string, separator)"),
	("STUFF", "STUFF(string, start, length, replacement)"),
	("SUBSTRING", "SUBSTRING(string, start, length)"),
	("SUM", "SUM([DISTINCT] expression)"),
	("SYSDATETIME", "SYSDATETIME()"),
	("SYSDATETIMEOFFSET", "SYSDATETIMEOFFSET()"),
	("TRIM", "TRIM([characters FROM] string)"),
	("TRY_CAST", "TRY_CAST(expression AS data_type)"),
	("TRY_CONVERT", "TRY_CONVERT(data_type, expression [, style])"),
	("UPPER", "UPPER(string)"),
];

/// Keywords that start a clause; the nearest one before the cursor decides what is suggested.
const CLAUSES: &[&str] = &[
	"SELECT", "FROM", "JOIN", "WHERE", "ON", "GROUP", "ORDER", "BY", "HAVING", "SET", "INTO", "UPDATE", "DELETE",
	"INSERT", "EXEC", "EXECUTE", "VALUES", "TABLE", "AND", "OR", "WHEN", "THEN", "ELSE", "CASE", "TOP", "APPLY", "USE",
];

/// Words after which a row source (table, view, …) is expected.
const ROW_SOURCE: &[&str] = &["FROM", "JOIN", "INTO", "UPDATE", "TABLE", "APPLY"];

pub(crate) fn is_keyword(word: &str) -> bool {
	KEYWORDS.iter().any(|k| k.eq_ignore_ascii_case(word)) || CLAUSES.iter().any(|k| k.eq_ignore_ascii_case(word))
}

pub(crate) fn is_builtin_function(word: &str) -> bool {
	FUNCTIONS.iter().any(|(name, _)| name.eq_ignore_ascii_case(word))
}

/// The name a token stands for: words as is, `[x]` / `"x"` unquoted.
fn name_of(token: &Token, src: &str) -> Option<String> {
	let text = token.text(src);
	match token.kind {
		TokenKind::Word | TokenKind::TempName => Some(text.to_owned()),
		TokenKind::QuotedIdent { terminated: true } => {
			let inner = &text[1..text.len() - 1];
			Some(if text.starts_with('[') {
				inner.replace("]]", "]")
			} else {
				inner.replace("\"\"", "\"")
			})
		}
		_ => None,
	}
}

/// Inserts a name, bracketed when it isn't a plain identifier (or is a keyword).
fn insertion(name: &str) -> String {
	let plain = name
		.chars()
		.next()
		.is_some_and(|c| c.is_alphabetic() || c == '_' || c == '#')
		&& name
			.chars()
			.all(|c| c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$'))
		&& !is_keyword(name);
	if plain {
		name.to_owned()
	} else {
		quote_ident(name).unwrap_or_else(|_| name.to_owned())
	}
}

/// The metadata completion works from: the window's database, and the other databases the caller has loaded.
struct Ctx<'m> {
	meta: &'m DatabaseMetadata,
	others: &'m [&'m DatabaseMetadata],
	/// Set when a database the statement names isn't among `others`.
	missing: std::cell::RefCell<Option<String>>,
}

impl<'m> Ctx<'m> {
	const fn new(meta: &'m DatabaseMetadata, others: &'m [&'m DatabaseMetadata]) -> Self {
		Self {
			meta,
			others,
			missing: std::cell::RefCell::new(None),
		}
	}

	/// Whether `name` is a database of the server (as far as the login can open it).
	fn is_database(&self, name: &str) -> bool {
		name.eq_ignore_ascii_case(&self.meta.database) || self.meta.databases.iter().any(|d| d.eq_ignore_ascii_case(name))
	}

	/// The metadata of database `name`; notes it as missing when it is a database that wasn't loaded.
	fn database(&self, name: &str) -> Option<&'m DatabaseMetadata> {
		// The name as the server spells it: the exact one first (on a case-sensitive server `Shop` and `shop` can both
		// exist), else the one that differs only in case.
		let known = std::iter::once(&self.meta.database).chain(&self.meta.databases);
		let spelled = known
			.clone()
			.find(|d| *d == name)
			.or_else(|| known.clone().find(|d| d.eq_ignore_ascii_case(name)))?;
		if *spelled == self.meta.database {
			return Some(self.meta);
		}
		let found = self.others.iter().copied().find(|m| m.database == *spelled);
		if found.is_none() {
			*self.missing.borrow_mut() = Some(spelled.clone());
		}
		found
	}
}

/// `a.b.c`, `a..c`, `[a].b` from token `i`: the parts (empty for a left-out schema) and the index after them.
fn dotted(sig: &[&Token], src: &str, mut i: usize) -> (Vec<String>, usize) {
	let mut parts = Vec::new();
	while let Some(name) = sig.get(i).and_then(|t| name_of(t, src)) {
		parts.push(name);
		i += 1;
		if sig.get(i).is_none_or(|t| t.text(src) != ".") {
			break;
		}
		i += 1;
		// `db..object`: the default schema.
		while parts.len() < 3 && sig.get(i).is_some_and(|t| t.text(src) == ".") {
			parts.push(String::new());
			i += 1;
		}
	}
	(parts, i)
}

/// The object a `[db.][schema.]name` reference stands for.
fn resolve<'m>(ctx: &Ctx<'m>, parts: &[String]) -> Option<&'m DbObject> {
	fn schema(s: &str) -> Option<&str> {
		Some(s).filter(|s| !s.is_empty())
	}
	match parts {
		[name] => find_object(ctx.meta, None, name),
		[s, name] => find_object(ctx.meta, schema(s), name),
		[db, s, name] => find_object(ctx.database(db)?, schema(s), name),
		// Four parts: a linked server's.
		_ => None,
	}
}

/// A row source of the statement — a table or view, or a CTE or derived table with the columns its query names — and
/// the alias it goes by.
struct Source<'m> {
	object: Cow<'m, DbObject>,
	alias: Option<String>,
}

fn find_object<'m>(meta: &'m DatabaseMetadata, schema: Option<&str>, name: &str) -> Option<&'m DbObject> {
	let matches = |o: &&DbObject| o.name.eq_ignore_ascii_case(name);
	match schema {
		Some(schema) => meta
			.objects
			.iter()
			.filter(matches)
			.find(|o| o.schema.eq_ignore_ascii_case(schema)),
		// Unqualified: the default schema first, like SQL Server resolves it for most logins.
		None => meta
			.objects
			.iter()
			.filter(matches)
			.find(|o| o.schema.eq_ignore_ascii_case("dbo"))
			.or_else(|| meta.objects.iter().find(matches)),
	}
}

/// How deep CTEs and derived tables inside each other are followed.
const MAX_NESTING: usize = 8;

/// The index of the `)` closing the `(` at `open`.
fn closing(sig: &[&Token], src: &str, open: usize) -> Option<usize> {
	let mut depth = 0_usize;
	for (i, t) in sig.iter().enumerate().skip(open) {
		match t.text(src) {
			"(" => depth += 1,
			")" => {
				depth = depth.checked_sub(1)?;
				if depth == 0 {
					return Some(i);
				}
			}
			_ => {}
		}
	}
	None
}

/// A word, upper-cased.
fn upper(t: &Token, src: &str) -> Option<String> {
	(t.kind == TokenKind::Word).then(|| t.text(src).to_ascii_uppercase())
}

/// `(a, b, c)` at `open`: the names, and the index after `)`.
fn name_list(sig: &[&Token], src: &str, open: usize) -> Option<(Vec<String>, usize)> {
	let close = closing(sig, src, open)?;
	let names = sig[open + 1..close].iter().filter_map(|t| name_of(t, src)).collect();
	Some((names, close + 1))
}

/// A CTE or derived table as an object: its name and columns (types where a column is passed through as is).
fn derived(name: &str, columns: Vec<DbColumn>) -> DbObject {
	DbObject {
		schema: String::new(),
		name: name.to_owned(),
		kind: ObjectType::Table,
		columns,
		parameters: Vec::new(),
	}
}

fn untyped(name: String) -> DbColumn {
	DbColumn {
		name,
		type_name: String::new(),
		nullable: true,
	}
}

/// The items of a `SELECT` list starting at `i` (past `SELECT`), split at top-level commas, up to the clause after it.
fn select_items<'t, 'a>(query: &'a [&'t Token], src: &str, mut i: usize) -> Vec<&'a [&'t Token]> {
	// DISTINCT / ALL / TOP (n) | TOP n [PERCENT] [WITH TIES]
	loop {
		match query.get(i).and_then(|t| upper(t, src)).as_deref() {
			Some("DISTINCT" | "ALL" | "PERCENT") => i += 1,
			Some("WITH") if query.get(i + 1).and_then(|t| upper(t, src)).as_deref() == Some("TIES") => i += 2,
			Some("TOP") => {
				i += 1;
				if query.get(i).is_some_and(|t| t.text(src) == "(") {
					i = closing(query, src, i).map_or(query.len(), |c| c + 1);
				} else {
					i += 1;
				}
			}
			_ => break,
		}
	}
	// The list's items, split at top-level commas, up to the clause after it.
	let mut items: Vec<&[&Token]> = Vec::new();
	let mut level = 0_usize;
	let mut from = i;
	let mut end = query.len();
	for (k, t) in query.iter().enumerate().skip(i) {
		match t.text(src) {
			"(" => level += 1,
			")" => level = level.saturating_sub(1),
			"," if level == 0 => {
				items.push(&query[from..k]);
				from = k + 1;
			}
			";" => {
				end = k;
				break;
			}
			_ if level == 0
				&& upper(t, src).is_some_and(|w| {
					matches!(
						w.as_str(),
						"FROM"
							| "INTO"
							| "WHERE"
							| "GROUP"
							| "HAVING"
							| "ORDER"
							| "UNION"
							| "EXCEPT"
							| "INTERSECT"
							| "OPTION"
							| "FOR"
					)
				}) =>
			{
				end = k;
				break;
			}
			_ => {}
		}
	}
	if from < end {
		items.push(&query[from..end]);
	}
	items
}

/// The columns a query's (first) `SELECT` list names: aliases (`x AS a`, `x a`, `a = x`), column references, and `*` /
/// `t.*` expanded from the query's own row sources. Expressions without a name are left out.
fn select_columns(query: &[&Token], src: &str, ctx: &Ctx<'_>, ctes: &[DbObject], depth: usize) -> Vec<DbColumn> {
	// The first SELECT at the query's own level.
	let mut level = 0_usize;
	let mut select = None;
	for (i, t) in query.iter().enumerate() {
		match t.text(src) {
			"(" => level += 1,
			")" => level = level.saturating_sub(1),
			_ if level == 0 && upper(t, src).as_deref() == Some("SELECT") => {
				select = Some(i);
				break;
			}
			_ => {}
		}
	}
	let Some(select) = select else {
		return Vec::new();
	};
	let inner = sources_in(query, src, ctx, ctes, depth + 1);
	let items = select_items(query, src, select + 1);
	let find_column = |owner: Option<&str>, name: &str| {
		inner
			.iter()
			.filter(|s| owner.is_none_or(|o| s.alias.as_deref().unwrap_or(&s.object.name).eq_ignore_ascii_case(o)))
			.find_map(|s| s.object.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name)))
	};
	let mut columns: Vec<DbColumn> = Vec::new();
	for item in items {
		let text = |k: usize| item.get(k).map_or("", |t| t.text(src));
		let name_at = |k: usize| item.get(k).and_then(|t| name_of(t, src));
		match item.len() {
			0 => {}
			// `*`
			1 if text(0) == "*" => columns.extend(inner.iter().flat_map(|s| s.object.columns.iter().cloned())),
			// `t.*`
			3 if text(1) == "." && text(2) == "*" => {
				let owner = name_at(0).unwrap_or_default();
				columns.extend(
					inner
						.iter()
						.filter(|s| {
							s.alias
								.as_deref()
								.unwrap_or(&s.object.name)
								.eq_ignore_ascii_case(&owner)
						})
						.flat_map(|s| s.object.columns.iter().cloned()),
				);
			}
			// `name = expression`
			n if n > 2 && text(1) == "=" && item[0].kind != TokenKind::Variable => {
				columns.extend(name_at(0).map(untyped));
			}
			n => {
				let last = item[n - 1];
				let before = n.checked_sub(2).map(text);
				let is_name = matches!(last.kind, TokenKind::Word | TokenKind::QuotedIdent { terminated: true })
					&& !(last.kind == TokenKind::Word && is_keyword(last.text(src)));
				if !is_name {
					continue;
				}
				let name = name_of(last, src).unwrap_or_default();
				// `col`, `t.col`: the column itself, typed.
				let reference = match (n, before) {
					(1, _) => Some(None),
					(3, Some(".")) => Some(name_at(0)),
					_ => None,
				};
				if let Some(owner) = reference {
					columns.push(
						find_column(owner.as_deref(), &name)
							.cloned()
							.unwrap_or_else(|| untyped(name)),
					);
				} else if before != Some(".") {
					// `expression AS name`, `expression name`
					columns.push(untyped(name));
				}
			}
		}
	}
	columns
}

/// `WITH name [(columns)] AS (query), …` at the start of a statement: its CTEs, each knowing the ones before it.
fn ctes(sig: &[&Token], src: &str, ctx: &Ctx<'_>, depth: usize) -> Vec<DbObject> {
	let mut out: Vec<DbObject> = Vec::new();
	if depth > MAX_NESTING {
		return out;
	}
	let Some(mut i) = sig.iter().position(|t| upper(t, src).as_deref() == Some("WITH")) else {
		return out;
	};
	i += 1;
	while let Some(name) = sig.get(i).and_then(|t| name_of(t, src)) {
		i += 1;
		let mut listed = None;
		if sig.get(i).is_some_and(|t| t.text(src) == "(") {
			let Some((names, next)) = name_list(sig, src, i) else {
				break;
			};
			listed = Some(names);
			i = next;
		}
		if sig.get(i).and_then(|t| upper(t, src)).as_deref() != Some("AS")
			|| sig.get(i + 1).is_none_or(|t| t.text(src) != "(")
		{
			break;
		}
		let open = i + 1;
		// An unfinished body (being typed): up to the end.
		let close = closing(sig, src, open).unwrap_or(sig.len());
		let body = &sig[open + 1..close];
		let columns = match listed {
			Some(names) => names.into_iter().map(untyped).collect(),
			None => select_columns(body, src, ctx, &out, depth + 1),
		};
		out.push(derived(&name, columns));
		i = close + 1;
		if sig.get(i).is_none_or(|t| t.text(src) != ",") {
			break;
		}
		i += 1;
	}
	out
}

/// Row sources of a statement: `FROM / JOIN / UPDATE / INTO [[db.]schema.]name [AS] alias`, comma lists included,
/// CTEs of its `WITH`, and `(query) [AS] alias [(columns)]` derived tables.
fn sources<'m>(tokens: &[Token], src: &str, ctx: &Ctx<'m>) -> Vec<Source<'m>> {
	let sig: Vec<&Token> = tokens.iter().filter(|t| !t.kind.is_trivia()).collect();
	let ctes = ctes(&sig, src, ctx, 0);
	sources_in(&sig, src, ctx, &ctes, 0)
}

fn sources_in<'m>(sig: &[&Token], src: &str, ctx: &Ctx<'m>, ctes: &[DbObject], depth: usize) -> Vec<Source<'m>> {
	let word = |i: usize| sig.get(i).and_then(|t| upper(t, src));
	let mut out = Vec::new();
	if depth > MAX_NESTING {
		return out;
	}
	let mut i = 0;
	while i < sig.len() {
		if !word(i).is_some_and(|w| ROW_SOURCE.contains(&w.as_str())) {
			i += 1;
			continue;
		}
		i += 1;
		loop {
			let object = if sig.get(i).is_some_and(|t| t.text(src) == "(") {
				// `(query) [AS] alias [(columns)]`; the query's own sources count too, as they always did.
				let close = closing(sig, src, i).unwrap_or(sig.len());
				let query = &sig[i + 1..close];
				// `(VALUES …) AS v (a, b)` is named by its column list.
				if !matches!(
					query.first().and_then(|t| upper(t, src)).as_deref(),
					Some("SELECT" | "VALUES")
				) {
					break; // `INTO #t (…)`, `JOIN (a JOIN b)`: nothing named
				}
				out.extend(sources_in(query, src, ctx, ctes, depth + 1));
				i = close + 1;
				Some(Cow::Owned(derived("", select_columns(query, src, ctx, ctes, depth))))
			} else {
				let (parts, next) = dotted(sig, src, i);
				i = next;
				if parts.is_empty() {
					break;
				}
				let cte = match parts.as_slice() {
					[name] => ctes.iter().find(|c| c.name.eq_ignore_ascii_case(name)),
					_ => None,
				};
				cte
					.cloned()
					.map(Cow::Owned)
					.or_else(|| resolve(ctx, &parts).map(Cow::Borrowed))
			};
			// Alias: `AS x` or a following non-keyword word.
			let mut alias = None;
			if word(i).as_deref() == Some("AS") {
				i += 1;
			}
			if let Some(t) = sig.get(i)
				&& matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent { terminated: true })
				&& !is_keyword(t.text(src))
			{
				alias = name_of(t, src);
				i += 1;
			}
			if let Some(mut object) = object {
				if object.name.is_empty() {
					// A derived table: named by its alias, its columns renamed by a column list.
					let o = object.to_mut();
					o.name = alias.clone().unwrap_or_default();
					if sig.get(i).is_some_and(|t| t.text(src) == "(")
						&& let Some((names, next)) = name_list(sig, src, i)
					{
						o.columns = names.into_iter().map(untyped).collect();
						i = next;
					}
				}
				if !object.name.is_empty() {
					out.push(Source { object, alias });
				}
			}
			if sig.get(i).is_some_and(|t| t.text(src) == ",") {
				i += 1;
			} else {
				break;
			}
		}
	}
	out
}

/// Byte range of the statement around the cursor: between `;` / `GO` lines (a heuristic, like SSMS's).
fn statement_bounds(tokens: &[Token], src: &str, cursor: usize) -> (usize, usize) {
	let is_end = |t: &Token| {
		t.text(src) == ";"
			|| (t.kind == TokenKind::Word && t.text(src).eq_ignore_ascii_case("GO") && {
				let line_start = src[..t.span.start].rfind('\n').map_or(0, |i| i + 1);
				src[line_start..t.span.start].trim().is_empty()
			})
	};
	let start = tokens
		.iter()
		.filter(|t| t.span.end <= cursor && is_end(t))
		.map(|t| t.span.end)
		.next_back()
		.unwrap_or(0);
	let end = tokens
		.iter()
		.find(|t| t.span.start >= cursor && is_end(t))
		.map_or(src.len(), |t| t.span.start);
	(start, end)
}

/// An object by its name alone (its schema was typed already, or isn't needed).
fn object_item(o: &DbObject) -> Item {
	Item {
		label: o.name.clone(),
		insert: insertion(&o.name),
		kind: o.kind.into(),
		detail: o.schema.clone(),
	}
}

/// The objects whose name, or whose `schema.name`, starts with `prefix` (lower case), by name first.
///
/// `dbo.T` is written `T`, which SQL Server finds for every login, unless another schema has a `T` too (it could be the
/// login's own schema) or `always_schema`: a scalar function can't be called without one. Others get their schema.
fn object_items(
	meta: &DatabaseMetadata,
	prefix: &str,
	always_schema: bool,
	fits: impl Fn(ObjectType) -> bool,
) -> Vec<Item> {
	let is_dbo = |o: &DbObject| o.schema.eq_ignore_ascii_case("dbo");
	let by_name = |o: &DbObject| o.name.to_lowercase().starts_with(prefix);
	let elsewhere: std::collections::HashSet<String> = meta
		.objects
		.iter()
		.filter(|o| !is_dbo(o) && by_name(o))
		.map(|o| o.name.to_lowercase())
		.collect();
	let qualified = |o: &DbObject| format!("{}.{}", insertion(&o.schema), insertion(&o.name));
	let mut items = Vec::new();
	let mut by_schema = Vec::new();
	for o in meta.objects.iter().filter(|o| fits(o.kind)) {
		if by_name(o) {
			let alone = is_dbo(o) && !always_schema && !elsewhere.contains(&o.name.to_lowercase());
			items.push(Item {
				insert: if alone { insertion(&o.name) } else { qualified(o) },
				..object_item(o)
			});
		} else if format!("{}.{}", o.schema, o.name).to_lowercase().starts_with(prefix) {
			by_schema.push(Item {
				label: format!("{}.{}", o.schema, o.name),
				insert: qualified(o),
				..object_item(o)
			});
		}
	}
	items.append(&mut by_schema);
	items
}

fn column_items<'o>(o: &'o DbObject, owner: &str) -> impl Iterator<Item = Item> + 'o {
	let owner = owner.to_owned();
	o.columns.iter().map(move |c| Item {
		label: c.name.clone(),
		insert: insertion(&c.name),
		kind: ItemKind::Column,
		// A CTE's or derived table's computed column has no known type.
		detail: if c.type_name.is_empty() {
			owner.clone()
		} else {
			format!(
				"{}, {} · {owner}",
				c.type_name,
				if c.nullable { "null" } else { "not null" }
			)
		},
	})
}

fn keyword_items() -> impl Iterator<Item = Item> {
	KEYWORDS
		.iter()
		.map(|k| Item {
			label: (*k).to_owned(),
			insert: (*k).to_owned(),
			kind: ItemKind::Keyword,
			detail: String::new(),
		})
		.chain(FUNCTIONS.iter().map(|(name, signature)| Item {
			label: (*name).to_owned(),
			insert: (*name).to_owned(),
			kind: ItemKind::Function,
			detail: (*signature).to_owned(),
		}))
}

fn schema_items(meta: &DatabaseMetadata) -> impl Iterator<Item = Item> + '_ {
	meta.schemas.iter().map(|s| Item {
		label: s.clone(),
		insert: insertion(s),
		kind: ItemKind::Schema,
		detail: "schema".to_owned(),
	})
}

fn database_items(meta: &DatabaseMetadata) -> impl Iterator<Item = Item> + '_ {
	meta.databases.iter().map(|d| Item {
		label: d.clone(),
		insert: insertion(d),
		kind: ItemKind::Database,
		detail: "database".to_owned(),
	})
}

/// What a name at the cursor stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wanted {
	/// A table, view, … to read or change.
	RowSource,
	/// The same, or a keyword: `DELETE [FROM] t`, `INSERT [INTO] t`.
	RowSourceOrKeyword,
	/// An object of this kind.
	Object(ObjectType),
	/// Any function: `DROP FUNCTION`.
	AnyFunction,
	/// An object that doesn't exist yet: only its schema can be suggested.
	New,
	/// A database.
	Database,
	/// A column, a function or a keyword.
	Expression,
	/// The start of a statement.
	Statement,
}

/// What fits after `before` (the statement's tokens up to the name being typed), in this clause.
fn wanted(before: &[&Token], src: &str, clause: Option<&str>) -> Wanted {
	let word = |back: usize| before.len().checked_sub(back).and_then(|i| upper(before[i], src));
	// `DROP VIEW IF EXISTS v`
	let skip = if word(1).as_deref() == Some("EXISTS") && word(2).as_deref() == Some("IF") {
		2
	} else {
		0
	};
	let (last, verb) = (word(1 + skip), word(2 + skip));
	let creates = verb.as_deref() == Some("CREATE");
	match last.as_deref() {
		Some("TABLE" | "VIEW" | "PROCEDURE" | "PROC" | "FUNCTION") if creates => return Wanted::New,
		Some("VIEW") => return Wanted::Object(ObjectType::View),
		Some("PROCEDURE" | "PROC") => return Wanted::Object(ObjectType::Procedure),
		Some("FUNCTION") => return Wanted::AnyFunction,
		Some("DELETE" | "INSERT" | "MERGE") => return Wanted::RowSourceOrKeyword,
		_ => {}
	}
	match clause {
		Some(w) if ROW_SOURCE.contains(&w) => Wanted::RowSource,
		Some("EXEC" | "EXECUTE") => Wanted::Object(ObjectType::Procedure),
		Some("USE") => Wanted::Database,
		Some(_) => Wanted::Expression,
		None => Wanted::Statement,
	}
}

/// Everything that fits the context. `path`: the names before the cursor's `.` (`["Db", "sales"]` for `Db.sales.|`,
/// `["Db", ""]` for `Db..|`). `prefix`, what was typed of the name, already narrows down objects without a path.
fn candidates(
	path: &[String],
	prefix: &str,
	wanted: Wanted,
	statement: &[Token],
	src: &str,
	ctx: &Ctx<'_>,
) -> Vec<Item> {
	let meta = ctx.meta;
	let procedures = wanted == Wanted::Object(ObjectType::Procedure);
	let objects_in = |m: &DatabaseMetadata, schema: &str| -> Vec<Item> {
		m.objects
			.iter()
			.filter(|o| o.schema.eq_ignore_ascii_case(schema))
			.filter(|o| !procedures || o.kind == ObjectType::Procedure)
			.map(object_item)
			.collect()
	};
	let mut items: Vec<Item> = Vec::new();
	// `Db.schema.|` / `Db..|`: that database's objects.
	if let [db, schema] = path
		&& ctx.is_database(db)
	{
		let schema = if schema.is_empty() { "dbo" } else { schema };
		return ctx.database(db).map(|m| objects_in(m, schema)).unwrap_or_default();
	}
	if let Some(q) = path.last().filter(|q| !q.is_empty()) {
		let sources = sources(statement, src, ctx);
		let aliased = sources
			.iter()
			.find(|s| s.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q)) || s.object.name.eq_ignore_ascii_case(q));
		if let Some(source) = aliased {
			items.extend(column_items(&source.object, &source.object.name));
		} else if path.len() == 1 && meta.schemas.iter().any(|s| s.eq_ignore_ascii_case(q)) {
			items.extend(objects_in(meta, q));
		} else if path.len() == 1
			&& ctx.is_database(q)
			&& let Some(m) = ctx.database(q)
		{
			items.extend(schema_items(m));
		}
	} else {
		let objects = |fits: fn(ObjectType) -> bool| object_items(meta, prefix, false, fits);
		match wanted {
			Wanted::RowSource => {
				items = objects(ObjectType::is_row_source);
				items.extend(schema_items(meta));
				items.extend(database_items(meta));
			}
			Wanted::RowSourceOrKeyword => {
				items = objects(ObjectType::is_row_source);
				items.extend(schema_items(meta));
				items.extend(keyword_items());
			}
			Wanted::Object(kind) => {
				items = object_items(meta, prefix, false, |k| k == kind);
				items.extend(schema_items(meta));
			}
			Wanted::AnyFunction => {
				items = objects(|k| matches!(k, ObjectType::ScalarFunction | ObjectType::TableFunction));
				items.extend(schema_items(meta));
			}
			Wanted::New => items.extend(schema_items(meta)),
			Wanted::Database => items.extend(database_items(meta)),
			Wanted::Expression => {
				for source in sources(statement, src, ctx) {
					let owner = source.alias.clone().unwrap_or_else(|| source.object.name.clone());
					items.extend(column_items(&source.object, &owner));
				}
				items.extend(object_items(meta, prefix, true, |k| k == ObjectType::ScalarFunction));
				items.extend(keyword_items());
			}
			Wanted::Statement => items.extend(keyword_items()),
		}
	}

	items
}

/// `EXEC [@r =] [schema.]procedure arguments…` before the cursor: the procedure, how many top-level commas follow its
/// name, and the parameters already given by name. `None` while the name itself is being typed.
fn exec_target<'m>(
	sig: &[&Token],
	src: &str,
	meta: &'m DatabaseMetadata,
) -> Option<(&'m DbObject, usize, Vec<String>)> {
	let exec = sig.iter().rposition(|t| {
		t.kind == TokenKind::Word && matches!(t.text(src).to_ascii_uppercase().as_str(), "EXEC" | "EXECUTE")
	})?;
	let mut i = exec + 1;
	// `EXEC @status = proc …`
	if sig.get(i).is_some_and(|t| t.kind == TokenKind::Variable) && sig.get(i + 1).is_some_and(|t| t.text(src) == "=") {
		i += 2;
	}
	let first = name_of(sig.get(i)?, src)?;
	let (schema, name, end) = if sig.get(i + 1).is_some_and(|t| t.text(src) == ".") {
		(Some(first), name_of(sig.get(i + 2)?, src)?, i + 2)
	} else {
		(None, first, i)
	};
	let object = find_object(meta, schema.as_deref(), &name).filter(|o| o.kind == ObjectType::Procedure)?;
	let mut depth = 0_usize;
	let mut commas = 0;
	let mut named = Vec::new();
	for (j, t) in sig.iter().enumerate().skip(end + 1) {
		match t.text(src) {
			"(" => depth += 1,
			")" => depth = depth.saturating_sub(1),
			"," if depth == 0 => commas += 1,
			";" => return None,
			_ if t.kind == TokenKind::Variable && sig.get(j + 1).is_some_and(|n| n.text(src) == "=") => {
				named.push(t.text(src).to_ascii_lowercase());
			}
			_ => {}
		}
	}
	Some((object, commas, named))
}

/// Parameters of a procedure that weren't given yet: `@name = `.
fn parameter_items(object: &DbObject, given: &[String]) -> Vec<Item> {
	object
		.parameters
		.iter()
		.filter(|p| !given.contains(&p.name.to_ascii_lowercase()))
		.map(|p| Item {
			label: p.name.clone(),
			insert: format!("{} = ", p.name),
			kind: ItemKind::Parameter,
			detail: parameter_text(p),
		})
		.collect()
}

fn parameter_text(p: &DbParameter) -> String {
	if p.output {
		format!("{} {} OUTPUT", p.name, p.type_name)
	} else {
		format!("{} {}", p.name, p.type_name)
	}
}

/// Suggestions at byte offset `cursor` of `src`.
pub fn complete(src: &str, cursor: usize, meta: &DatabaseMetadata) -> Completion {
	complete_in(src, cursor, meta, &[])
}

/// [`complete`], with the metadata of other databases the caller has loaded, for `Db.schema.object` names. When the
/// statement names one that isn't there, [`Completion::missing`] says which.
pub fn complete_in(src: &str, cursor: usize, meta: &DatabaseMetadata, others: &[&DatabaseMetadata]) -> Completion {
	let ctx = Ctx::new(meta, others);
	let cursor = cursor.min(src.len());
	if !src.is_char_boundary(cursor) {
		return Completion::default();
	}
	let tokens: Vec<Token> = tokenize(src).collect();
	// Inside a comment or string: nothing.
	if tokens.iter().any(|t| {
		// A line comment runs to the end of its line, so its last position is still inside it.
		let open_end = t.kind.is_unterminated() || t.kind == TokenKind::LineComment;
		t.span.start < cursor
			&& (cursor < t.span.end || (open_end && cursor == t.span.end))
			&& matches!(
				t.kind,
				TokenKind::LineComment | TokenKind::BlockComment { .. } | TokenKind::String { .. }
			)
	}) {
		return Completion::default();
	}

	// The word being typed (possibly empty) and what precedes it.
	let before: Vec<&Token> = tokens
		.iter()
		.filter(|t| t.span.end <= cursor && !t.kind.is_trivia())
		.collect();
	let typing = before.last().filter(|t| {
		t.span.end == cursor
			&& matches!(
				t.kind,
				TokenKind::Word | TokenKind::QuotedIdent { .. } | TokenKind::TempName | TokenKind::Variable
			)
	});
	let from = typing.map_or(cursor, |t| t.span.start);
	let prefix = typing
		.map(|t| t.text(src).trim_start_matches(['[', '"']).to_lowercase())
		.unwrap_or_default();
	let rest = &before[..before.len() - usize::from(typing.is_some())];
	// The names before the cursor's `.`: `q.|`, `db.schema.|`, `db..|`.
	let mut path = Vec::new();
	let mut k = rest.len();
	while path.len() < 2 && k > 0 && rest[k - 1].text(src) == "." {
		k -= 1;
		match k.checked_sub(1).and_then(|p| name_of(rest[p], src)) {
			Some(name) => {
				path.insert(0, name);
				k -= 1;
			}
			None => path.insert(0, String::new()),
		}
	}
	if path.first().is_some_and(String::is_empty) {
		path.clear();
	}

	let (start, end) = statement_bounds(&tokens, src, cursor);
	let statement: Vec<Token> = tokens
		.iter()
		.filter(|t| t.span.start >= start && t.span.end <= end)
		.cloned()
		.collect();
	let clause = rest
		.iter()
		.rev()
		.take_while(|t| t.span.start >= start)
		.filter(|t| t.kind == TokenKind::Word)
		.map(|t| t.text(src).to_ascii_uppercase())
		.find(|w| CLAUSES.contains(&w.as_str()));

	// After `EXEC procedure ` (past its name): its parameters, when typing `@…` or right after the name or a comma.
	let in_statement: Vec<&Token> = rest.iter().copied().filter(|t| t.span.start >= start).collect();
	if path.is_empty()
		&& let Some((object, _, given)) = exec_target(&in_statement, src, meta)
	{
		let past_name = typing.is_some_and(|t| t.kind == TokenKind::Variable)
			|| (typing.is_none()
				&& in_statement
					.last()
					.is_some_and(|t| t.text(src) != "=" && t.text(src) != "."));
		if past_name {
			let mut items = parameter_items(object, &given);
			if !prefix.is_empty() {
				items.retain(|i| i.label.to_lowercase().starts_with(&prefix));
			}
			return Completion {
				from,
				items,
				more: false,
				missing: None,
			};
		}
	}
	let name_starts = before[..k]
		.iter()
		.rposition(|t| t.span.start < start)
		.map_or(0, |i| i + 1);
	let wanted = wanted(&before[name_starts..k], src, clause.as_deref());
	let mut items = candidates(&path, &prefix, wanted, &statement, src, &ctx);
	if !prefix.is_empty() {
		items.retain(|i| i.label.to_lowercase().starts_with(&prefix) || i.insert.to_lowercase().starts_with(&prefix));
	}
	let more = items.len() > MAX_ITEMS;
	items.truncate(MAX_ITEMS);
	Completion {
		from,
		items,
		more,
		missing: ctx.missing.into_inner(),
	}
}

/// The function call around the cursor: `name(` + its parameters, the one being typed, and what follows `)`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignatureHelp {
	pub name: String,
	pub params: Vec<String>,
	/// Index into `params` (the last one for a repeating `…` parameter).
	pub active: usize,
	/// After the parentheses, e.g. ` OVER (…)`.
	pub suffix: String,
	/// `name(params)`; `false` for `EXEC procedure params` (no parentheses).
	pub call: bool,
}

/// Splits `NAME(a, b [, c]) suffix` into its parameters (top-level commas only).
fn split_signature(signature: &str) -> Option<(String, Vec<String>, String)> {
	let open = signature.find('(')?;
	let (mut depth, mut close) = (0_i32, None);
	for (i, c) in signature.char_indices().skip_while(|(i, _)| *i < open) {
		match c {
			'(' | '[' | '{' => depth += 1,
			')' | ']' | '}' => {
				depth -= 1;
				if depth == 0 && c == ')' {
					close = Some(i);
					break;
				}
			}
			_ => {}
		}
	}
	let close = close?;
	let inner = &signature[open + 1..close];
	let mut params = Vec::new();
	let (mut depth, mut start) = (0_i32, 0);
	for (i, c) in inner.char_indices() {
		match c {
			'(' | '[' | '{' => depth += 1,
			')' | ']' | '}' => depth -= 1,
			',' if depth == 0 => {
				params.push(inner[start..i].trim().to_owned());
				start = i + 1;
			}
			_ => {}
		}
	}
	if !inner.trim().is_empty() {
		params.push(inner[start..].trim().to_owned());
	}
	Some((signature[..open].to_owned(), params, signature[close + 1..].to_owned()))
}

/// Signature help at byte offset `cursor`: the innermost unclosed `(` of a built-in function before it, and the
/// argument the cursor is in. `None` outside a call, in strings and comments.
pub fn signature_help(src: &str, cursor: usize, meta: &DatabaseMetadata) -> Option<SignatureHelp> {
	let cursor = cursor.min(src.len());
	let tokens: Vec<Token> = tokenize(src).collect();
	if tokens.iter().any(|t| {
		t.span.start < cursor
			&& cursor < t.span.end
			&& matches!(
				t.kind,
				TokenKind::LineComment | TokenKind::BlockComment { .. } | TokenKind::String { .. }
			)
	}) {
		return None;
	}
	let sig: Vec<&Token> = tokens
		.iter()
		.filter(|t| t.span.end <= cursor && !t.kind.is_trivia())
		.collect();
	// Walk back to the unclosed `(`, counting top-level commas on the way.
	let (mut depth, mut commas) = (0_usize, 0_usize);
	for (i, t) in sig.iter().enumerate().rev() {
		match t.text(src) {
			")" => depth += 1,
			"(" if depth > 0 => depth -= 1,
			"(" => {
				let name_token = sig.get(i.checked_sub(1)?)?;
				let name = name_of(name_token, src)?;
				if name_token.kind == TokenKind::Word
					&& let Some((_, signature)) = FUNCTIONS.iter().find(|(f, _)| f.eq_ignore_ascii_case(&name))
				{
					let (name, params, suffix) = split_signature(signature)?;
					let last = params.len().saturating_sub(1);
					return Some(SignatureHelp {
						name,
						active: commas.min(last),
						params,
						suffix,
						call: true,
					});
				}
				// A user function, `[schema.]name(`.
				let schema = match i.checked_sub(3).map(|q| (sig[q], sig[q + 1])) {
					Some((q, dot)) if dot.text(src) == "." => name_of(q, src),
					_ => None,
				};
				let function = find_object(meta, schema.as_deref(), &name)
					.filter(|o| matches!(o.kind, ObjectType::ScalarFunction | ObjectType::TableFunction))?;
				return Some(SignatureHelp {
					name: format!("{}.{}", function.schema, function.name),
					active: commas.min(function.parameters.len().saturating_sub(1)),
					params: function.parameters.iter().map(parameter_text).collect(),
					suffix: String::new(),
					call: true,
				});
			}
			"," if depth == 0 => commas += 1,
			";" => break,
			_ => {}
		}
	}
	// `EXEC procedure arg, arg…` (no parentheses).
	let (start, _) = statement_bounds(&tokens, src, cursor);
	let in_statement: Vec<&Token> = sig.iter().copied().filter(|t| t.span.start >= start).collect();
	if in_statement
		.last()
		.is_some_and(|t| t.span.end == cursor && t.kind != TokenKind::Punct)
	{
		return None; // still typing the name or an argument's first word
	}
	let (procedure, commas, _) = exec_target(&in_statement, src, meta)?;
	Some(SignatureHelp {
		name: format!("EXEC {}.{}", procedure.schema, procedure.name),
		active: commas.min(procedure.parameters.len().saturating_sub(1)),
		params: procedure.parameters.iter().map(parameter_text).collect(),
		suffix: String::new(),
		call: false,
	})
}

/// What the identifier at byte offset `at` is, in a line or two: a function's signature, a table or view and its
/// columns, or a column's type and owner. `None` for anything else.
pub fn hover(src: &str, at: usize, meta: &DatabaseMetadata) -> Option<String> {
	let tokens: Vec<Token> = tokenize(src).collect();
	let index = tokens.iter().position(|t| t.span.start <= at && at < t.span.end)?;
	let token = &tokens[index];
	if !matches!(
		token.kind,
		TokenKind::Word | TokenKind::QuotedIdent { terminated: true }
	) {
		return None;
	}
	let name = name_of(token, src)?;
	let sig: Vec<&Token> = tokens.iter().filter(|t| !t.kind.is_trivia()).collect();
	let pos = sig.iter().position(|t| t.span == token.span)?;
	let next = sig.get(pos + 1).map(|t| t.text(src));
	if token.kind == TokenKind::Word
		&& next == Some("(")
		&& let Some((_, signature)) = FUNCTIONS.iter().find(|(f, _)| f.eq_ignore_ascii_case(&name))
	{
		return Some((*signature).to_owned());
	}
	let qualifier = match pos.checked_sub(2).map(|p| (sig[p], sig[p + 1])) {
		Some((q, dot)) if dot.text(src) == "." => name_of(q, src),
		_ => None,
	};
	let (start, end) = statement_bounds(&tokens, src, at);
	let statement: Vec<Token> = tokens
		.iter()
		.filter(|t| t.span.start >= start && t.span.end <= end)
		.cloned()
		.collect();
	let object_text = |o: &DbObject| {
		let kind = match o.kind {
			ObjectType::Table => "table",
			ObjectType::View => "view",
			ObjectType::Procedure => "procedure",
			ObjectType::ScalarFunction => "function",
			ObjectType::TableFunction => "table function",
			ObjectType::Synonym => "synonym",
		};
		if !o.parameters.is_empty() {
			let params: Vec<String> = o.parameters.iter().map(parameter_text).collect();
			format!("{kind} {}.{}({})", o.schema, o.name, params.join(", "))
		} else if o.columns.is_empty() {
			format!("{kind} {}.{}", o.schema, o.name)
		} else {
			format!("{kind} {}.{} — {} columns", o.schema, o.name, o.columns.len())
		}
	};
	let column_text = |o: &DbObject, c: &DbColumn| {
		if o.schema.is_empty() {
			// A CTE's or derived table's column.
			return if c.type_name.is_empty() {
				format!("{} — {}", c.name, o.name)
			} else {
				format!("{} {} — {}", c.name, c.type_name, o.name)
			};
		}
		format!(
			"{} {} {} — {}.{}",
			c.name,
			c.type_name,
			if c.nullable { "NULL" } else { "NOT NULL" },
			o.schema,
			o.name
		)
	};
	let ctx = Ctx::new(meta, &[]);
	// `x.name`: a column of the row source `x` (alias or table), or `schema.object`.
	if let Some(q) = qualifier {
		let from = sources(&statement, src, &ctx);
		if let Some(source) = from.iter().find(|s| {
			s.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&q)) || s.object.name.eq_ignore_ascii_case(&q)
		}) && let Some(c) = source
			.object
			.columns
			.iter()
			.find(|c| c.name.eq_ignore_ascii_case(&name))
		{
			return Some(column_text(&source.object, c));
		}
		return find_object(meta, Some(&q), &name).map(object_text);
	}
	// A table or view of the statement, or one of their columns (when only one source has it).
	if next != Some(".") {
		let from = sources(&statement, src, &ctx);
		let owners: Vec<(&DbObject, &DbColumn)> = from
			.iter()
			.filter_map(|s| {
				s.object
					.columns
					.iter()
					.find(|c| c.name.eq_ignore_ascii_case(&name))
					.map(|c| (&*s.object, c))
			})
			.collect();
		if let [(o, c)] = owners.as_slice() {
			return Some(column_text(o, c));
		}
	}
	find_object(meta, None, &name).map(object_text)
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::DbColumn;

	use super::*;

	fn meta() -> DatabaseMetadata {
		let col = |name: &str, ty: &str| DbColumn {
			name: name.into(),
			type_name: ty.into(),
			nullable: false,
		};
		DatabaseMetadata {
			database: "Shop".into(),
			schemas: vec!["dbo".into(), "sales".into()],
			objects: vec![
				DbObject {
					schema: "sales".into(),
					name: "Customer".into(),
					kind: ObjectType::Table,
					columns: vec![
						col("CustomerId", "int"),
						col("Name", "nvarchar(200)"),
						col("Order Count", "int"),
					],
					parameters: vec![],
				},
				DbObject {
					schema: "sales".into(),
					name: "Order".into(),
					kind: ObjectType::Table,
					columns: vec![col("OrderId", "int"), col("CustomerId", "int")],
					parameters: vec![],
				},
				DbObject {
					schema: "dbo".into(),
					name: "usp_Report".into(),
					kind: ObjectType::Procedure,
					columns: vec![],
					parameters: vec![
						DbParameter {
							name: "@From".into(),
							type_name: "date".into(),
							output: false,
						},
						DbParameter {
							name: "@Rows".into(),
							type_name: "int".into(),
							output: true,
						},
					],
				},
			],
			truncated: false,
			version: String::new(),
			databases: vec!["Archive".into(), "master".into(), "Shop".into()],
		}
	}

	fn archive() -> DatabaseMetadata {
		DatabaseMetadata {
			database: "Archive".into(),
			schemas: vec!["dbo".into(), "old".into()],
			objects: vec![
				DbObject {
					schema: "old".into(),
					name: "Invoice".into(),
					kind: ObjectType::Table,
					columns: vec![DbColumn {
						name: "InvoiceNo".into(),
						type_name: "int".into(),
						nullable: false,
					}],
					parameters: vec![],
				},
				DbObject {
					schema: "dbo".into(),
					name: "Log".into(),
					kind: ObjectType::Table,
					columns: vec![],
					parameters: vec![],
				},
			],
			..DatabaseMetadata::default()
		}
	}

	/// Completes at `|` in `sql`, with the `Archive` database loaded.
	fn across(sql: &str) -> Completion {
		let cursor = sql.find('|').expect("cursor");
		let text = sql.replace('|', "");
		let archive = archive();
		complete_in(&text, cursor, &meta(), &[&archive])
	}

	#[test]
	fn cte_and_derived_table_columns() {
		// A CTE's columns: aliases, references (typed), `name = expr`, its column list.
		let c = at(
			"WITH top_customers AS (SELECT c.CustomerId, c.Name AS who, n = COUNT(*), 1 one FROM sales.Customer c \
			GROUP BY c.CustomerId, c.Name) SELECT t.| FROM top_customers t",
		);
		assert_eq!(labels(&c), vec!["CustomerId", "who", "n", "one"]);
		assert_eq!(c.items[0].detail, "int, not null · top_customers");
		assert_eq!(c.items[1].detail, "top_customers");
		assert_eq!(
			labels(&at("WITH x (a, b) AS (SELECT 1, 2) SELECT x.| FROM x")),
			vec!["a", "b"]
		);
		// Several CTEs, the second over the first; `*` expands.
		let c =
			at("WITH a AS (SELECT * FROM sales.[Order]), b AS (SELECT a.OrderId FROM a) SELECT | FROM a JOIN b ON 1 = 1");
		assert!(labels(&c).starts_with(&["OrderId", "CustomerId", "OrderId"]));
		// Derived tables, with or without a column list; VALUES needs one.
		let c = at("SELECT d.| FROM (SELECT o.OrderId AS id, o.* FROM sales.[Order] o) AS d");
		assert_eq!(labels(&c), vec!["id", "OrderId", "CustomerId"]);
		assert_eq!(
			labels(&at("SELECT d.| FROM (SELECT 1 AS x) d (renamed)")),
			vec!["renamed"]
		);
		assert_eq!(
			labels(&at("SELECT v.| FROM (VALUES (1, 'a')) AS v (num, letter)")),
			vec!["num", "letter"]
		);
		// Inside the derived table, its own tables still complete.
		assert_eq!(
			labels(&at("SELECT * FROM (SELECT o.Cust| FROM sales.[Order] o) d")),
			vec!["CustomerId"]
		);
		// Hover knows them too.
		assert_eq!(
			hover(
				"WITH w AS (SELECT Name FROM sales.Customer) SELECT w.Name FROM w",
				54,
				&meta()
			)
			.as_deref(),
			Some("Name nvarchar(200) — w")
		);
		// Unfinished and odd input stays harmless.
		for sql in [
			"WITH",
			"WITH x AS (",
			"WITH x AS (SELECT",
			"SELECT * FROM (",
			"SELECT * FROM ((((",
			") AS (WITH",
		] {
			let _ = complete(sql, sql.len(), &meta());
		}
	}

	#[test]
	fn other_databases_by_name() {
		// Database names where a table goes.
		let c = at("SELECT * FROM Ar|");
		assert_eq!(labels(&c), vec!["Archive"]);
		assert_eq!(c.items[0].kind, ItemKind::Database);
		// Not loaded yet: nothing, and the caller learns which to load.
		let c = at("SELECT * FROM archive.|");
		assert_eq!(c.items, Vec::new());
		assert_eq!(c.missing.as_deref(), Some("Archive"));
		assert_eq!(labels(&across("SELECT * FROM archive.|")), vec!["dbo", "old"]);
		assert_eq!(labels(&across("SELECT * FROM Archive.old.|")), vec!["Invoice"]);
		assert_eq!(labels(&across("SELECT * FROM Archive..|")), vec!["Log"]);
		assert_eq!(across("SELECT * FROM Archive.old.|").missing, None);
		// The window's own database by name.
		assert_eq!(labels(&at("SELECT * FROM Shop.sales.C|")), vec!["Customer"]);
		// Aliases of three-part names.
		let c = across("SELECT i.| FROM Archive.old.Invoice AS i");
		assert_eq!(labels(&c), vec!["InvoiceNo"]);
		assert_eq!(
			at("SELECT i.| FROM Archive.old.Invoice AS i").missing.as_deref(),
			Some("Archive")
		);
		// A schema-qualified table's columns still work.
		assert_eq!(
			labels(&at("SELECT sales.Customer.N| FROM sales.Customer")),
			vec!["Name"]
		);
		// Unknown names aren't databases: nothing to load.
		assert_eq!(at("SELECT * FROM Nowhere.|").missing, None);
	}

	/// Completes at `|` in `sql`.
	fn at(sql: &str) -> Completion {
		let cursor = sql.find('|').expect("cursor");
		let text = sql.replace('|', "");
		complete(&text, cursor, &meta())
	}

	fn labels(c: &Completion) -> Vec<&str> {
		c.items.iter().map(|i| i.label.as_str()).collect()
	}

	#[test]
	fn tables_after_from_and_join() {
		let c = at("SELECT * FROM sa|");
		assert_eq!(labels(&c), vec!["sales.Customer", "sales.Order", "sales"]);
		assert_eq!(c.from, 14);
		let c = at("SELECT * FROM sales.Customer c JOIN |");
		assert!(labels(&c).contains(&"Order"));
		assert!(!labels(&c).contains(&"usp_Report"));
		// `Order` is a keyword, so it is inserted bracketed.
		let order = c.items.iter().find(|i| i.label == "Order").expect("order");
		assert_eq!(
			(order.insert.as_str(), order.detail.as_str()),
			("sales.[Order]", "sales")
		);
	}

	#[test]
	fn names_are_found_without_their_schema() {
		let object = |schema: &str, name: &str, kind| DbObject {
			schema: schema.into(),
			name: name.into(),
			kind,
			columns: vec![],
			parameters: vec![],
		};
		let mut meta = meta();
		meta.objects.extend([
			object("dbo", "Invoice", ObjectType::Table),
			object("dbo", "Customer", ObjectType::View),
			object("dbo", "fn_Vat", ObjectType::ScalarFunction),
		]);
		let inserts = |sql: &str| -> Vec<String> {
			let cursor = sql.find('|').expect("cursor");
			let c = complete(&sql.replace('|', ""), cursor, &meta);
			c.items.into_iter().map(|i| i.insert).collect()
		};
		assert_eq!(inserts("SELECT * FROM inv|"), ["Invoice"]);
		// Two schemas have one: each says which.
		assert_eq!(inserts("SELECT * FROM cust|"), ["sales.Customer", "dbo.Customer"]);
		for sql in [
			"DELETE inv|",
			"INSERT inv|",
			"UPDATE inv|",
			"TRUNCATE TABLE inv|",
			"DROP TABLE IF EXISTS inv|",
		] {
			assert_eq!(inserts(sql), ["Invoice"], "{sql}");
		}
		assert_eq!(inserts("EXEC usp|"), ["usp_Report"]);
		assert_eq!(inserts("ALTER PROCEDURE usp|"), ["usp_Report"]);
		assert_eq!(inserts("DROP VIEW IF EXISTS c|"), ["dbo.Customer"]);
		assert_eq!(inserts("DROP FUNCTION fn|"), ["fn_Vat"]);
		assert_eq!(
			inserts("SELECT fn|"),
			["dbo.fn_Vat"],
			"can't be called without its schema"
		);
		assert_eq!(inserts("CREATE TABLE inv|"), Vec::<String>::new());
		assert_eq!(inserts("CREATE TABLE s|"), ["sales"]);
		assert_eq!(inserts("USE arc|"), ["Archive"]);
		assert_eq!(inserts("SELECT * FROM inv; DELETE inv|"), ["Invoice"]);
	}

	#[test]
	fn long_lists_say_that_there_is_more() {
		let mut meta = DatabaseMetadata::default();
		for i in 0..=MAX_ITEMS {
			meta.objects.push(DbObject {
				schema: "dbo".into(),
				name: format!("T{i}"),
				kind: ObjectType::Table,
				columns: vec![],
				parameters: vec![],
			});
		}
		let sql = "SELECT * FROM T";
		let all = complete(sql, sql.len(), &meta);
		assert!(all.more && all.items.len() == MAX_ITEMS);
		let sql = "SELECT * FROM T500";
		let one = complete(sql, sql.len(), &meta);
		assert_eq!((one.more, labels(&one)), (false, vec!["T500"]));
	}

	#[test]
	fn schema_qualified_names() {
		let c = at("SELECT * FROM sales.|");
		assert_eq!(labels(&c), vec!["Customer", "Order"]);
		assert_eq!(c.from, 20);
		assert_eq!(labels(&at("EXEC dbo.u|")), vec!["usp_Report"]);
	}

	#[test]
	fn procedures_after_exec() {
		assert_eq!(labels(&at("EXEC |")), vec!["usp_Report", "dbo", "sales"]);
	}

	#[test]
	fn alias_columns_even_when_the_alias_comes_later() {
		let c = at("SELECT c.| FROM sales.Customer AS c");
		assert_eq!(labels(&c), vec!["CustomerId", "Name", "Order Count"]);
		assert_eq!(c.items[2].insert, "[Order Count]");
		assert_eq!(
			labels(&at(
				"SELECT o.Cu| FROM sales.Customer c JOIN sales.[Order] o ON o.CustomerId = c.CustomerId"
			)),
			vec!["CustomerId"]
		);
		assert_eq!(labels(&at("UPDATE sales.Customer SET Na|")), vec!["Name"]);
	}

	#[test]
	fn columns_and_keywords_in_select_and_where() {
		let c = at("SELECT * FROM sales.Customer WHERE Cu|");
		assert_eq!(labels(&c), vec!["CustomerId", "CURSOR"], "columns first");
		let c = at("SELECT CO|");
		assert!(labels(&c).contains(&"COUNT") && labels(&c).contains(&"COALESCE"));
		assert_eq!(
			c.items.iter().find(|i| i.label == "COUNT").map(|i| i.kind),
			Some(ItemKind::Function)
		);
	}

	#[test]
	fn statements_are_separate() {
		let c = at("SELECT * FROM sales.Customer c;\nSELECT c.|");
		assert!(c.items.is_empty(), "{:?}", labels(&c));
	}

	#[test]
	fn nothing_inside_strings_and_comments() {
		assert_eq!(at("SELECT 'FROM sa|'").items, []);
		assert_eq!(at("-- FROM sa|").items, []);
		assert_eq!(at("/* FROM | */").items, []);
	}

	#[test]
	fn never_panics_on_odd_cursors() {
		let m = meta();
		let text = "SELECT ü FROM [x";
		for cursor in 0..=text.len() + 2 {
			let _ = complete(text, cursor, &m);
		}
	}

	#[test]
	fn signature_help_follows_the_argument() {
		let help = signature_help("SELECT DATEADD(day, 1, ", 23, &meta()).expect("inside DATEADD");
		assert_eq!(help.name, "DATEADD");
		assert_eq!(help.params, vec!["part", "number", "date"]);
		assert_eq!(help.active, 2);
		let nested = signature_help("SELECT ISNULL(LEN(x), ", 22, &meta()).expect("ISNULL");
		assert_eq!((nested.name.as_str(), nested.active), ("ISNULL", 1));
		assert_eq!(
			signature_help("SELECT ISNULL(LEN(x", 19, &meta()).map(|h| h.name),
			Some("LEN".to_owned())
		);
		assert_eq!(signature_help("SELECT LEN(x) ", 14, &meta()), None, "after the call");
		assert_eq!(signature_help("SELECT 'LEN(", 12, &meta()), None, "in a string");
		let rank = signature_help("SELECT DENSE_RANK(", 18, &meta()).expect("rank");
		assert!(rank.params.is_empty() && rank.suffix == " OVER (…)");
	}

	#[test]
	fn hover_names_columns_tables_and_functions() {
		let meta = meta();
		let src = "SELECT c.Name, ISNULL(CustomerId, 0) FROM sales.Customer AS c";
		let at = |needle: &str| src.find(needle).expect("in src") + 1;
		assert_eq!(
			hover(src, at("Name"), &meta).as_deref(),
			Some("Name nvarchar(200) NOT NULL — sales.Customer")
		);
		assert_eq!(
			hover(src, at("ISNULL"), &meta).as_deref(),
			Some("ISNULL(expression, replacement)")
		);
		assert_eq!(
			hover(src, at("CustomerId"), &meta).as_deref(),
			Some("CustomerId int NOT NULL — sales.Customer")
		);
		assert!(hover(src, at("Customer"), &meta).is_some_and(|h| h.contains("sales.Customer")));
		assert_eq!(hover(src, at("SELECT"), &meta), None);
	}

	#[test]
	fn procedure_parameters_complete_and_show() {
		let meta = meta();
		assert_eq!(labels(&at("EXEC dbo.usp_Report |")), vec!["@From", "@Rows"]);
		assert_eq!(
			labels(&at("EXEC dbo.usp_Report @From = '2026-01-01', |")),
			vec!["@Rows"]
		);
		assert_eq!(labels(&at("EXEC usp_Report @R|")), vec!["@Rows"]);
		let src = "EXEC dbo.usp_Report '2026-01-01', ";
		let help = signature_help(src, src.len(), &meta).expect("exec");
		assert_eq!(help.name, "EXEC dbo.usp_Report");
		assert_eq!(help.params, vec!["@From date", "@Rows int OUTPUT"]);
		assert_eq!((help.active, help.call), (1, false));
		let hovered = hover("EXEC dbo.usp_Report", 12, &meta).expect("hover");
		assert_eq!(hovered, "procedure dbo.usp_Report(@From date, @Rows int OUTPUT)");
	}
}
