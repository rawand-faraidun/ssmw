//! What runs over the whole script while someone types, on scripts of a hundred and of ten thousand lines.

use divan::counter::BytesCount;
use divan::{Bencher, black_box};
use ssmw_domain::metadata::{DatabaseMetadata, DbColumn, DbObject, ObjectType};
use ssmw_tsql::SplitOptions;
use ssmw_tsql::format::FormatOptions;

const PART: &str = "-- Orders of a customer /* nested */\nSELECT o.OrderId, o.[Order Date], SUM(l.Quantity * l.UnitPrice) AS Total\n\
	FROM sales.[Order] AS o\n\tJOIN sales.OrderLine AS l ON l.OrderId = o.OrderId\nWHERE o.Status IN (N'open', N'it''s late')\n\
	\tAND o.CustomerId = @customer /* a comment */\nGROUP BY o.OrderId, o.[Order Date]\nHAVING SUM(l.Quantity) > 1.5e2;\nGO\n\n";

fn main() {
	divan::main();
}

fn script(lines: usize) -> String {
	PART.repeat(lines / 10)
}

/// A database with `tables` tables of ten columns.
fn database(tables: usize) -> DatabaseMetadata {
	DatabaseMetadata {
		database: "Shop".into(),
		schemas: vec!["dbo".into(), "sales".into()],
		objects: (0..tables)
			.map(|t| DbObject {
				schema: "sales".into(),
				name: format!("Table{t}"),
				kind: ObjectType::Table,
				columns: (0..10)
					.map(|c| DbColumn {
						name: format!("Column{c}"),
						type_name: "int".into(),
						nullable: true,
					})
					.collect(),
				parameters: Vec::new(),
			})
			.collect(),
		..DatabaseMetadata::default()
	}
}

#[divan::bench(args = [100, 10_000])]
fn lex(bencher: Bencher<'_, '_>, lines: usize) {
	let sql = script(lines);
	bencher
		.counter(BytesCount::of_str(&sql))
		.bench_local(|| ssmw_tsql::tokenize(black_box(&sql)).count());
}

#[divan::bench(args = [100, 10_000])]
fn split(bencher: Bencher<'_, '_>, lines: usize) {
	let sql = script(lines);
	let options = SplitOptions::default();
	bencher
		.counter(BytesCount::of_str(&sql))
		.bench_local(|| ssmw_tsql::split_batches(black_box(&sql), &options).expect("batches"));
}

#[divan::bench(args = [100, 10_000])]
fn format(bencher: Bencher<'_, '_>, lines: usize) {
	let sql = script(lines);
	let options = FormatOptions::default();
	bencher
		.counter(BytesCount::of_str(&sql))
		.bench_local(|| ssmw_tsql::format::format(black_box(&sql), &options));
}

/// Completion at the end of a script, in a database with many tables.
#[divan::bench(args = [100, 10_000])]
fn complete(bencher: Bencher<'_, '_>, lines: usize) {
	let sql = script(lines) + "SELECT * FROM Tab";
	let database = database(5000);
	bencher.bench_local(|| ssmw_tsql::complete::complete(black_box(&sql), sql.len(), &database));
}
