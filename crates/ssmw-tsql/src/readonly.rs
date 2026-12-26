//! Does a batch only read? The check behind readers' query windows and `SSMW_READ_ONLY`.
//!
//! Conservative: a batch passes when nothing in it can change the server, its databases or anyone else's session —
//! queries, `SET` options, variables, cursors, transactions and `USE` — or changes only this connection's temporary
//! tables and table variables. Procedures and `DBCC` commands pass only from a short list of the server's own that
//! report (unqualified, `sys.` or `master.sys.`), with arguments that keep them reporting. Anything else that writes,
//! or that SSMW can't see into (dynamic SQL, other procedures — with `EXEC` or bare at the start of a batch —, other
//! servers, Service Broker), is refused, as are hints and isolation levels that hold locks to the end of a
//! transaction, control characters and anything the lexer doesn't know.
//!
//! It is advice, not the security boundary. It can't see inside functions (a scalar function may call an extended
//! procedure, a CLR function may do anything), and `SELECT … INTO #t` can still fill tempdb. Readers' connections
//! also ask for `ApplicationIntent=ReadOnly`, and what a login may really do is what SQL Server grants it.

use crate::lexer::{TokenKind, tokenize};

/// Where a batch would change something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
	/// Byte offset of the word in the batch.
	pub at: usize,
	/// The word, as written.
	pub word: String,
}

impl Change {
	/// One-based line of the word in `batch`.
	pub fn line(&self, batch: &str) -> usize {
		batch[..self.at.min(batch.len())].matches('\n').count() + 1
	}
}

/// Procedures that only report (by name, lower case). Not `sp_monitor`: it writes `spt_monitor`.
const REPORTING_PROCEDURES: &[&str] = &[
	"sp_column_privileges",
	"sp_columns",
	"sp_configure",
	"sp_cursor_list",
	"sp_databases",
	"sp_datatype_info",
	"sp_dbfixedrolepermission",
	"sp_depends",
	"sp_describe_first_result_set",
	"sp_describe_undeclared_parameters",
	"sp_fkeys",
	"sp_help",
	"sp_helpconstraint",
	"sp_helpdb",
	"sp_helpdbfixedrole",
	"sp_helpdevice",
	"sp_helpfile",
	"sp_helpfilegroup",
	"sp_helpindex",
	"sp_helplanguage",
	"sp_helplogins",
	"sp_helprole",
	"sp_helprolemember",
	"sp_helprotect",
	"sp_helpserver",
	"sp_helpsort",
	"sp_helpsrvrole",
	"sp_helpsrvrolemember",
	"sp_helpstats",
	"sp_helptext",
	"sp_helptrigger",
	"sp_helpuser",
	"sp_lock",
	"sp_pkeys",
	"sp_readerrorlog",
	"sp_server_info",
	"sp_spaceused",
	"sp_special_columns",
	"sp_sproc_columns",
	"sp_srvrolepermission",
	"sp_statistics",
	"sp_stored_procedures",
	"sp_table_privileges",
	"sp_tables",
	"sp_who",
	"sp_who2",
];

/// `DBCC` commands that only report.
const REPORTING_DBCC: &[&str] = &[
	"help",
	"inputbuffer",
	"loginfo",
	"opentran",
	"outputbuffer",
	"proccache",
	"show_statistics",
	"showcontig",
	"showfilestats",
	"sqlperf",
	"tracestatus",
	"useroptions",
];

/// Words that always change something (or reach where SSMW can't look), or take locks others wait for.
const WRITES: &[&str] = &[
	"backup",
	"bulk",
	"checkpoint",
	"deny",
	"dump",
	"grant",
	"holdlock",
	"kill",
	"merge",
	"openquery",
	"opendatasource",
	"openrowset",
	"paglock",
	"receive",
	"reconfigure",
	"repeatableread",
	"restore",
	"revoke",
	"scroll_locks",
	"serializable",
	"setuser",
	"shutdown",
	"switch",
	"tablockx",
	"updatetext",
	"updlock",
	"writetext",
	"xlock",
];

