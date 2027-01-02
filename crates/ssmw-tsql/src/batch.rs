//! Splits a script into batches the way `sqlcmd` and SSMS do.
//!
//! - The separator (`GO` by default, case-insensitive) must be alone on its line, optionally followed by a repeat
//!   count and a `--` comment: `GO`, `go 5`, `GO -- done`. Anything else after it is an error, like SSMS's
//!   "Incorrect syntax was encountered while parsing GO".
//! - Lines inside block comments, strings and quoted identifiers are never separators or directives.
//! - In SQLCMD mode, `:setvar`, `:on error`, `:exit`, `:quit` and `:reset` are understood and `$(var)` is replaced
//!   everywhere (also in strings and comments, as `sqlcmd` does). Commands that would touch files, run programs or
//!   open other connections (`:r`, `:out`, `:connect`, `!!`, …) are refused.
//!
//! Directive lines are kept as empty lines so line numbers inside each batch match the editor.

use std::ops::Range;

use crate::lexer::{Lexer, Token, TokenKind, tokenize};

/// Whether SQLCMD commands and variables are recognized.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SplitMode {
	#[default]
	Plain,
	Sqlcmd,
}

/// What to do when a batch fails (`:on error`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OnError {
	/// Report the error and run the next batch (the default, like SSMS).
	#[default]
	Ignore,
	/// Stop the script.
	Exit,
}

/// How to split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitOptions {
	pub mode: SplitMode,
	/// Batch separator word (SSMS option "Batch separator"); ASCII letters, compared case-insensitively.
	pub separator: String,
	/// Predefined SQLCMD variables (name, value); names compare case-insensitively.
	pub variables: Vec<(String, String)>,
}

impl Default for SplitOptions {
	fn default() -> Self {
		Self {
			mode: SplitMode::Plain,
			separator: "GO".to_owned(),
			variables: Vec::new(),
		}
	}
}

/// One batch to send to SQL Server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
	/// The text to send (SQLCMD variables already replaced).
	pub text: String,
	/// Zero-based line in the script where `text` starts; SQL Server's line `n` is script line `start_line + n - 1`.
	pub start_line: usize,
	/// Byte range of the batch in the script (before variable replacement).
	pub span: Range<usize>,
	/// `GO n` runs the batch `n` times.
	pub repeat: u32,
	/// `:on error` in effect for this batch.
	pub on_error: OnError,
}

/// Why a script can't be split. Lines are zero-based; `Display` shows them one-based like the editor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SplitError {
	#[error("line {}: incorrect syntax after {separator} (only a repeat count and a -- comment may follow it)", line + 1)]
	InvalidSeparator { line: usize, separator: String },
	#[error("line {}: the scripting variable `{name}` is not defined", line + 1)]
	UndefinedVariable { line: usize, name: String },
	#[error("line {}: `{command}` isn't available in SSMW", line + 1)]
	CommandNotAllowed { line: usize, command: String },
	#[error("line {}: {message}", line + 1)]
	InvalidCommand { line: usize, message: String },
}

impl SplitError {
	/// Zero-based script line the error is on.
	pub const fn line(&self) -> usize {
		match self {
			Self::InvalidSeparator { line, .. }
			| Self::UndefinedVariable { line, .. }
			| Self::CommandNotAllowed { line, .. }
			| Self::InvalidCommand { line, .. } => *line,
		}
	}
}

/// SQLCMD commands refused because they reach outside the query window (files, programs, other servers) or have no
/// meaning in a browser.
const REFUSED: [&str; 11] = [
	"r",
	"out",
	"error",
	"perftrace",
	"connect",
	"ed",
	"serverlist",
	"help",
	"list",
	"listvar",
	"xml",
];

/// Splits `script` into batches. Batches holding only whitespace and comments are dropped.
pub fn split_batches(script: &str, options: &SplitOptions) -> Result<Vec<Batch>, SplitError> {
	Splitter::new(script, options).run()
}

struct Splitter<'a> {
	src: &'a str,
	options: &'a SplitOptions,
	variables: Vec<(String, String)>,
	on_error: OnError,
	batches: Vec<Batch>,
	/// Current batch: text, first line, byte offset of its start.
	text: String,
	start_line: usize,
	start: usize,
}

