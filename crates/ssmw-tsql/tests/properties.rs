//! Property tests: the lexer and the batch splitter accept any input without panicking and keep their invariants.

use proptest::prelude::*;
use ssmw_domain::metadata::{DatabaseMetadata, DbColumn, DbObject, ObjectType};
use ssmw_tsql::{SplitMode, SplitOptions, split_batches, tokenize};

/// Text that hits the interesting paths: quotes, brackets, comments, separators, SQLCMD syntax, line breaks.
fn sqlish() -> impl Strategy<Value = String> {
	proptest::collection::vec(
		prop_oneof![
			Just("GO".to_owned()),
			Just("go 2".to_owned()),
			Just(":setvar v 1".to_owned()),
			Just("$(v)".to_owned()),
			Just(":r x".to_owned()),
			Just("/*".to_owned()),
			Just("*/".to_owned()),
			Just("--".to_owned()),
			Just(" FROM ".to_owned()),
			Just("sales.".to_owned()),
			Just(" AS o ".to_owned()),
			Just("o.".to_owned()),
			Just("EXEC ".to_owned()),
			"[a-zA-Z0-9 '\"\\[\\]\\-/*@#$().,;:=<>!N\\t]{0,12}",
			Just("\n".to_owned()),
			Just("\r\n".to_owned()),
		],
		0..40,
	)
	.prop_map(|parts| parts.concat())
}

fn metadata() -> DatabaseMetadata {
	DatabaseMetadata {
		database: "db".into(),
		schemas: vec!["dbo".into(), "sales".into()],
		objects: vec![DbObject {
			schema: "sales".into(),
			name: "Order".into(),
			kind: ObjectType::Table,
			columns: vec![DbColumn {
				name: "Id".into(),
				type_name: "int".into(),
				nullable: false,
			}],
			parameters: vec![],
		}],
		truncated: false,
		version: String::new(),
		databases: Vec::new(),
	}
}

fn line_of(src: &str, offset: usize) -> usize {
	src[..offset].matches('\n').count()
}

proptest! {
	#![proptest_config(ProptestConfig::with_cases(std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).unwrap_or(2_000)))]

	#[test]
	fn the_read_only_check_takes_anything(src in prop_oneof![any::<String>(), sqlish()]) {
		if let Err(change) = ssmw_tsql::readonly::read_only(&src) {
			prop_assert!(src[change.at..].starts_with(&change.word));
			prop_assert!(change.line(&src) >= 1);
		}
	}

	#[test]
	fn tokens_cover_the_input_exactly(src in prop_oneof![any::<String>(), sqlish()]) {
		let mut at = 0;
		for token in tokenize(&src) {
			prop_assert_eq!(token.span.start, at);
			prop_assert!(token.span.end > token.span.start);
			at = token.span.end;
		}
		prop_assert_eq!(at, src.len());
	}

	#[test]
	fn plain_batches_are_slices_of_the_script(src in prop_oneof![any::<String>(), sqlish()]) {
		if let Ok(batches) = split_batches(&src, &SplitOptions::default()) {
			let mut previous_end = 0;
			for b in &batches {
				prop_assert_eq!(&src[b.span.clone()], b.text.as_str());
				prop_assert!(b.span.start >= previous_end);
				prop_assert_eq!(b.start_line, line_of(&src, b.span.start));
				prop_assert!(b.repeat >= 1);
				previous_end = b.span.end;
			}
		}
	}

	#[test]
	fn sqlcmd_mode_never_panics_and_keeps_line_counts(src in sqlish()) {
		let options = SplitOptions { mode: SplitMode::Sqlcmd, ..SplitOptions::default() };
		if let Ok(batches) = split_batches(&src, &options) {
			for b in &batches {
				// `$(v)` is a one-line value, so replacing variables and blanking commands keeps line numbers.
				prop_assert_eq!(b.text.matches('\n').count(), src[b.span.clone()].matches('\n').count());
			}
		}
	}

	#[test]
	fn completion_never_panics_and_stays_in_range(src in prop_oneof![any::<String>(), sqlish()], at in 0usize..400) {
		let meta = metadata();
		let cursor = at.min(src.len());
		let c = ssmw_tsql::complete::complete(&src, cursor, &meta);
		if !c.items.is_empty() {
			prop_assert!(c.from <= cursor && src.is_char_boundary(c.from));
		}
		prop_assert!(c.items.len() <= ssmw_tsql::complete::MAX_ITEMS);
	}

	#[test]
	fn formatting_keeps_the_tokens_and_is_stable(src in sqlish()) {
		let options = ssmw_tsql::format::FormatOptions::default();
		let formatted = ssmw_tsql::format::format(&src, &options);
		let significant = |text: &str| -> Vec<(ssmw_tsql::TokenKind, String)> {
			tokenize(text)
				.filter(|t| !t.kind.is_trivia() || matches!(t.kind, ssmw_tsql::TokenKind::LineComment | ssmw_tsql::TokenKind::BlockComment { .. }))
				.filter(|t| t.kind != ssmw_tsql::TokenKind::Whitespace)
				.map(|t| {
					// Trailing spaces in a `--` comment may go.
					let s = t.text(text).to_ascii_uppercase();
					let s = if t.kind == ssmw_tsql::TokenKind::LineComment { s.trim_end().to_owned() } else { s };
					(t.kind, s)
				})
				.collect()
		};
		prop_assert_eq!(significant(&formatted), significant(&src), "formatted: {:?}", formatted);
		prop_assert_eq!(ssmw_tsql::format::format(&formatted, &options), formatted.clone());
	}

	#[test]
	fn joining_with_go_round_trips(statements in proptest::collection::vec("SELECT [a-z0-9 ,]{1,20}", 1..8)) {
		let script = statements.join("\nGO\n");
		let batches = split_batches(&script, &SplitOptions::default()).expect("valid script");
		let texts: Vec<&str> = batches.iter().map(|b| b.text.as_str()).collect();
		prop_assert_eq!(texts, statements.iter().map(String::as_str).collect::<Vec<_>>());
	}
}