/// What a batch may start with besides a procedure name (SQL Server runs a bare name there as `EXEC name`).
const STATEMENTS: &[&str] = &[
	"add",
	"alter",
	"backup",
	"begin",
	"break",
	"bulk",
	"checkpoint",
	"close",
	"commit",
	"continue",
	"create",
	"dbcc",
	"deallocate",
	"declare",
	"delete",
	"deny",
	"disable",
	"drop",
	"dump",
	"else",
	"enable",
	"end",
	"exec",
	"execute",
	"fetch",
	"get",
	"goto",
	"grant",
	"if",
	"insert",
	"kill",
	"merge",
	"move",
	"open",
	"print",
	"raiserror",
	"receive",
	"reconfigure",
	"restore",
	"return",
	"revert",
	"revoke",
	"rollback",
	"save",
	"select",
	"send",
	"set",
	"setuser",
	"shutdown",
	"throw",
	"truncate",
	"update",
	"updatetext",
	"use",
	"waitfor",
	"while",
	"with",
	"writetext",
];

/// Words after which a `#name` is a table being read or written. Anywhere else (not followed by `.`) it is an alias
/// or a CTE name standing for something else, and then no `#name` of the batch counts as this connection's own.
const TABLE_PLACES: &[&str] = &[
	"apply", "delete", "exists", "from", "insert", "into", "join", "on", "percent", "table", "truncate", "update",
];

/// What may follow `BEGIN` when it starts a statement of its own rather than a block.
const BEGIN_WORDS: &[&str] = &[
	"atomic",
	"catch",
	"conversation",
	"dialog",
	"distributed",
	"tran",
	"transaction",
	"try",
];

/// Procedures whose later arguments change something: how many may be given by position, and the names allowed.
const LIMITED_ARGUMENTS: &[(&str, usize, &[&str])] = &[
	// With a name only it shows the option; with a value it changes it.
	("sp_configure", 1, &["@configname"]),
	// `@updateusage` corrects the stored counts.
	(
		"sp_spaceused",
		1,
		&["@objname", "@mode", "@oneresultset", "@include_total_xtp_storage"],
	),
	// `@accuracy` may update statistics.
	(
		"sp_statistics",
		5,
		&[
			"@table_name",
			"@table_owner",
			"@table_qualifier",
			"@index_name",
			"@is_unique",
		],
	),
];

#[derive(Clone, Copy)]
struct Tok<'a> {
	kind: TokenKind,
	text: &'a str,
	at: usize,
}

impl Tok<'_> {
	fn is(&self, word: &str) -> bool {
		self.kind == TokenKind::Word && self.text.eq_ignore_ascii_case(word)
	}

	fn is_punct(&self, p: &str) -> bool {
		matches!(self.kind, TokenKind::Punct | TokenKind::Operator) && self.text == p
	}

	fn is_name(&self) -> bool {
		matches!(self.kind, TokenKind::Word | TokenKind::QuotedIdent { .. })
	}

	/// `#temp` written plainly or in brackets (`[#temp]`), not `##global`.
	fn is_temp(&self) -> bool {
		let name = match self.kind {
			TokenKind::TempName => self.text,
			TokenKind::QuotedIdent { terminated: true } => self.text.get(1..).unwrap_or_default(),
			_ => return false,
		};
		name.starts_with('#') && !name.starts_with("##")
	}

	/// The name, without brackets or quotes, lower case.
	fn name(&self) -> String {
		let text = match self.kind {
			TokenKind::QuotedIdent { .. } => self.text.get(1..self.text.len().saturating_sub(1)).unwrap_or_default(),
			_ => self.text,
		};
		text.to_ascii_lowercase()
	}
}

/// The batch's significant tokens, and whether some `#name` in it stands for another table (`FROM dbo.t AS #x`,
/// `WITH #c AS (…)`): writing "to" it writes to what it stands for. Names aren't compared (collations fold case and
/// width in ways SSMW can't know): one such `#name` and no `#name` of the batch is this connection's own.
struct Batch<'a> {
	toks: Vec<Tok<'a>>,
	aliased: bool,
}

