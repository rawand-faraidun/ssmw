//! Rows on their way to the grid: collected into batches, encoded into a frame, and read back.

use divan::counter::ItemsCount;
use divan::{Bencher, black_box};
use ssmw_domain::query::{QueryEvent, RowBatch, Value};

const ROWS: i64 = 1000;

fn main() {
	divan::main();
}

/// A row as tables have them: numbers, texts, a date, some NULLs.
fn rows() -> Vec<Vec<Value>> {
	(0..ROWS)
		.map(|n| {
			vec![
				Value::Int(n),
				Value::Text(format!("Customer {n}")),
				Value::Text("2026-12-24 17:30:00.000".into()),
				if n % 3 == 0 { Value::Null } else { Value::Float(1.25) },
				Value::Bool(n % 2 == 0),
				Value::Text("کڕیاری ژمارە".into()),
			]
		})
		.collect()
}

fn batch(rows: &[Vec<Value>]) -> RowBatch {
	let mut batch = RowBatch::new(rows[0].len());
	for row in rows {
		batch.push(row);
	}
	batch
}

#[divan::bench]
fn collect(bencher: Bencher<'_, '_>) {
	let rows = rows();
	bencher
		.counter(ItemsCount::new(rows.len()))
		.bench_local(|| batch(black_box(&rows)));
}

#[divan::bench]
fn encode(bencher: Bencher<'_, '_>) {
	let event = QueryEvent::Rows(batch(&rows()));
	bencher
		.counter(ItemsCount::new(usize::try_from(ROWS).expect("fits")))
		.bench_local(|| ssmw_protocol::encode(black_box(&event)).expect("encoded"));
}

#[divan::bench]
fn decode(bencher: Bencher<'_, '_>) {
	let bytes = ssmw_protocol::encode(&QueryEvent::Rows(batch(&rows()))).expect("encoded");
	bencher
		.counter(ItemsCount::new(usize::try_from(ROWS).expect("fits")))
		.bench_local(|| ssmw_protocol::decode::<QueryEvent>(black_box(&bytes)).expect("decoded"));
}
