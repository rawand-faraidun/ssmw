//! Reading for these pages: a database's outline, what its parts are, and rows, without a query window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use futures_channel::oneshot;
use leptos::task::spawn_local;
use ssmw_domain::metadata::{ScriptAction, TableDefinition};
use ssmw_domain::objects::{ObjectKind, ObjectRef};
use ssmw_domain::outline::{Outline, Part, PartKind};
use ssmw_domain::query::{ExecBatch, QueryEvent, QueryOptions};
use ssmw_protocol::{ConnectionId, ExplorerCall, QueryCall, QueryId, Reply};
use ssmw_scripting::whole::Fetched;

use crate::connection::Api;

/// Parts that are read at the same time.
const AT_ONCE: usize = 4;

/// Stops a piece of work: the user wants no more of it, or left the page.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stop {
	stopped: Arc<AtomicBool>,
	/// The script that runs now (0: none).
	running: Arc<AtomicU32>,
}

impl Stop {
	pub(crate) fn stop(&self, api: Api) {
		self.stopped.store(true, Ordering::Relaxed);
		let running = self.running.swap(0, Ordering::Relaxed);
		if running != 0 {
			api.cancel(running);
		}
	}

	pub(crate) fn is_stopped(&self) -> bool {
		self.stopped.load(Ordering::Relaxed)
	}
}

fn unexpected() -> String {
	t!("unexpected reply").to_owned()
}

pub(crate) async fn outline(api: Api, connection: ConnectionId, database: String) -> Result<Outline, String> {
	match api.call(ExplorerCall::Outline { connection, database }).await {
		Ok(Reply::Outline(p)) => p.open().map_err(|_| unexpected()),
		Ok(_) => Err(unexpected()),
		Err(e) => Err(e.message),
	}
}

/// Everything about a table.
pub(crate) async fn table(
	api: Api,
	connection: ConnectionId,
	database: &str,
	schema: &str,
	name: &str,
) -> Result<TableDefinition, String> {
	let node = ObjectRef {
		kind: ObjectKind::Table,
		database: Some(database.to_owned()),
		schema: Some(schema.to_owned()),
		name: Some(name.to_owned()),
		child: None,
		object_id: None,
	};
	match part(api, connection, node, PartKind::Table).await {
		Fetched::Table(table) => Ok(*table),
		Fetched::Failed(why) => Err(why),
		_ => Err(unexpected()),
	}
}

/// Everything about one part.
async fn part(api: Api, connection: ConnectionId, node: ObjectRef, kind: PartKind) -> Fetched {
	let gone = || Fetched::Failed(t!("it isn't there any more").to_owned());
	let reply = if kind == PartKind::Table {
		api.call(ExplorerCall::TableDefinition { connection, node }).await
	} else if kind.is_module() {
		api.call(ExplorerCall::Definition { connection, node }).await
	} else {
		let action = ScriptAction::Create;
		api
			.call(ExplorerCall::ScriptObject {
				connection,
				node,
				action,
			})
			.await
	};
	match reply {
		Ok(Reply::TableDefinition(Some(table))) => Fetched::Table(table),
		Ok(Reply::Definition(Some(module))) => Fetched::Module(module),
		Ok(Reply::ObjectScript(text)) => Fetched::Script(text),
		Ok(Reply::TableDefinition(None) | Reply::Definition(None)) => gone(),
		Ok(_) => Fetched::Failed(unexpected()),
		Err(e) => Fetched::Failed(e.message),
	}
}

/// Reads the parts, a few at a time, and hands them over in their order. `false`: stopped.
pub(crate) async fn parts(
	api: Api,
	connection: ConnectionId,
	database: &str,
	list: &[(usize, Part)],
	stop: &Stop,
	mut each: impl FnMut(usize, Fetched),
) -> bool {
	for some in list.chunks(AT_ONCE) {
		if stop.is_stopped() {
			return false;
		}
		let waiting: Vec<_> = some
			.iter()
			.map(|(index, p)| {
				let (tx, rx) = oneshot::channel();
				if let Some(node) = p.reference(database) {
					let kind = p.kind;
					spawn_local(async move {
						let _ = tx.send(part(api, connection, node, kind).await);
					});
				} else {
					let _ = tx.send(Fetched::Known);
				}
				(*index, rx)
			})
			.collect();
		for (index, rx) in waiting {
			// Leaving the page cancels the reads.
			let Ok(fetched) = rx.await else { return false };
			each(index, fetched);
		}
	}
	!stop.is_stopped()
}

