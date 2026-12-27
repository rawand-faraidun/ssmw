//! Languages: the texts in the code (`t!`, `tn!`, `n!` and the domain's messages) against the files with their
//! translations, `apps/ui/www/locales/<tag>.json`. `cargo xtask locales` adds texts that are new (untranslated: "")
//! and drops those that are gone; the check gate fails when a file isn't up to date or a placeholder got lost.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const LOCALES: &str = "apps/ui/www/locales";
/// Where `t!`, `tn!` and `n!` are used.
const SOURCES: [&str; 2] = ["apps/ui/src", "crates/ssmw-ui-kit/src"];

/// Functions of other crates whose strings are shown: the web app translates what they return with `known`.
const SHOWN: [(&str, &[&str]); 23] = [
	("crates/ssmw-domain/src/objects.rs", &["kind_label", "folder_label"]),
	(
		"crates/ssmw-domain/src/backup.rs",
		&[
			"problems",
			"version_problems",
			"edition_problems",
			"engine_problems",
			"page_problems",
			"mark_problems",
			"scope_problems",
			"managed_instance_problems",
			"label",
			"phase",
			"note",
			"warnings",
			"file_problems",
			"backup_skip_reason",
		],
	),
	("crates/ssmw-domain/src/agent.rs", &["problems"]),
	(
		"crates/ssmw-domain/src/agent_objects.rs",
		&["problems", "name_problems"],
	),
	("crates/ssmw-domain/src/credential.rs", &["problems"]),
	("crates/ssmw-domain/src/data_security.rs", &["problems"]),
	("crates/ssmw-domain/src/database.rs", &["problems", "pinned", "blocked"]),
	("crates/ssmw-domain/src/database_user.rs", &["problems"]),
	(
		"crates/ssmw-domain/src/design.rs",
		&[
			"problems",
			"parts_problems",
			"change_problems",
			"warnings",
			"set_type",
			"read",
		],
	),
	(
		"crates/ssmw-domain/src/governor.rs",
		&["pool_problems", "group_problems"],
	),
	("crates/ssmw-domain/src/linked.rs", &["problems"]),
	("crates/ssmw-domain/src/mail.rs", &["problems", "parameter_problems"]),
	("crates/ssmw-domain/src/roles.rs", &["problems", "membership_problems"]),
	("crates/ssmw-domain/src/schemas.rs", &["problems"]),
	("crates/ssmw-domain/src/permissions.rs", &["problems", "why"]),
	(
		"crates/ssmw-domain/src/security.rs",
		&["problems", "sql_problems", "mapping_problems"],
	),
	("crates/ssmw-domain/src/xevents.rs", &["problems"]),
	("crates/ssmw-scripting/src/rows.rs", &["no_rows"]),
	("crates/ssmw-scripting/src/import.rs", &["made"]),
	(
		"crates/ssmw-scripting/src/compare.rs",
		&["same_module", "compare", "sync", "change"],
	),
	("crates/ssmw-scripting/src/data.rs", &["new"]),
	(
		"crates/ssmw-tabular/src/json.rs",
		&[
			"string",
			"unicode",
			"word",
			"pass",
			"each_key",
			"each_item",
			"object",
			"read",
			"list",
		],
	),
	("crates/ssmw-showplan/src/lib.rs", &["warning_text"]),
];
/// Queries whose rows are `(order, N'Name', value)`: the names are shown.
const PROPERTIES: &str = "crates/ssmw-adapter-mssql/sql/properties";

/// One language's file.
#[derive(Debug, Serialize, Deserialize)]
struct File {
	/// The language, in English: for whoever opens the file.
	language: String,
	/// English → translation; for a text about a number, a translation per plural category of the language
	/// (`{"one": "…", "other": "…"}`) or one for all. Empty: not translated yet, shown in English.
	texts: BTreeMap<String, Value>,
}