/// Byte offset of every line start.
fn line_starts(src: &str) -> Vec<usize> {
	let mut starts: Vec<usize> = std::iter::once(0)
		.chain(src.match_indices('\n').map(|(i, _)| i + 1))
		.collect();
	if starts.len() > 1 && starts.last() == Some(&src.len()) {
		starts.pop();
	}
	starts
}

/// Walks the tokens alongside the lines to tell whether a line starts inside a multi-line comment, string or quoted
/// identifier. Restarted after SQLCMD command lines, which aren't T-SQL.
struct Cursor<'a> {
	src: &'a str,
	base: usize,
	lexer: Lexer<'a>,
	current: Option<Token>,
}

impl<'a> Cursor<'a> {
	fn new(src: &'a str, from: usize) -> Self {
		let mut lexer = tokenize(&src[from..]);
		let current = lexer.next();
		Self {
			src,
			base: from,
			lexer,
			current,
		}
	}

	fn restart(&mut self, from: usize) {
		*self = Self::new(self.src, from);
	}

	/// Whether `offset` (a line start at or after the last restart) lies inside a multi-line token.
	fn inside(&mut self, offset: usize) -> bool {
		let at = offset - self.base;
		while self.current.as_ref().is_some_and(|t| t.span.end <= at) {
			self.current = self.lexer.next();
		}
		self.current.as_ref().is_some_and(|t| {
			t.span.start < at
				&& matches!(
					t.kind,
					TokenKind::BlockComment { .. } | TokenKind::String { .. } | TokenKind::QuotedIdent { .. }
				)
		})
	}
}

/// The line without its line break.
fn line_text(src: &str, start: usize) -> &str {
	let rest = &src[start..];
	let end = rest.find('\n').unwrap_or(rest.len());
	rest[..end].strip_suffix('\r').unwrap_or(&rest[..end])
}

impl<'a> Splitter<'a> {
	fn new(src: &'a str, options: &'a SplitOptions) -> Self {
		Self {
			src,
			options,
			variables: options.variables.clone(),
			on_error: OnError::Ignore,
			batches: Vec::new(),
			text: String::new(),
			start_line: 0,
			start: 0,
		}
	}

	fn run(mut self) -> Result<Vec<Batch>, SplitError> {
		let sqlcmd = self.options.mode == SplitMode::Sqlcmd;
		let starts = line_starts(self.src);
		let mut cursor = Cursor::new(self.src, 0);
		for (n, &offset) in starts.iter().enumerate() {
			let line = line_text(self.src, offset);
			let full_end = starts.get(n + 1).copied().unwrap_or(self.src.len());
			let trimmed = line.trim_start();
			if !cursor.inside(offset) {
				if let Some(repeat) = self.separator(trimmed, n)? {
					self.finish(offset, repeat);
					self.begin(n + 1, full_end);
					continue;
				}
				if sqlcmd && (trimmed.starts_with(':') || trimmed.starts_with("!!")) {
					cursor.restart(full_end);
					match self.command(trimmed, n)? {
						Flow::Continue => {
							// Keep the line count: the directive becomes an empty line.
							self.text.push_str(&self.src[offset + line.len()..full_end]);
							continue;
						}
						Flow::Reset => {
							self.begin(n + 1, full_end);
							continue;
						}
						Flow::Stop { run_current } => {
							if run_current {
								self.finish(offset, 1);
							}
							return Ok(self.batches);
						}
					}
				}
			}
			let raw = &self.src[offset..full_end];
			if sqlcmd {
				let replaced = self.substitute(raw, n)?;
				self.text.push_str(&replaced);
			} else {
				self.text.push_str(raw);
			}
		}
		self.finish(self.src.len(), 1);
		Ok(self.batches)
	}

