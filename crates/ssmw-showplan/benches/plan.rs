//! Reading an execution plan: as it comes, and one with as many statements as a long procedure has.

use divan::counter::BytesCount;
use divan::{Bencher, black_box};

const PLAN: &str = include_str!("../../../tests/fixtures/plans/actual-join-aggregate.sqlplan");

fn main() {
	divan::main();
}

/// The plan with its statement `times` over.
fn long(times: usize) -> String {
	let from = PLAN.find("<StmtSimple").expect("a statement");
	let end = "</StmtSimple>";
	let to = PLAN.rfind(end).expect("its end") + end.len();
	format!("{}{}{}", &PLAN[..from], PLAN[from..to].repeat(times), &PLAN[to..])
}

#[divan::bench(args = [1, 100])]
fn parse(bencher: Bencher<'_, '_>, statements: usize) {
	let xml = long(statements);
	assert_eq!(ssmw_showplan::parse(&xml).expect("a plan").statements.len(), statements);
	bencher
		.counter(BytesCount::of_str(&xml))
		.bench_local(|| ssmw_showplan::parse(black_box(&xml)).expect("a plan"));
}