/// A connection of its own to read rows with; its scripts aren't in the user's history.
pub(crate) struct Reader {
	api: Api,
	query: QueryId,
	lost: Cell<bool>,
}

impl Reader {
	pub(crate) async fn open(api: Api, connection: ConnectionId, database: &str) -> Result<Self, String> {
		let call = QueryCall::Open {
			connection,
			database: Some(database.to_owned()),
			quiet: true,
		};
		let query = match api.call(call).await {
			Ok(Reply::QueryOpened { query, .. }) => query,
			Ok(_) => return Err(unexpected()),
			Err(e) => return Err(e.message),
		};
		let reader = Self {
			api,
			query,
			lost: Cell::new(false),
		};
		// Long values whole.
		let options = QueryOptions {
			textsize: i32::MAX.unsigned_abs(),
			..QueryOptions::default()
		};
		match api.call(QueryCall::SetOptions { query, options }).await {
			Ok(_) => Ok(reader),
			Err(e) => {
				reader.close().await;
				Err(e.message)
			}
		}
	}

	/// Runs one batch and hands over what comes. Fails with the server's first error, or when it gives fewer rows than
	/// there are.
	pub(crate) async fn run(&self, sql: &str, stop: &Stop, on: impl Fn(QueryEvent) + 'static) -> Result<(), String> {
		let failed = Rc::new(RefCell::new(None::<String>));
		let cut = Rc::new(Cell::new(false));
		let events = {
			let (failed, cut) = (failed.clone(), cut.clone());
			move |event: QueryEvent| {
				match &event {
					QueryEvent::Message(m) if m.class > 10 => {
						failed.borrow_mut().get_or_insert_with(|| m.text.clone());
					}
					QueryEvent::ResultEnd { truncated: true, .. } => cut.set(true),
					_ => {}
				}
				on(event);
			}
		};
		let call = QueryCall::Execute {
			query: self.query,
			batches: vec![ExecBatch {
				text: sql.to_owned(),
				start_line: 0,
				repeat: 1,
				stop_on_error: true,
				always: false,
			}],
			max_rows: u64::MAX,
		};
		let running = stop.running.clone();
		let reply = self
			.api
			.stream(call, Rc::new(events), move |id| running.store(id, Ordering::Relaxed))
			.await;
		stop.running.store(0, Ordering::Relaxed);
		if let Err(e) = reply {
			self.lost.set(true);
			return Err(e.message);
		}
		if let Some(why) = failed.borrow_mut().take() {
			return Err(why);
		}
		if cut.get() {
			return Err(t!("it has more rows than this SSMW reads at once (SSMW_MAX_ROWS)").to_owned());
		}
		Ok(())
	}

	/// The last run failed as a whole, not because of what is in the script.
	pub(crate) fn is_lost(&self) -> bool {
		self.lost.get()
	}

	/// The first number of the first row.
	pub(crate) async fn number(&self, sql: &str, stop: &Stop) -> Result<Option<i64>, String> {
		let found = Rc::new(Cell::new(None));
		let on = {
			let found = found.clone();
			move |event: QueryEvent| {
				if let QueryEvent::Rows(rows) = event
					&& !rows.is_empty()
					&& found.get().is_none()
					&& let ssmw_domain::query::Cell::Int(n) = rows.cell(0, 0)
				{
					found.set(Some(n));
				}
			}
		};
		self.run(sql, stop, on).await?;
		Ok(found.get())
	}

	pub(crate) async fn close(self) {
		let _ = self.api.call(QueryCall::Close { query: self.query }).await;
	}
}