#[derive(Debug, Default)]
struct Texts {
	/// Text → whether it is about a number.
	found: BTreeMap<String, bool>,
	/// Texts in `view!` that aren't marked: `file:line: text`.
	unmarked: Vec<String>,
}

/// Compares the files with the code; writes them up to date with `write`.
pub(crate) fn run(root: &Path, write: bool) -> Result<()> {
	let texts = collect(root)?;
	let mut problems: Vec<String> = texts
		.unmarked
		.iter()
		.map(|u| format!("not translated (use t!): {u}"))
		.collect();
	let mut tags = BTreeSet::from(["en".to_owned()]);
	for path in files_in(&root.join(LOCALES), "json")? {
		let tag = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
		let text = std::fs::read_to_string(&path)?;
		let mut file: File = serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
		let gone: Vec<String> = file
			.texts
			.keys()
			.filter(|k| !texts.found.contains_key(*k))
			.cloned()
			.collect();
		let new: Vec<&String> = texts.found.keys().filter(|k| !file.texts.contains_key(*k)).collect();
		if write {
			for text in &gone {
				println!("{tag}: gone: {text}");
			}
			file.texts.retain(|k, _| texts.found.contains_key(k));
			file
				.texts
				.extend(new.iter().map(|k| ((*k).clone(), Value::String(String::new()))));
		} else if !gone.is_empty() || !new.is_empty() {
			problems.push(format!(
				"{tag}.json: {} new and {} removed texts (run `cargo xtask locales`)",
				new.len(),
				gone.len()
			));
		}
		problems.extend(file.texts.iter().filter_map(|(english, translated)| {
			wrong(english, translated, texts.found.get(english) == Some(&true))
				.map(|why| format!("{tag}.json: {why}: {english}"))
		}));
		let sorted = json(&file)?;
		if write && sorted != text {
			std::fs::write(&path, sorted)?;
		}
		let open = file.texts.values().filter(|v| v.as_str() == Some("")).count();
		println!("{tag}: {} texts, {open} not translated", file.texts.len());
		tags.insert(tag);
	}
	let listed = languages(root)?;
	if listed != tags {
		problems.push(format!(
			"LANGUAGES in apps/ui/src/language.rs has {listed:?}, the files are {tags:?}"
		));
	}
	if problems.is_empty() {
		return Ok(());
	}
	for problem in &problems {
		eprintln!("  {problem}");
	}
	bail!("{} problem(s)", problems.len())
}

/// The file as it is kept: sorted, indented with tabs.
fn json(file: &File) -> Result<String> {
	let mut out = Vec::new();
	let tabs = serde_json::ser::PrettyFormatter::with_indent(b"\t");
	file.serialize(&mut serde_json::Serializer::with_formatter(&mut out, tabs))?;
	out.push(b'\n');
	Ok(String::from_utf8(out)?)
}

/// What is wrong with a translation: a placeholder lost or made up, or forms for a text that has none.
fn wrong(english: &str, translated: &Value, counts: bool) -> Option<String> {
	let check = |text: &str| {
		let (wants, has) = (placeholders(english), placeholders(text));
		// "One row" may well leave its number out.
		let lost = wants.iter().find(|p| !(has.contains(*p) || counts && **p == "n"));
		let odd = has.iter().find(|p| !wants.contains(*p));
		lost
			.map(|p| format!("{{{p}}} is missing"))
			.or_else(|| odd.map(|p| format!("{{{p}}} isn't in the English text")))
	};
	match translated {
		Value::String(text) if text.is_empty() => None,
		Value::String(text) => check(text),
		Value::Object(forms) if counts => {
			if !forms.contains_key("other") {
				return Some("no `other` form".to_owned());
			}
			forms.values().find_map(|form| match form {
				Value::String(text) => check(text),
				_ => Some("a form isn't text".to_owned()),
			})
		}
		_ => Some("not a text".to_owned()),
	}
}

