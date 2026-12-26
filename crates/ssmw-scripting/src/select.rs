//! "Select Top N Rows" and "Script as SELECT" for tables and views.

use ssmw_tsql::{QuoteError, quote_ident};

/// `SELECT TOP (n) <columns> FROM [db].[schema].[name];` with every name quoted. Without columns, `*`.
/// `top = None` scripts a plain `SELECT` (Script as SELECT).
pub fn select_rows(
	database: Option<&str>,
	schema: &str,
	name: &str,
	columns: &[String],
	top: Option<u32>,
) -> Result<String, QuoteError> {
	let mut target = String::new();
	if let Some(db) = database {
		target.push_str(&quote_ident(db)?);
		target.push('.');
	}
	target.push_str(&quote_ident(schema)?);
	target.push('.');
	target.push_str(&quote_ident(name)?);
	let list = if columns.is_empty() {
		"*".to_owned()
	} else {
		columns
			.iter()
			.map(|c| quote_ident(c))
			.collect::<Result<Vec<_>, _>>()?
			.join(",\n\t")
	};
	let head = match top {
		Some(n) => format!(
			"-- First {n} rows of {}\nSELECT TOP ({n}) ",
			ssmw_tsql::comment_text(&target)
		),
		None => "SELECT ".to_owned(),
	};
	Ok(format!("{head}{list}\nFROM {target};\n"))
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_name_cannot_leave_the_comment() {
		let script = select_rows(None, "dbo", "x\nSELECT 'INJECTED';--\nGO\n", &["a".into()], Some(5)).expect("script");
		let first = script.lines().next().unwrap_or_default();
		assert!(
			first.starts_with("-- First 5 rows of") && first.contains("INJECTED"),
			"{script}"
		);
		let batches = ssmw_tsql::split_batches(&script, &ssmw_tsql::SplitOptions::default()).expect("batches");
		assert_eq!(batches.len(), 1, "{script}");
	}

	#[test]
	fn top_n_lists_quoted_columns() {
		let columns = vec!["CustomerId".to_owned(), "Order Count".to_owned(), "a]b".to_owned()];
		assert_eq!(
			select_rows(Some("Shop"), "sales", "Customer", &columns, Some(1000)).expect("script"),
			"-- First 1000 rows of [Shop].[sales].[Customer]\nSELECT TOP (1000) [CustomerId],\n\t[Order Count],\n\t[a]]b]\nFROM [Shop].[sales].[Customer];\n"
		);
	}

	#[test]
	fn plain_select_and_star() {
		assert_eq!(
			select_rows(None, "dbo", "v", &[], None).expect("script"),
			"SELECT *\nFROM [dbo].[v];\n"
		);
		assert!(select_rows(None, "", "v", &[], None).is_err());
	}
}