impl<'a> Batch<'a> {
	fn new(batch: &'a str) -> Self {
		let toks: Vec<Tok<'a>> = tokenize(batch)
			.filter(|t| !t.kind.is_trivia())
			.map(|t| Tok {
				kind: t.kind,
				text: t.text(batch),
				at: t.span.start,
			})
			.collect();
		let aliased = toks.iter().enumerate().any(|(i, tok)| {
			let after = toks.get(i + 1);
			// `#t.column` refers to a table already named.
			if !tok.is_temp() || after.is_some_and(|t| t.is_punct(".")) {
				return false;
			}
			let before = i.checked_sub(1).and_then(|p| toks.get(p));
			let before_dot = i
				.checked_sub(2)
				.and_then(|p| toks.get(p))
				.is_some_and(|t| t.is_punct("."));
			let table = match before {
				// A keyword, not a name that happens to be one (`dbo.from`).
				Some(b) if b.kind == TokenKind::Word => !before_dot && TABLE_PLACES.iter().any(|w| b.is(w)),
				// `FROM a, #t`; not the next CTE of a `WITH` list (`, #c AS (`, `, #c (n) AS (`).
				Some(b) if b.is_punct(",") => !after.is_some_and(|t| t.is_punct("(") || t.is("as")),
				// `UPDATE TOP (1) #t`, not `(SELECT …) #t`.
				Some(b) if b.is_punct(")") => opening(&toks, i - 1).is_some_and(|o| o > 0 && toks[o - 1].is("top")),
				_ => false,
			};
			!table
		});
		Self { toks, aliased }
	}

	fn get(&self, i: usize) -> Option<Tok<'a>> {
		self.toks.get(i).copied()
	}

	/// This connection's own table at `i`: a `#temp` (when no `#name` is an alias) or a table variable, not followed
	/// by `.` (`#s.t` is table `t` of a schema called `#s`).
	fn own_table(&self, i: usize) -> bool {
		let Some(tok) = self.get(i) else {
			return false;
		};
		if self.get(i + 1).is_some_and(|t| t.is_punct(".")) {
			return false;
		}
		match tok.kind {
			TokenKind::Variable => true,
			_ => tok.is_temp() && !self.aliased,
		}
	}

	/// The index of the `)` that closes the `(` at `i`.
	fn closing(&self, i: usize) -> Option<usize> {
		if !self.get(i)?.is_punct("(") {
			return None;
		}
		let mut depth = 0usize;
		for (j, t) in self.toks.iter().enumerate().skip(i) {
			if t.is_punct("(") {
				depth += 1;
			} else if t.is_punct(")") {
				depth -= 1;
				if depth == 0 {
					return Some(j);
				}
			}
		}
		None
	}
}

/// The index of the `(` that the `)` at `close` closes.
fn opening(toks: &[Tok<'_>], close: usize) -> Option<usize> {
	let mut depth = 0usize;
	for j in (0..=close).rev() {
		if toks[j].is_punct(")") {
			depth += 1;
		} else if toks[j].is_punct("(") {
			depth = depth.checked_sub(1)?;
			if depth == 0 {
				return Some(j);
			}
		}
	}
	None
}

/// `Ok` when `batch` only reads (see the module docs); otherwise the first word that would change something.
pub fn read_only(batch: &str) -> Result<(), Change> {
	// SQL Server reads control characters as spaces; SSMW's lexer doesn't. Checked in the raw text: comments and
	// strings would hide them from the tokens.
	if let Some((at, c)) = batch
		.char_indices()
		.find(|&(_, c)| c < ' ' && !matches!(c, '\t' | '\n' | '\r'))
	{
		return Err(Change {
			at,
			word: format!("U+{:04X}", u32::from(c)),
		});
	}
	let b = Batch::new(batch);
	let toks = &b.toks;
	let refuse = |tok: &Tok<'_>| {
		Err(Change {
			at: tok.at,
			word: tok.text.to_owned(),
		})
	};
	if let Some(start) = first_statement(&b) {
		let tok = toks[start];
		let dotted = b.get(start + 1).is_some_and(|t| t.is_punct("."));
		let label = b.get(start + 1).is_some_and(|t| t.is_punct(":"));
		// A batch that starts with a name runs that procedure (`get.Orders` too: `get` can be a schema).
		let runs_a_procedure = match tok.kind {
			TokenKind::Word => dotted || (!label && !STATEMENTS.iter().any(|w| tok.is(w))),
			_ => !tok.is_punct("("),
		};
		if runs_a_procedure && !reporting_call(&b, start) {
			return refuse(&tok);
		}
	}
	for (i, tok) in toks.iter().enumerate() {
		// What SSMW can't read, it doesn't pass.
		if matches!(tok.kind, TokenKind::Unknown | TokenKind::SqlcmdVar { .. }) {
			return refuse(tok);
		}
		if !tok.is_name() {
			continue;
		}
		let after_dot = i > 0 && toks[i - 1].is_punct(".");
		// `server.database.schema.object`: another server's data.
		if !after_dot && name_dots(&b, i) >= 3 {
			return refuse(tok);
		}
		// A part of a qualified name (`t.add`), not a keyword.
		if tok.kind != TokenKind::Word || after_dot {
			continue;
		}
		let word = tok.text.to_ascii_lowercase();
		let next = |n: usize| b.get(i + n);
		let prev = i.checked_sub(1).and_then(|p| b.get(p));
		let refused = match word.as_str() {
			w if WRITES.contains(&w) => true,
			"insert" => !own_target(&b, i + 1, &["into"]),
			"update" => !own_target(&b, i + 1, &[]),
			"delete" => !own_target(&b, i + 1, &["from"]),
			"truncate" => !own_target(&b, i + 1, &["table"]),
			"create" | "alter" => !changes_own_table(&b, i + 1, word == "create"),
			"drop" => !drops_own_tables(&b, i + 1),
			// `SELECT … INTO #t`, `FETCH … INTO @v`; `OUTPUT … INTO` a real table is caught here too.
			"into" => !b.own_table(i + 1),
			// `NEXT VALUE FOR` moves a sequence on; `FETCH NEXT` doesn't.
			"next" => next(1).is_some_and(|t| t.is("value")),
			"repeatable" => next(1).is_some_and(|t| t.is("read")),
			"enable" | "disable" => next(1).is_some_and(|t| t.is("trigger")),
			// `ADD SIGNATURE`, `ADD COUNTER SIGNATURE`, `ADD SENSITIVITY CLASSIFICATION` (inside `ALTER` it's refused).
			"add" => next(1).is_some_and(|t| t.is("signature") || t.is("counter") || t.is("sensitivity")),
			// `BEGIN TRAN … WITH MARK` writes to msdb.
			"mark" => prev.is_some_and(|p| p.is("with")),
			// Service Broker: `BEGIN DIALOG`, `SEND ON CONVERSATION`, `END` / `MOVE` / `GET` / `BEGIN` … `CONVERSATION`.
			"dialog" => prev.is_some_and(|p| p.is("begin")),
			"send" => next(1).is_some_and(|t| t.is("on")),
			"conversation" => prev.is_some_and(|p| ["begin", "end", "move", "on", "get", "dialog"].iter().any(|w| p.is(w))),
			"raiserror" => raiserror_logs(&b, i + 1),
			"exec" | "execute" => !reporting_call(&b, i + 1),
			"dbcc" => !reporting_dbcc(toks, i + 1),
			_ => false,
		};
		if refused {
			return refuse(tok);
		}
	}
	Ok(())
}