fn placeholders(text: &str) -> BTreeSet<&str> {
	text
		.split('{')
		.skip(1)
		.filter_map(|p| p.split_once('}'))
		.map(|(name, _)| name)
		.collect()
}

fn files_in(dir: &Path, extension: &str) -> Result<Vec<PathBuf>> {
	let mut files = Vec::new();
	for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
		let path = entry?.path();
		if path.is_dir() {
			files.extend(files_in(&path, extension)?);
		} else if path.extension().is_some_and(|e| e == extension) {
			files.push(path);
		}
	}
	files.sort();
	Ok(files)
}

/// The tags in `LANGUAGES`.
fn languages(root: &Path) -> Result<BTreeSet<String>> {
	let text = std::fs::read_to_string(root.join("apps/ui/src/language.rs"))?;
	let list = text
		.split_once("const LANGUAGES")
		.and_then(|(_, rest)| rest.split_once("];"))
		.context("LANGUAGES isn't in apps/ui/src/language.rs")?
		.0;
	Ok(
		list
			.split("tag: \"")
			.skip(1)
			.filter_map(|l| l.split_once('"'))
			.map(|(tag, _)| tag.to_owned())
			.collect(),
	)
}

fn tokens(path: &Path) -> Result<Vec<TokenTree>> {
	let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
	let stream: TokenStream = text.parse().map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
	Ok(stream.into_iter().collect())
}

fn collect(root: &Path) -> Result<Texts> {
	let mut texts = Texts::default();
	for source in SOURCES {
		for path in files_in(&root.join(source), "rs")? {
			let name = path.strip_prefix(root).unwrap_or(&path).display().to_string();
			walk(&tokens(&path)?, &name, &mut texts);
		}
	}
	for (file, functions) in SHOWN {
		let file = tokens(&root.join(file))?;
		for function in functions {
			let mut strings = Vec::new();
			bodies(&file, function, &mut strings);
			// Messages are sentences; only labels may be one word.
			strings.retain(|s| s.contains(' ') || function.ends_with("label"));
			for text in strings {
				texts.found.entry(numbered(&text)).or_insert(false);
			}
		}
	}
	for path in files_in(&root.join(PROPERTIES), "sql")? {
		for line in std::fs::read_to_string(&path)?.lines() {
			if let Some((order, rest)) = line.trim().split_once(", N'")
				&& order.strip_prefix('(').is_some_and(|o| o.parse::<u32>().is_ok())
				&& let Some((name, _)) = rest.split_once('\'')
			{
				texts.found.entry(name.to_owned()).or_insert(false);
			}
		}
	}
	Ok(texts)
}

fn string(token: &TokenTree) -> Option<String> {
	let TokenTree::Literal(literal) = token else {
		return None;
	};
	syn::parse_str::<syn::LitStr>(&literal.to_string())
		.ok()
		.map(|l| l.value())
}

fn is_punct(token: Option<&TokenTree>, c: char) -> bool {
	matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

fn inside(token: &TokenTree) -> Vec<TokenTree> {
	match token {
		TokenTree::Group(g) => g.stream().into_iter().collect(),
		_ => Vec::new(),
	}
}

/// `#[cfg(test)]` at `i`: how many tokens to skip with the item after it.
fn test_item(tokens: &[TokenTree], i: usize) -> Option<usize> {
	if !is_punct(tokens.get(i), '#') || tokens.get(i + 1)?.to_string().replace(' ', "") != "[cfg(test)]" {
		return None;
	}
	let body = tokens[i..]
		.iter()
		.position(|t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace))?;
	Some(body + 1)
}