	/// `Some(repeat)` when the line is a separator.
	fn separator(&self, trimmed: &str, line: usize) -> Result<Option<u32>, SplitError> {
		let sep = self.options.separator.as_str();
		let Some(head) = trimmed.get(..sep.len()) else {
			return Ok(None);
		};
		if sep.is_empty() || !head.eq_ignore_ascii_case(sep) {
			return Ok(None);
		}
		let tail = &trimmed[sep.len()..];
		if tail.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$')) {
			return Ok(None);
		}
		let invalid = || SplitError::InvalidSeparator {
			line,
			separator: sep.to_owned(),
		};
		let tail = tail.trim_start();
		let digits = tail.find(|c: char| !c.is_ascii_digit()).unwrap_or(tail.len());
		let repeat = if digits == 0 {
			1
		} else {
			match tail[..digits].parse::<u32>() {
				Ok(n) if (1..=i32::MAX.unsigned_abs()).contains(&n) => n,
				_ => return Err(invalid()),
			}
		};
		let rest = tail[digits..].trim();
		if rest.is_empty() || rest.starts_with("--") {
			Ok(Some(repeat))
		} else {
			Err(invalid())
		}
	}

	fn command(&mut self, trimmed: &str, line: usize) -> Result<Flow, SplitError> {
		if trimmed.starts_with("!!") {
			return Err(SplitError::CommandNotAllowed {
				line,
				command: "!!".into(),
			});
		}
		let body = &trimmed[1..];
		let name_len = body.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(body.len());
		let name = body[..name_len].to_ascii_lowercase();
		let args = body[name_len..].trim();
		let invalid = |message: &str| SplitError::InvalidCommand {
			line,
			message: message.to_owned(),
		};
		match name.as_str() {
			"setvar" => {
				self.setvar(args).map_err(|m| invalid(&m))?;
				Ok(Flow::Continue)
			}
			"on" => {
				let mut words = args.split_whitespace();
				let action = match (words.next(), words.next(), words.next()) {
					(Some(e), Some(a), None) if e.eq_ignore_ascii_case("error") => a.to_ascii_lowercase(),
					_ => return Err(invalid("expected `:on error exit` or `:on error ignore`")),
				};
				self.on_error = match action.as_str() {
					"exit" => OnError::Exit,
					"ignore" => OnError::Ignore,
					_ => return Err(invalid("expected `:on error exit` or `:on error ignore`")),
				};
				Ok(Flow::Continue)
			}
			"exit" if args.is_empty() => Ok(Flow::Stop { run_current: false }),
			"exit" if args.replace(char::is_whitespace, "") == "()" => Ok(Flow::Stop { run_current: true }),
			"exit" => Err(invalid("`:exit(query)` isn't supported; use `:exit` or `:exit()`")),
			"quit" => Ok(Flow::Stop { run_current: false }),
			"reset" => Ok(Flow::Reset),
			"" => Err(invalid("expected a SQLCMD command after `:`")),
			n if REFUSED.contains(&n) => Err(SplitError::CommandNotAllowed {
				line,
				command: format!(":{n}"),
			}),
			n => Err(invalid(&format!("unknown SQLCMD command `:{n}`"))),
		}
	}

	/// `:setvar name value` (value bare or `"quoted"` with `""` escapes); without a value the variable is removed.
	fn setvar(&mut self, args: &str) -> Result<(), String> {
		let name_end = args.find(char::is_whitespace).unwrap_or(args.len());
		let name = &args[..name_end];
		if name.is_empty() || name.contains(['"', '\'', '$', '(', ')']) {
			return Err("expected `:setvar name value`".into());
		}
		let raw = args[name_end..].trim();
		self.variables.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
		if raw.is_empty() {
			return Ok(());
		}
		let value = if let Some(quoted) = raw.strip_prefix('"') {
			let mut value = String::new();
			let mut chars = quoted.chars().peekable();
			loop {
				match chars.next() {
					None => return Err("the value's closing `\"` is missing".into()),
					Some('"') if chars.peek() == Some(&'"') => {
						chars.next();
						value.push('"');
					}
					Some('"') => break,
					Some(c) => value.push(c),
				}
			}
			if chars.any(|c| !c.is_whitespace()) {
				return Err("unexpected text after the quoted value".into());
			}
			value
		} else if raw.contains(char::is_whitespace) {
			return Err("values with spaces must be in double quotes".into());
		} else {
			raw.to_owned()
		};
		self.variables.push((name.to_owned(), value));
		Ok(())
	}

	/// Replaces `$(name)` in a line.
	fn substitute(&self, raw: &str, line: usize) -> Result<String, SplitError> {
		let mut out = String::with_capacity(raw.len());
		let mut rest = raw;
		while let Some(i) = rest.find("$(") {
			out.push_str(&rest[..i]);
			let after = &rest[i + 2..];
			let Some(close) = after.find(')') else {
				out.push_str(&rest[i..]);
				return Ok(out);
			};
			let name = &after[..close];
			let value = self
				.variables
				.iter()
				.find(|(n, _)| n.eq_ignore_ascii_case(name))
				.map(|(_, v)| v.as_str())
				.ok_or_else(|| SplitError::UndefinedVariable {
					line,
					name: name.to_owned(),
				})?;
			out.push_str(value);
			rest = &after[close + 1..];
		}
		out.push_str(rest);
		Ok(out)
	}

	fn begin(&mut self, line: usize, offset: usize) {
		self.text.clear();
		self.start_line = line;
		self.start = offset;
	}

	/// Ends the current batch where the separator line begins.
	fn finish(&mut self, end: usize, repeat: u32) {
		// The line break before the separator belongs to neither batch; drop it from the span and the text alike.
		let mut text = std::mem::take(&mut self.text);
		let mut span_end = end.max(self.start);
		if self.src[self.start..span_end].ends_with('\n') {
			span_end -= 1;
			text.pop();
			if self.src[self.start..span_end].ends_with('\r') {
				span_end -= 1;
				text.pop();
			}
		}
		if tokenize(&text).all(|t| t.kind.is_trivia()) {
			return;
		}
		self.batches.push(Batch {
			text,
			start_line: self.start_line,
			span: self.start..span_end,
			repeat,
			on_error: self.on_error,
		});
	}
}