/// The batch's first statement: past `;` and the `BEGIN` of blocks (`BEGIN sp_who END` runs it too).
fn first_statement(b: &Batch<'_>) -> Option<usize> {
	let mut i = 0;
	loop {
		let tok = b.get(i)?;
		let block = tok.is("begin") && !b.get(i + 1).is_some_and(|t| BEGIN_WORDS.iter().any(|w| t.is(w)));
		if !(tok.is_punct(";") || block) {
			return Some(i);
		}
		i += 1;
	}
}

/// How many dots the name starting at `i` has (`a.b.c.d` and `a...d`: 3).
fn name_dots(b: &Batch<'_>, mut i: usize) -> usize {
	let mut dots = 0;
	i += 1;
	while b.get(i).is_some_and(|t| t.is_punct(".")) {
		dots += 1;
		i += 1;
		if b.get(i).is_some_and(|t| t.is_name()) {
			i += 1;
		}
	}
	dots
}

/// After `INSERT` / `UPDATE` / `DELETE` / `TRUNCATE` (past `TOP (n) [PERCENT]` and one optional word of `skip`):
/// the target is one of this connection's own tables.
fn own_target(b: &Batch<'_>, mut i: usize, skip: &[&str]) -> bool {
	if b.get(i).is_some_and(|t| t.is("top")) {
		let Some(end) = b.closing(i + 1) else {
			return false;
		};
		i = end + 1;
		if b.get(i).is_some_and(|t| t.is("percent")) {
			i += 1;
		}
	}
	if b.get(i).is_some_and(|t| skip.iter().any(|w| t.is(w))) {
		i += 1;
	}
	b.own_table(i)
}