fn walk(tokens: &[TokenTree], file: &str, texts: &mut Texts) {
	let mut i = 0;
	while i < tokens.len() {
		if let Some(skip) = test_item(tokens, i) {
			i += skip;
			continue;
		}
		if let (TokenTree::Ident(name), true, Some(TokenTree::Group(_))) =
			(&tokens[i], is_punct(tokens.get(i + 1), '!'), tokens.get(i + 2))
		{
			let args = inside(&tokens[i + 2]);
			match name.to_string().as_str() {
				"t" | "n" => {
					if let Some(text) = args.first().and_then(string) {
						texts.found.entry(text).or_insert(false);
					}
				}
				"tn" => {
					// tn!(count, "one", "other", …): the last of the first two strings is the key.
					if let Some(text) = args.iter().filter_map(string).nth(1) {
						texts.found.insert(text, true);
					}
				}
				"view" => unmarked(&args, file, texts),
				_ => {}
			}
		}
		let token = &tokens[i];
		walk(&inside(token), file, texts);
		i += 1;
	}
}

/// Attributes whose text is read or heard.
const READ: [&str; 4] = ["title", "label", "placeholder", "alt"];

/// Texts written right into the markup: words in quotes, as a child or in an attribute people read.
fn unmarked(markup: &[TokenTree], file: &str, texts: &mut Texts) {
	for (i, token) in markup.iter().enumerate() {
		let Some(text) = string(token) else { continue };
		if !has_words(&text) || in_code(&markup[..i]) {
			continue;
		}
		let is_value = i > 0 && is_punct(markup.get(i - 1), '=');
		let attribute = i.checked_sub(2).map(|a| markup[a].to_string()).unwrap_or_default();
		// `aria-label`'s last word is `label`; `class="…"` and the like aren't read.
		if !is_value || READ.contains(&attribute.as_str()) {
			texts
				.unmarked
				.push(format!("{file}:{}: {text}", token.span().start().line));
		}
	}
}

/// Names and samples that are the same in every language.
const NAMES: [&str; 4] = ["SSMW", "SQL Server", "UnitPrice", "dbo"];

/// Whether there is something to translate: a word of three letters that isn't a name or in capitals.
fn has_words(text: &str) -> bool {
	!NAMES.contains(&text.trim())
		&& text
			.split(|c: char| !c.is_ascii_alphabetic())
			.any(|w| w.len() > 2 && w.chars().skip(1).any(|c| c.is_ascii_lowercase()))
}

/// Whether the last tag still open is one for code or keys.
fn in_code(before: &[TokenTree]) -> bool {
	let mut open: Vec<String> = Vec::new();
	for i in 0..before.len() {
		if !is_punct(before.get(i), '<') {
			continue;
		}
		if is_punct(before.get(i + 1), '/') {
			open.pop();
		} else if let Some(TokenTree::Ident(name)) = before.get(i + 1) {
			let name = name.to_string();
			// Void and self-closing elements hold nothing.
			let end = before[i..]
				.iter()
				.position(|t| is_punct(Some(t), '>'))
				.map_or(before.len(), |e| i + e);
			if !is_punct(before.get(end.wrapping_sub(1)), '/') {
				open.push(name);
			}
		}
	}
	open.iter().any(|t| matches!(t.as_str(), "code" | "kbd" | "pre"))
}

/// The strings people read in the bodies of the functions called `name`, except in tests.
fn bodies(tokens: &[TokenTree], name: &str, out: &mut Vec<String>) {
	let mut i = 0;
	while i < tokens.len() {
		if let Some(skip) = test_item(tokens, i) {
			i += skip;
			continue;
		}
		if tokens[i].to_string() == "fn"
			&& tokens.get(i + 1).is_some_and(|n| n.to_string() == name)
			&& let Some(body) = tokens[i..]
				.iter()
				.find(|t| matches!(t, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace))
		{
			strings(&inside(body), out);
		}
		bodies(&inside(&tokens[i]), name, out);
		i += 1;
	}
}