enum Flow {
	Continue,
	Reset,
	Stop { run_current: bool },
}

#[cfg(test)]
mod tests {
	use super::*;

	fn plain(src: &str) -> Vec<Batch> {
		split_batches(src, &SplitOptions::default()).expect("split")
	}

	fn sqlcmd(src: &str) -> Result<Vec<Batch>, SplitError> {
		split_batches(
			src,
			&SplitOptions {
				mode: SplitMode::Sqlcmd,
				..SplitOptions::default()
			},
		)
	}

	fn texts(batches: &[Batch]) -> Vec<&str> {
		batches.iter().map(|b| b.text.as_str()).collect()
	}

	#[test]
	fn splits_on_go_lines() {
		let src = "SELECT 1\nGO\nSELECT 2;\nSELECT 3\n  go 3  -- thrice\nPRINT 'x'";
		let b = plain(src);
		assert_eq!(texts(&b), vec!["SELECT 1", "SELECT 2;\nSELECT 3", "PRINT 'x'"]);
		assert_eq!(b.iter().map(|b| b.start_line).collect::<Vec<_>>(), vec![0, 2, 5]);
		assert_eq!(b.iter().map(|b| b.repeat).collect::<Vec<_>>(), vec![1, 3, 1]);
		for batch in &b {
			assert_eq!(&src[batch.span.clone()], batch.text);
		}
	}

	#[test]
	fn crlf_and_trailing_separator() {
		let b = plain("SELECT 1\r\nGO\r\nSELECT 2\r\nGO\r\n");
		assert_eq!(texts(&b), vec!["SELECT 1", "SELECT 2"]);
		assert_eq!(b[1].start_line, 2);
	}

	#[test]
	fn go_inside_comments_strings_and_identifiers_is_text() {
		let src = "SELECT 'a\nGO\nb'\n/*\nGO\n*/\nSELECT [x\nGO\ny]\n-- GO\nSELECT 1 AS GOTO_\nGOTO done";
		assert_eq!(plain(src).len(), 1);
	}

	#[test]
	fn empty_batches_are_dropped() {
		assert_eq!(plain("GO\n  \nGO\n-- only a comment\nGO 2\n/* x */"), []);
	}

	#[test]
	fn bad_separator_lines_are_errors() {
		for bad in [
			"SELECT 1\nGO;",
			"GO 0",
			"GO x",
			"GO 1 2",
			"GO /* c */",
			"GO 99999999999",
		] {
			assert!(
				matches!(
					split_batches(bad, &SplitOptions::default()),
					Err(SplitError::InvalidSeparator { .. })
				),
				"{bad}"
			);
		}
	}