/// After `CREATE` / `ALTER`: `TABLE #t`, or (creating) `[UNIQUE] [[NON]CLUSTERED] [COLUMNSTORE] INDEX ix ON #t` and
/// `STATISTICS s ON #t`.
fn changes_own_table(b: &Batch<'_>, mut i: usize, create: bool) -> bool {
	if b.get(i).is_some_and(|t| t.is("table")) {
		return b.own_table(i + 1);
	}
	if !create {
		return false;
	}
	while b.get(i).is_some_and(|t| {
		["unique", "clustered", "nonclustered", "columnstore"]
			.iter()
			.any(|w| t.is(w))
	}) {
		i += 1;
	}
	b.get(i).is_some_and(|t| t.is("index") || t.is("statistics"))
		&& b.get(i + 1).is_some_and(|t| t.is_name())
		&& b.get(i + 2).is_some_and(|t| t.is("on"))
		&& b.own_table(i + 3)
}

/// `DROP TABLE [IF EXISTS] #a, #b`: every name is a temporary table of this connection.
fn drops_own_tables(b: &Batch<'_>, mut i: usize) -> bool {
	if !b.get(i).is_some_and(|t| t.is("table")) {
		return false;
	}
	i += 1;
	if b.get(i).is_some_and(|t| t.is("if")) && b.get(i + 1).is_some_and(|t| t.is("exists")) {
		i += 2;
	}
	loop {
		if !(b.own_table(i) && b.get(i).is_some_and(|t| t.kind != TokenKind::Variable)) {
			return false;
		}
		if !b.get(i + 1).is_some_and(|t| t.is_punct(",")) {
			return true;
		}
		i += 2;
	}
}

/// After `RAISERROR`: `(…) WITH LOG` writes to the error log (so does anything SSMW can't read as `(…)`).
fn raiserror_logs(b: &Batch<'_>, i: usize) -> bool {
	let Some(end) = b.closing(i) else {
		return true;
	};
	let mut j = end + 1;
	if !b.get(j).is_some_and(|t| t.is("with")) {
		return false;
	}
	j += 1;
	while let Some(t) = b.get(j) {
		if t.is("log") {
			return true;
		}
		if !(t.is_punct(",") || t.is("nowait") || t.is("seterror")) {
			break;
		}
		j += 1;
	}
	false
}

/// From `i`: `[@status =] [master.sys.|sys.]proc` naming a reporting procedure — the server's own, never another
/// database's or server's — with arguments that don't make it write. `EXECUTE AS`, `EXEC (@sql)`, `EXEC @name` and
/// every other procedure are not.
fn reporting_call(b: &Batch<'_>, mut i: usize) -> bool {
	if b.get(i).is_some_and(|t| t.kind == TokenKind::Variable) && b.get(i + 1).is_some_and(|t| t.is_punct("=")) {
		i += 2;
	}
	// The name's parts; `master..sp_who` has an empty schema.
	let mut parts: Vec<String> = Vec::new();
	loop {
		match b.get(i) {
			Some(t) if matches!(t.kind, TokenKind::Word | TokenKind::QuotedIdent { terminated: true }) => {
				parts.push(t.name());
				i += 1;
			}
			_ => return false,
		}
		if !b.get(i).is_some_and(|t| t.is_punct(".")) {
			break;
		}
		i += 1;
		if b.get(i).is_some_and(|t| t.is_punct(".")) {
			parts.push(String::new());
			i += 1;
		}
	}
	let named = match parts.as_slice() {
		[name] => Some(name),
		[schema, name] if schema == "sys" => Some(name),
		[db, schema, name] if db == "master" && schema == "sys" => Some(name),
		_ => None,
	};
	let Some(name) = named.filter(|n| REPORTING_PROCEDURES.contains(&n.as_str())) else {
		return false;
	};
	let Some(&(_, positional, named)) = LIMITED_ARGUMENTS.iter().find(|(p, ..)| p == name) else {
		return true;
	};
	// The arguments, to the end of the statement (or further: more is the careful side).
	let args: Vec<Tok<'_>> = b.toks[i..].iter().copied().take_while(|t| !t.is_punct(";")).collect();
	if args.is_empty() {
		return true;
	}
	let mut depth = 0usize;
	let mut starts = vec![0];
	for (n, t) in args.iter().enumerate() {
		if t.is_punct("(") {
			depth += 1;
		} else if t.is_punct(")") {
			depth = depth.saturating_sub(1);
		} else if t.is_punct(",") && depth == 0 {
			starts.push(n + 1);
		}
	}
	let mut position = 0;
	starts.iter().all(|&s| {
		let by_name =
			args.get(s).is_some_and(|t| t.kind == TokenKind::Variable) && args.get(s + 1).is_some_and(|t| t.is_punct("="));
		if by_name {
			named.iter().any(|p| args[s].text.eq_ignore_ascii_case(p))
		} else {
			position += 1;
			position <= positional
		}
	})
}