fn strings(tokens: &[TokenTree], out: &mut Vec<String>) {
	for (i, token) in tokens.iter().enumerate() {
		// Compared with, or looked for: not shown.
		let compared = i > 0 && is_punct(tokens.get(i - 1), '=') && is_punct(tokens.get(i.wrapping_sub(2)), '=');
		let pattern = is_punct(tokens.get(i + 1), '=') && is_punct(tokens.get(i + 2), '>');
		if let Some(text) = string(token)
			&& !compared
			&& !pattern
			&& has_words(&text)
		{
			out.push(text);
		}
		strings(&inside(token), out);
	}
}

/// `{}` as `{0}`, `{1}`, and formats (`{n:.1}`) without them, as `known` looks for them.
fn numbered(text: &str) -> String {
	let mut parts = text.split('{');
	let mut out = parts.next().unwrap_or_default().to_owned();
	let mut next = 0;
	for part in parts {
		let (name, rest) = part.split_once('}').unwrap_or((part, ""));
		let name = name.split(':').next().unwrap_or_default();
		if name.is_empty() {
			out.extend(["{", &next.to_string(), "}", rest]);
			next += 1;
		} else {
			out.extend(["{", name, "}", rest]);
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn texts(code: &str) -> Texts {
		let tokens: Vec<TokenTree> = code.parse::<TokenStream>().expect("Rust code").into_iter().collect();
		let mut texts = Texts::default();
		walk(&tokens, "a.rs", &mut texts);
		texts
	}

	#[test]
	fn texts_are_found_wherever_they_are() {
		let found = texts(
			r#"
			const A: &str = n!("File");
			fn a() {
				view! { <p title=t!("Say \"hi\"")>{t!("{n} of {m}", n = 1, m = t!("all"))} {tn!(x, "{n} row", "{n} rows")}</p> }
			}
			#[cfg(test)]
			mod tests { fn b() { t!("Only a test"); } }
			"#,
		);
		let keys: Vec<(&str, bool)> = found.found.iter().map(|(k, n)| (k.as_str(), *n)).collect();
		assert_eq!(
			keys,
			[
				("File", false),
				("Say \"hi\"", false),
				("all", false),
				("{n} of {m}", false),
				("{n} rows", true)
			]
		);
		assert_eq!(found.unmarked, Vec::<String>::new());
	}

	#[test]
	fn bare_words_in_markup_are_reported() {
		let found = texts(
			r#"view! { <p class="big one" aria-label="Close it">"Hello there" <kbd>"Alt Enter"</kbd> <br/> " · " "KB"</p> }"#,
		);
		assert_eq!(found.unmarked, ["a.rs:1: Close it", "a.rs:1: Hello there"]);
	}

	#[test]
	fn placeholders_must_survive() {
		let wrong = |english, translated: Value, counts| wrong(english, &translated, counts);
		assert_eq!(wrong("Open {name}", "{name} بکەرەوە".into(), false), None);
		assert_eq!(wrong("Open {name}", "".into(), false), None);
		assert_eq!(
			wrong("Open {name}", "بکەرەوە".into(), false).expect("a problem"),
			"{name} is missing"
		);
		assert!(wrong("Open", "{0}".into(), false).is_some());
		let forms = serde_json::json!({ "one": "یەک ڕیز", "other": "{n} ڕیز" });
		assert_eq!(wrong("{n} rows", forms.clone(), true), None);
		assert!(wrong("Open", forms, false).is_some());
	}

	#[test]
	fn messages_of_other_crates_are_keyed_as_they_are_filled() {
		assert_eq!(numbered("{}: {} of {n:.1}"), "{0}: {1} of {n}");
		let tokens: Vec<TokenTree> =
			r#"impl A { fn problems(&self) { if x == "FULL or not" { out.push(format!("No {} here", 1)); } } }"#
				.parse::<TokenStream>()
				.expect("Rust code")
				.into_iter()
				.collect();
		let mut out = Vec::new();
		bodies(&tokens, "problems", &mut out);
		assert_eq!(out, ["No {} here"]);
	}
}