	#[test]
	fn custom_separator() {
		let options = SplitOptions {
			separator: "RUN".into(),
			..SplitOptions::default()
		};
		let b = split_batches("SELECT 1\nrun\nSELECT 2\nGO", &options).expect("split");
		assert_eq!(texts(&b), vec!["SELECT 1", "SELECT 2\nGO"]);
	}

	#[test]
	fn sqlcmd_variables_and_commands() {
		let src = ":setvar Db \"My \"\"DB\"\"\"\nUSE [$(Db)];\n:on error exit\nGO\n:setvar Db\nSELECT 1";
		let b = sqlcmd(src).expect("split");
		assert_eq!(texts(&b), vec!["\nUSE [My \"DB\"];\n", "\nSELECT 1"]);
		assert_eq!(b[0].on_error, OnError::Exit);
		assert_eq!(b[0].start_line, 0);
		let err = sqlcmd(":setvar x 1\n:setvar x\nSELECT $(x)").expect_err("unset");
		assert_eq!(
			err,
			SplitError::UndefinedVariable {
				line: 2,
				name: "x".into()
			}
		);
		assert_eq!(err.to_string(), "line 3: the scripting variable `x` is not defined");
	}

	#[test]
	fn predefined_variables_ignore_case() {
		let options = SplitOptions {
			mode: SplitMode::Sqlcmd,
			variables: vec![("SQLCMDSERVER".into(), "sql01".into())],
			..SplitOptions::default()
		};
		let b = split_batches("PRINT '$(sqlcmdserver)'", &options).expect("split");
		assert_eq!(b[0].text, "PRINT 'sql01'");
	}

	#[test]
	fn plain_mode_leaves_sqlcmd_syntax_alone() {
		let b = plain(":setvar x 1\nSELECT '$(x)'");
		assert_eq!(b[0].text, ":setvar x 1\nSELECT '$(x)'");
	}

	#[test]
	fn exit_quit_and_reset() {
		assert_eq!(sqlcmd("SELECT 1\n:exit\nSELECT 2").expect("split"), []);
		assert_eq!(
			texts(&sqlcmd("SELECT 1\n:EXIT()\nSELECT 2").expect("split")),
			vec!["SELECT 1"]
		);
		assert_eq!(
			texts(&sqlcmd("SELECT 1\nGO\nSELECT 2\n:quit").expect("split")),
			vec!["SELECT 1"]
		);
		let b = sqlcmd("SELECT 1\n:reset\nSELECT 2").expect("split");
		assert_eq!(texts(&b), vec!["SELECT 2"]);
		assert_eq!(b[0].start_line, 2);
	}

	#[test]
	fn dangerous_commands_are_refused() {
		for cmd in [
			":r other.sql",
			":out file.txt",
			":connect sql02",
			"!! dir",
			":ERROR x",
			":Ed",
		] {
			assert!(
				matches!(sqlcmd(cmd), Err(SplitError::CommandNotAllowed { .. })),
				"{cmd}"
			);
		}
		assert!(matches!(sqlcmd(":frobnicate"), Err(SplitError::InvalidCommand { .. })));
		assert!(matches!(
			sqlcmd(":exit(SELECT 1)"),
			Err(SplitError::InvalidCommand { .. })
		));
		// `::fn` style syntax and `:` inside strings are not commands.
		assert_eq!(sqlcmd("SELECT 'a\n:r x'").expect("split").len(), 1);
	}

	#[test]
	fn command_lines_do_not_confuse_the_lexer() {
		let b = sqlcmd(":setvar who it's\nSELECT '$(who)'\nGO\nSELECT 2").expect("split");
		assert_eq!(texts(&b), vec!["\nSELECT 'it's'", "SELECT 2"]);
	}

	#[test]
	fn on_error_needs_a_valid_action() {
		assert!(sqlcmd(":on error stop").is_err());
		assert!(sqlcmd(":on error").is_err());
		assert_eq!(
			sqlcmd(":ON ERROR IGNORE\nSELECT 1").expect("ok")[0].on_error,
			OnError::Ignore
		);
	}
}