/// After `DBCC`: a command that only reports (`SQLPERF` only without `CLEAR`).
fn reporting_dbcc(toks: &[Tok<'_>], i: usize) -> bool {
	let Some(command) = toks.get(i).filter(|t| t.kind == TokenKind::Word).map(Tok::name) else {
		return false;
	};
	if !REPORTING_DBCC.contains(&command.as_str()) {
		return false;
	}
	!(command == "sqlperf"
		&& toks[i + 1..]
			.iter()
			.take_while(|t| !t.is_punct(";"))
			.any(|t| t.text.to_ascii_lowercase().contains("clear")))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn refused(batch: &str) -> Option<String> {
		read_only(batch).err().map(|c| c.word.to_ascii_uppercase())
	}

	#[test]
	fn queries_and_session_statements_read() {
		for batch in [
			"SELECT * FROM sys.objects WHERE name LIKE 'insert%' -- DELETE everything\n/* DROP TABLE t */",
			";WITH c AS (SELECT 1 AS n) SELECT n FROM c ORDER BY n",
			"SET NOCOUNT ON; SET STATISTICS IO ON; SET TRANSACTION ISOLATION LEVEL SNAPSHOT;",
			"DECLARE @n int = (SELECT COUNT(*) FROM t); PRINT @n; IF @n > 1 BEGIN SELECT 1 END ELSE SELECT 2",
			"USE [Sales]; SELECT [update], [delete], [receive] FROM dbo.[insert]",
			"BEGIN TRAN; SELECT * FROM t WITH (NOLOCK); SAVE TRANSACTION s; ROLLBACK",
			"DECLARE c CURSOR FOR SELECT name FROM sys.tables; OPEN c; FETCH NEXT FROM c INTO @name; CLOSE c; DEALLOCATE c",
			"SELECT a.add, b.merge, conversation FROM a JOIN b ON a.id = b.id",
			"SELECT * INTO #t FROM sys.objects; INSERT INTO #t SELECT * FROM sys.objects; UPDATE #t SET name = 'x';",
			"DELETE FROM #t; DELETE #t FROM #t JOIN sys.objects o ON o.name = #t.name; TRUNCATE TABLE #t",
			"DECLARE @t TABLE (n int); INSERT @t VALUES (1); UPDATE @t SET n = 2 FROM @t; DELETE @t",
			"CREATE TABLE #t (n int); ALTER TABLE #t ADD m int; DROP TABLE IF EXISTS #t, #u",
			"SELECT * INTO [#t] FROM sys.objects; INSERT #t OUTPUT inserted.* SELECT 1",
			"EXEC sp_help 'dbo.t'; EXECUTE sys.sp_helptext N'dbo.v'; EXEC @rc = master.sys.sp_who2",
			"EXEC [sp_spaceused] N'dbo.TrueUp'; INSERT #who EXEC sp_who",
			"EXEC sp_spaceused @name; EXEC sp_spaceused @objname = N'dbo.t', @mode = 'ALL', @oneresultset = 1",
			"EXEC sp_statistics 'dbo.t'; EXEC sp_configure",
			"UPDATE #t SET n = 1 FROM #t JOIN sys.objects o ON o.name = #t.name",
			"CREATE CLUSTERED INDEX ix ON #t (n); CREATE STATISTICS s ON #t (n)",
			"DELETE TOP (10) FROM #t; INSERT TOP (5) INTO #t SELECT 1; UPDATE TOP (1) PERCENT #t SET n = 1",
			"SELECT a, log FROM dbo.t; RAISERROR ('x', 10, 1) WITH NOWAIT, SETERROR",
			"BEGIN SELECT 1 END",
			"BEGIN TRY SELECT 1 END TRY BEGIN CATCH SELECT 2 END CATCH",
			"(SELECT 1) UNION (SELECT 2)",
			"SELECT 1e, 2.5E+; SELECT * FROM a, #t WHERE a.n = #t.n",
			"SELECT sys.objects.name FROM sys.objects; SELECT * FROM Sales..Orders",
			"sp_who 1",
			"/* first */ [sp_help] 'dbo.t'",
			"EXEC sp_configure 'show advanced options'",
			"DBCC SHOW_STATISTICS ('dbo.t', ix); DBCC SQLPERF (LOGSPACE); DBCC USEROPTIONS",
			"WAITFOR DELAY '00:00:01'; RAISERROR ('x', 10, 1) WITH NOWAIT; THROW 50000, 'x', 1;",
			"SELECT * FROM OPENJSON(@j); SELECT value FROM STRING_SPLIT('a,b', ',')",
			"top: SELECT 1; GOTO top",
			"SELECT * FROM dbo.t AS x WHERE EXISTS (SELECT * FROM #t WHERE #t.n = x.n)",
		] {
			assert_eq!(read_only(batch), Ok(()), "{batch}");
		}
	}

	#[test]
	fn changes_are_refused_at_their_word() {
		for (batch, word) in [
			("INSERT INTO dbo.t VALUES (1)", "INSERT"),
			("UPDATE t SET n = 1", "UPDATE"),
			("UPDATE x SET n = 1 FROM dbo.t AS x", "UPDATE"),
			("DELETE FROM dbo.t", "DELETE"),
			("WITH c AS (SELECT * FROM t) DELETE FROM c", "DELETE"),
			("MERGE t USING s ON 1 = 1 WHEN MATCHED THEN DELETE;", "MERGE"),
			("TRUNCATE TABLE dbo.t", "TRUNCATE"),
			("SELECT * INTO dbo.copy FROM t", "INTO"),
			("SELECT * INTO ##shared FROM t", "INTO"),
			("SELECT * INTO #s.t FROM t", "INTO"),
			("DELETE #t OUTPUT deleted.* INTO dbo.log", "INTO"),
			("CREATE TABLE dbo.t (n int)", "CREATE"),
			("CREATE TABLE #s.t (n int)", "CREATE"),
			("ALTER DATABASE x SET OFFLINE", "ALTER"),
			("DROP TABLE #t, dbo.t", "DROP"),
			("DROP TABLE ##g", "DROP"),
			("GRANT SELECT ON t TO public", "GRANT"),
			("EXEC dbo.do_things", "EXEC"),
			("EXEC ('DELETE FROM t')", "EXEC"),
			("EXEC sp_executesql N'SELECT 1'", "EXEC"),
			("EXECUTE AS LOGIN = 'sa'", "EXECUTE"),
			("EXEC sp_spaceused 'dbo.t', 'true'", "EXEC"),
			("EXEC sp_spaceused @updateusage = N'TRUE'", "EXEC"),
			("DECLARE @u varchar(5) = 'true'; EXEC sp_spaceused N'dbo.t', @u", "EXEC"),
			(
				"EXEC sp_spaceused @objname = N'dbo.t', @mode = 'ALL', @oneresultset = 0, @include_total_xtp_storage = 0, @updateusage = 'true'",
				"EXEC",
			),
			("EXEC sp_configure 'xp_cmdshell', 1", "EXEC"),
			("EXEC evil.sp_help N'x'", "EXEC"),
			("EXEC linked.master.dbo.sp_who", "EXEC"),
			("sp_executesql N'DROP TABLE dbo.t'", "SP_EXECUTESQL"),
			("xp_cmdshell 'whoami'", "XP_CMDSHELL"),
			("[sys].[sp_configure] 'xp_cmdshell', 1", "[SYS]"),
			("dbo.purge_everything", "DBO"),
			("##p", "##P"),
			("DBCC CHECKDB", "DBCC"),
			("DBCC SQLPERF ('sys.dm_os_wait_stats', CLEAR)", "DBCC"),
			("DBCC FREEPROCCACHE", "DBCC"),
			("SELECT NEXT VALUE FOR dbo.seq", "NEXT"),
			("SELECT * FROM OPENQUERY(remote, 'SELECT 1')", "OPENQUERY"),
			("BACKUP DATABASE x TO DISK = 'x.bak'", "BACKUP"),
			("KILL 53", "KILL"),
			("DISABLE TRIGGER t ON dbo.x", "DISABLE"),
			("RECEIVE TOP (1) * FROM q", "RECEIVE"),
			("RECEIVE conversation_handle, message_body FROM dbo.q", "RECEIVE"),
			("WAITFOR (RECEIVE message_body FROM dbo.q), TIMEOUT 1000", "RECEIVE"),
			("END CONVERSATION @h", "CONVERSATION"),
			("BEGIN DIALOG @h FROM SERVICE s TO SERVICE 't' ON CONTRACT c", "DIALOG"),
			("SEND ON CONVERSATION @h (N'x')", "SEND"),
			("DECLARE c CURSOR FOR SELECT * FROM t FOR UPDATE", "UPDATE"),
			("DECLARE c CURSOR SCROLL_LOCKS FOR SELECT * FROM t", "SCROLL_LOCKS"),
			("UPDATE STATISTICS dbo.t", "UPDATE"),
			(
				"BEGIN TRAN; SELECT TOP 1 * FROM dbo.t WITH (TABLOCKX, HOLDLOCK)",
				"TABLOCKX",
			),
			("SELECT * FROM dbo.t WITH (UPDLOCK)", "UPDLOCK"),
			("ADD SIGNATURE TO dbo.p BY CERTIFICATE c", "ADD"),
			("ADD SENSITIVITY CLASSIFICATION TO dbo.t.c WITH (LABEL = 'x')", "ADD"),
			("RAISERROR ('x', 10, 1) WITH NOWAIT, LOG", "RAISERROR"),
			// A `#name` standing for another table.
			("UPDATE #x SET n = 2 FROM dbo.t AS #x", "UPDATE"),
			("DELETE #x FROM dbo.t #x", "DELETE"),
			("WITH #c AS (SELECT n FROM dbo.t) UPDATE #c SET n = 1", "UPDATE"),
			(
				"WITH a AS (SELECT 1 AS n), #c AS (SELECT n FROM dbo.t) DELETE FROM #c",
				"DELETE",
			),
			("INSERT INTO #c SELECT 1 FROM (SELECT n FROM dbo.t) #c", "INSERT"),
			(
				"WITH a AS (SELECT 1 AS n), #c (n) AS (SELECT n FROM dbo.t) DELETE FROM #c",
				"DELETE",
			),
			("UPDATE #x SET n = 1 FROM dbo.Output #x", "UPDATE"),
			("DELETE #x FROM dbo.Apply #x", "DELETE"),
			("UPDATE #x SET n = 1 FROM dbo.from #x", "UPDATE"),
			("UPDATE #é SET n = 1 FROM dbo.t AS #É", "UPDATE"),
		] {
			assert_eq!(refused(batch).as_deref(), Some(word), "{batch}");
		}
	}

	#[test]
	fn what_sql_server_reads_differently_is_refused() {
		for (batch, word) in [
			("\u{1}xp_cmdshell 'whoami'", "U+0001"),
			("DISABLE\u{1}TRIGGER ALL ON DATABASE", "U+0001"),
			("SELECT 1 /* \u{2} */", "U+0002"),
			("SELECT $(x)", "$(X)"),
			("SELECT 1eEXEC('DELETE FROM dbo.t')", "EXEC"),
			("SELECT 1eDELETE FROM dbo.t", "DELETE"),
			("EXEC sp_spaceused 'dbo.t', true", "EXEC"),
			("EXEC sp_spaceused 'dbo.t', [true]", "EXEC"),
			("EXEC sp_statistics 'dbo.t', @accuracy = 'E'", "EXEC"),
			("EXEC sp_set_session_context N'TenantId', 7", "EXEC"),
			("EXEC dbo.sp_helpdevice", "EXEC"),
			("EXEC master..sp_who", "EXEC"),
			("get.DeleteCustomer 42", "GET"),
			("BEGIN xp_cmdshell 'whoami' END", "XP_CMDSHELL"),
			("BEGIN CONVERSATION TIMER (@h) TIMEOUT = 1", "CONVERSATION"),
			("SET TRANSACTION ISOLATION LEVEL SERIALIZABLE", "SERIALIZABLE"),
			("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ", "REPEATABLE"),
			("SELECT * FROM t WITH (HOLDLOCK)", "HOLDLOCK"),
			("DBCC SQLPERF ('sys.dm_os_wait_stats', a, b, c, d, e, f, CLEAR)", "DBCC"),
			("ALTER TABLE #t SWITCH TO dbo.perm", "SWITCH"),
			("BEGIN TRAN m WITH MARK 'x'; COMMIT", "MARK"),
			("SELECT * FROM linked.db.dbo.t", "LINKED"),
			("SELECT * FROM [linked].db..t", "[LINKED]"),
		] {
			assert_eq!(refused(batch).as_deref(), Some(word), "{batch}");
		}
	}

	#[test]
	fn the_change_knows_its_line() {
		let batch = "SELECT 1;\n-- next\nDELETE FROM t";
		let change = read_only(batch).expect_err("refused");
		assert_eq!((change.line(batch), change.word.as_str()), (3, "DELETE"));
	}
}
