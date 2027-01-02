//! Lexes and splits arbitrary text in both modes; any panic is a bug.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ssmw_tsql::{SplitMode, SplitOptions, split_batches, tokenize};

fuzz_target!(|src: &str| {
	let end = tokenize(src).map(|t| t.span.end).last().unwrap_or(0);
	assert_eq!(end, src.len());
	for mode in [SplitMode::Plain, SplitMode::Sqlcmd] {
		let options = SplitOptions { mode, ..SplitOptions::default() };
		if let Ok(batches) = split_batches(src, &options) {
			for b in batches {
				assert!(b.span.end <= src.len());
			}
		}
	}
});
