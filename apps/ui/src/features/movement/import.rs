//! Import Data: a CSV or JSON file or a workbook into a table that is there, or into a new one made for it.

use std::cell::RefCell;
use std::collections::HashSet;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::design::{TYPES, TypeSize};
use ssmw_domain::metadata::TableDefinition;
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::outline::PartKind;
use ssmw_protocol::ConnectionId;
use ssmw_scripting::import::{Import, Target};
use ssmw_tabular::csv::SEPARATORS;
use ssmw_tabular::kinds::{DateOrder, Group, Reading};
use ssmw_ui_kit::{icon, known, use_confirm};

use super::form::{Progress, progress_view, radio};
use super::loading::{End, Field, Job, Refused, load, refused_csv};
use super::reader::{Stop, outline, table as read_table};
use super::source::{Contents, ENCODINGS, FileKind, How, Source};
use crate::connection::use_link;
use crate::features::backup::file_picker::size_text;
use crate::features::explorer::tree::ExplorerReload;
use crate::features::query::results::thousands;
use crate::features::query::table_export::file_name;
use crate::workspace::{confirm_change, use_open_servers};

/// Refused rows on show; the file has all of them.
const SHOWN: usize = 100;
/// More refused rows than this are no accident.
const MOST_REFUSED: usize = 10_000;

/// A column of a table that is made.
#[derive(Debug, Clone, PartialEq, Eq)]
struct NewColumn {
	name: String,
	type_text: String,
	/// What SSMW took from the values.
	guessed: String,
	nullable: bool,
	used: bool,
}

/// A table that is there: what its columns are, and which column of the file each gets.
#[derive(Debug, Clone, PartialEq)]
struct There {
	targets: Vec<(Target, String, bool)>,
	from: Vec<Option<usize>>,
}

/// What is to be done, once it is clear.
struct Plan {
	import: Import,
	fields: Vec<Field>,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ended {
	text: String,
	good: bool,
	refused: Vec<Refused>,
}

/// Names that people write differently and mean the same: `Customer Id`, `customer_id`.
fn alike(name: &str) -> String {
	let letters = name.chars().filter(|c| c.is_alphanumeric());
	letters.flat_map(char::to_lowercase).collect()
}

/// The columns of a table that can get values, with those of the file whose names fit.
fn there(table: &TableDefinition, names: &[String]) -> There {
	let targets: Vec<(Target, String, bool)> = table
		.columns
		.iter()
		.filter_map(|c| {
			let target = Target::of(c)?;
			let needed = !target.nullable && !target.identity;
			Some((target, c.type_text(), needed))
		})
		.collect();
	let mut free: HashSet<usize> = (0..names.len()).collect();
	let from = targets
		.iter()
		.map(|(t, ..)| {
			let exact = (0..names.len()).find(|i| free.contains(i) && names[*i].eq_ignore_ascii_case(&t.name));
			let found = exact.or_else(|| {
				(0..names.len()).find(|i| free.contains(i) && !alike(&t.name).is_empty() && alike(&names[*i]) == alike(&t.name))
			});
			if let Some(i) = found {
				free.remove(&i);
			}
			found
		})
		.collect();
	There { targets, from }
}

/// The columns of a new table for a file. Those SSMW guessed follow `order` and `decimal`; what the user typed stays.
fn new_columns(
	contents: &Contents,
	order: Option<DateOrder>,
	decimal: Option<char>,
	before: Option<&[NewColumn]>,
) -> Vec<NewColumn> {
	let all = contents.names.iter().zip(&contents.guesses).enumerate();
	all
		.map(|(i, (name, guess))| {
			let guessed = guess.finish(order, decimal).0.sql();
			match before.and_then(|b| b.get(i)) {
				Some(old) => NewColumn {
					type_text: if old.type_text == old.guessed {
						guessed.clone()
					} else {
						old.type_text.clone()
					},
					guessed,
					..old.clone()
				},
				None => NewColumn {
					name: name.clone(),
					type_text: guessed.clone(),
					guessed,
					nullable: true,
					used: true,
				},
			}
		})
		.collect()
}

/// `customers 2026.csv` as the name of a table.
fn table_name(file: &str) -> String {
	let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).trim();
	let name: String = stem.chars().filter(|c| !c.is_control()).take(120).collect();
	if name.is_empty() { "Import".to_owned() } else { name }
}

/// The plan for a new table. Fails with what is wrong.
fn plan_new(schema: &str, table: &str, columns: &[NewColumn], readings: &[Reading]) -> Result<Plan, String> {
	let table = table.trim();
	if table.is_empty() || schema.is_empty() {
		return Err(t!("The new table needs a name.").to_owned());
	}
	let mut names = HashSet::new();
	let mut targets = Vec::new();
	let mut fields = Vec::new();
	for (from, column) in columns.iter().enumerate().filter(|(_, c)| c.used) {
		let name = column.name.trim();
		if name.is_empty() {
			return Err(t!("Column {0} needs a name.", 0 = from + 1));
		}
		if !names.insert(name.to_lowercase()) {
			return Err(t!("Two columns are called {0}.", 0 = name));
		}
		let target =
			Target::made(name, &column.type_text, column.nullable).map_err(|why| format!("{name}: {}", known(&why)))?;
		fields.push(Field::new(
			from,
			&target.type_name,
			readings.get(from).copied().unwrap_or_default(),
		));
		targets.push(target);
	}
	if targets.is_empty() {
		return Err(t!("Tick at least one column.").to_owned());
	}
	Ok(Plan {
		import: Import {
			schema: schema.to_owned(),
			table: table.to_owned(),
			create: true,
			replace: false,
			columns: targets,
			json: true,
		},
		fields,
	})
}

/// The plan for a table that is there.
fn plan_there(schema: &str, table: &str, there: &There, readings: &[Reading], replace: bool) -> Result<Plan, String> {
	let mut targets = Vec::new();
	let mut fields = Vec::new();
	for ((target, _, needed), from) in there.targets.iter().zip(&there.from) {
		let Some(from) = *from else {
			if *needed {
				return Err(t!(
					"{0} needs a value: choose a column of the file for it.",
					0 = target.name
				));
			}
			continue;
		};
		fields.push(Field::new(
			from,
			&target.type_name,
			readings.get(from).copied().unwrap_or_default(),
		));
		targets.push(target.clone());
	}
	if targets.is_empty() {
		return Err(t!("Choose at least one column of the file.").to_owned());
	}
	Ok(Plan {
		import: Import {
			schema: schema.to_owned(),
			table: table.to_owned(),
			create: false,
			replace,
			columns: targets,
			json: true,
		},
		fields,
	})
}

fn separator_label(c: char) -> String {
	match c {
		',' => t!("Comma").to_owned(),
		';' => t!("Semicolon").to_owned(),
		'\t' => t!("Tab").to_owned(),
		'|' => t!("Vertical bar").to_owned(),
		c => c.to_string(),
	}
}

fn check(label: &'static str, get: impl Fn() -> bool + Send + 'static, set: impl Fn(bool) + 'static) -> impl IntoView {
	view! {
		<label class="check">
			<input type="checkbox" prop:checked=get on:change=move |ev| set(event_target_checked(&ev)) />
			{label}
		</label>
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(super) fn ImportPage(connection: ConnectionId, database: String, table: Option<(String, String)>) -> impl IntoView {
	let api = use_link();
	let open = use_open_servers();
	let confirm = use_confirm();
	let reload = use_context::<ExplorerReload>();
	let database = StoredValue::new(database);

	let source = StoredValue::new_local(None::<Source>);
	let how = RwSignal::new(None::<How>);
	let contents = RwSignal::new(None::<Contents>);
	let problem = RwSignal::new(None::<String>);
	let progress = RwSignal::new(None::<Progress>);
	let stop = StoredValue::new(Stop::default());
	let ended = RwSignal::new(None::<Ended>);

	let order = RwSignal::new(None::<DateOrder>);
	let decimal = RwSignal::new(None::<char>);
	let empty_is_null = RwSignal::new(true);
	let replace = RwSignal::new(false);
	let allowed = RwSignal::new(0_usize);

	// The tables and schemas of the database.
	let tables = RwSignal::new(Vec::<(String, String)>::new());
	let schemas = RwSignal::new(vec!["dbo".to_owned()]);
	let create = RwSignal::new(table.is_none());
	let chosen = RwSignal::new(table);
	let definition = RwSignal::new(None::<Result<TableDefinition, String>>);
	let to = RwSignal::new(None::<There>);
	let new_schema = RwSignal::new("dbo".to_owned());
	let new_name = RwSignal::new(String::new());
	let columns = RwSignal::new(Vec::<NewColumn>::new());
	// Bumped when the columns are others: their rows are drawn again.
	let version = RwSignal::new(0_u32);

	on_cleanup(move || {
		let _ = stop.try_with_value(|s| s.stop(api));
	});
	let load_tables = move || {
		spawn_local(async move {
			let Ok(o) = outline(api, connection, database.get_value()).await else {
				return;
			};
			let of = |kind: PartKind| o.parts.iter().filter(move |p| p.kind == kind);
			let found = of(PartKind::Table).filter_map(|p| Some((p.schema.clone()?, p.name.clone())));
			let _ = tables.try_set(found.collect());
			let mut names: Vec<String> = of(PartKind::Schema).map(|p| p.name.clone()).collect();
			names.push("dbo".to_owned());
			names.sort_by_key(|n| n.to_lowercase());
			names.dedup();
			let _ = schemas.try_set(names);
		});
	};
	load_tables();

	let fit = move || {
		let names = contents.with_untracked(|c| c.as_ref().map(|c| c.names.clone()).unwrap_or_default());
		to.set(definition.with_untracked(|d| d.as_ref().and_then(|d| d.as_ref().ok()).map(|d| there(d, &names))));
		version.update(|v| *v += 1);
	};
	let read_definition = move || {
		definition.set(None);
		to.set(None);
		let Some((schema, name)) = chosen.get_untracked() else {
			return;
		};
		spawn_local(async move {
			let read = read_table(api, connection, &database.get_value(), &schema, &name).await;
			// Another one was chosen meanwhile.
			if chosen.try_get_untracked().flatten() == Some((schema, name)) {
				definition.set(Some(read));
				fit();
			}
		});
	};
	read_definition();

	// Reads the file once, whole: only then the types are sure.
	let look = move || {
		let (Some(file), Some(is)) = (source.get_value(), how.get_untracked()) else {
			return;
		};
		stop.with_value(|s| s.stop(api));
		let fresh = Stop::default();
		stop.set_value(fresh.clone());
		contents.set(None);
		problem.set(None);
		ended.set(None);
		let percent = move |part: f64| {
			#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a share")]
			let _ = progress.try_set(Some(Progress {
				what: t!("Reading the file").to_owned(),
				done: (part * 100.0) as u64,
				total: 100,
			}));
		};
		percent(0.0);
		spawn_local(async move {
			let read = file.look(&is, &fresh, percent).await;
			if fresh.is_stopped() {
				return;
			}
			progress.set(None);
			match read {
				Ok(c) => {
					columns.set(new_columns(&c, order.get_untracked(), decimal.get_untracked(), None));
					contents.set(Some(c));
					fit();
				}
				Err(why) => problem.set(Some(why)),
			}
		});
	};
	let choose = move |ev: web_sys::Event| {
		let input: web_sys::HtmlInputElement = event_target(&ev);
		let Some(file) = input.files().and_then(|f| f.get(0)) else {
			return;
		};
		input.set_value("");
		stop.with_value(|s| s.stop(api));
		how.set(None);
		contents.set(None);
		ended.set(None);
		problem.set(None);
		new_name.set(table_name(&file.name()));
		spawn_local(async move {
			match Source::open(file).await {
				Ok((file, is)) => {
					if how.try_set(Some(is)).is_none() {
						source.set_value(Some(file));
						look();
					}
				}
				Err(why) => {
					let _ = problem.try_set(Some(known(&why)));
				}
			}
		});
	};
	let change = move |with: &dyn Fn(&mut How)| {
		how.update(|h| {
			if let Some(h) = h {
				with(h);
			}
		});
		look();
	};
	let types_again = move || {
		contents.with_untracked(|c| {
			if let Some(c) = c {
				let now = new_columns(
					c,
					order.get_untracked(),
					decimal.get_untracked(),
					Some(&columns.get_untracked()),
				);
				columns.set(now);
			}
		});
	};

	let plan = move || -> Result<Plan, String> {
		let readings: Vec<Reading> = contents.with(|c| {
			let guesses = c.as_ref().map(|c| c.guesses.as_slice()).unwrap_or_default();
			guesses.iter().map(|g| g.finish(order.get(), decimal.get()).1).collect()
		});
		if contents.with(|c| c.as_ref().is_none_or(|c| c.rows == 0)) {
			return Err(t!("The file has no rows.").to_owned());
		}
		if create.get() {
			let (schema, name) = (new_schema.get(), new_name.get());
			let same = |t: &(String, String)| t.0 == schema && t.1.eq_ignore_ascii_case(name.trim());
			if tables.with(|t| t.iter().any(same)) {
				return Err(t!(
					"There is a table {0} already: choose it as an existing table, or another name.",
					0 = format!("{schema}.{}", name.trim())
				));
			}
			return columns.with(|c| plan_new(&schema, &name, c, &readings));
		}
		let Some((schema, name)) = chosen.get() else {
			return Err(t!("Choose a table.").to_owned());
		};
		to.with(|to| match to {
			Some(to) => plan_there(&schema, &name, to, &readings, replace.get()),
			None => Err(t!("Loading…").to_owned()),
		})
	};

	let run = move || {
		let (Some(file), Some(is)) = (source.get_value(), how.get_untracked()) else {
			return;
		};
		let Ok(Plan { import, fields }) = untrack(plan) else {
			return;
		};
		let fresh = Stop::default();
		stop.set_value(fresh.clone());
		ended.set(None);
		let into = format!("{}.{}", import.schema, import.table);
		let (created, all) = (
			import.create,
			contents.with_untracked(|c| c.as_ref().map_or(0, |c| c.rows)),
		);
		let step = move |what: String, done: u64, total: u64| {
			let _ = progress.try_set(Some(Progress { what, done, total }));
		};
		step(t!("Importing rows").to_owned(), 0, all);
		let job = Job {
			api,
			connection,
			database: database.get_value(),
			source: file,
			how: is,
			import,
			fields,
			empty_is_null: empty_is_null.get_untracked(),
			allowed: allowed.get_untracked(),
			stop: fresh,
		};
		spawn_local(async move {
			let refused = RefCell::new(Vec::new());
			let end = load(
				&job,
				&refused,
				|done, _| step(t!("Importing rows").to_owned(), done, all),
				|| step(t!("Moving the rows into the table").to_owned(), all, 0),
			)
			.await;
			// The page is gone.
			if progress.try_set(None).is_some() {
				return;
			}
			let good = matches!(end, Ok(End::Imported(_)));
			let text = match end {
				Ok(End::Imported(rows)) => t!("Rows imported into {0}: {1}.", 0 = into, 1 = thousands(rows)),
				Ok(End::Stopped) => t!("Stopped: nothing was imported.").to_owned(),
				Ok(End::TooManyRefused) => t!("Nothing was imported: SQL Server refuses rows of the file.").to_owned(),
				Err(why) => known(&why),
			};
			ended.set(Some(Ended {
				text,
				good,
				refused: refused.into_inner(),
			}));
			if good && created {
				load_tables();
			}
			// The table, or its number of rows.
			if good && let Some(reload) = reload {
				reload.folder(connection, ObjectKind::TablesFolder);
			}
		});
	};
	let start = move |_| {
		let replaces = !create.get_untracked() && replace.get_untracked();
		let into = if create.get_untracked() {
			format!("{}.{}", new_schema.get_untracked(), new_name.get_untracked().trim())
		} else {
			chosen
				.get_untracked()
				.map(|(s, n)| format!("{s}.{n}"))
				.unwrap_or_default()
		};
		let question = if replaces {
			t!("Delete all rows of {0} and import those of the file?", 0 = into)
		} else {
			t!("Import the rows of the file into {0}?", 0 = into)
		};
		confirm_change(confirm, open, connection, &question, t!("Import"), replaces, run);
	};

	let busy = move || progress.with(Option::is_some);
	let kind = Memo::new(move |_| how.with(|h| h.as_ref().map(|h| h.kind)));
	let is_text = move || kind.get() == Some(FileKind::Text);
	let dialect = move |c: char| how.with(|h| h.as_ref().is_some_and(|h| h.dialect.separator == c));

	let file = move || {
		let about = move || {
			how.with(|_| ());
			source.with_value(|s| {
				s.as_ref().map(|s| {
					#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a file's size")]
					let size = size_text(s.size() as u64);
					view! {
						<span>
							<bdi>{s.name()}</bdi>
							" "
							<span class="hint">{size}</span>
						</span>
					}
				})
			})
		};
		let options = move || {
			let encoding = move || {
				let options = ENCODINGS
					.map(|(value, label)| {
						view! {
							<option value=value selected=move || how.with(|h| h.as_ref().is_some_and(|h| h.encoding == value))>
								{label}
							</option>
						}
					})
					.collect_view();
				view! {
					<label>
						{t!("Encoding")}
						<select on:change=move |ev| {
							let value = event_target_value(&ev);
							if let Some((e, _)) = ENCODINGS.iter().find(|(e, _)| *e == value) {
								change(&|h| h.encoding = e);
							}
						}>{options}</select>
					</label>
				}
			};
			let separator = move || {
				let other = Memo::new(move |_| {
					how
						.with(|h| h.as_ref().map(|h| h.dialect.separator))
						.filter(|c| !SEPARATORS.contains(c))
				});
				let options = SEPARATORS
					.map(|c| {
						view! {
							<option value=c.to_string() selected=move || dialect(c)>
								{separator_label(c)}
							</option>
						}
					})
					.collect_view();
				view! {
					<label>
						{t!("Separator")}
						<select on:change=move |ev| {
							let c = event_target_value(&ev).chars().next().unwrap_or(' ');
							change(&|h| h.dialect.separator = c);
						}>
							{options} <option value=" " selected=move || other.get().is_some()>
								{t!("Other…")}
							</option>
						</select>
					</label>
					<Show when=move || other.get().is_some()>
						<label>
							{t!("Its sign")}
							<input
								class="one-sign"
								type="text"
								maxlength="1"
								prop:value=move || other.get().map(String::from)
								on:change=move |ev| {
									if let Some(c) = event_target_value(&ev).chars().next().filter(|c| !matches!(c, '"' | '\n' | '\r')) {
										change(&|h| h.dialect.separator = c);
									}
								}
							/>
						</label>
					</Show>
					<label>
						{t!("Text is in")}
						<select on:change=move |ev| {
							let quote = event_target_value(&ev).chars().next();
							change(&|h| h.dialect.quote = quote);
						}>
							{[(Some('"'), "\"…\""), (Some('\''), "'…'"), (None, t!("nothing"))]
								.map(|(c, label)| {
									view! {
										<option
											value=c.map(String::from).unwrap_or_default()
											selected=move || how.with(|h| h.as_ref().is_some_and(|h| h.dialect.quote == c))
										>
											{label}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				}
			};
			let sheet = move || {
				let names = source.with_value(|s| s.as_ref().map(Source::sheets).unwrap_or_default());
				let options = names
					.into_iter()
					.enumerate()
					.map(|(i, name)| {
						view! {
							<option value=i.to_string() selected=move || how.with(|h| h.as_ref().is_some_and(|h| h.sheet == i))>
								{name}
							</option>
						}
					})
					.collect_view();
				view! {
					<label>
						{t!("Sheet")}
						<select on:change=move |ev| {
							let at = event_target_value(&ev).parse().unwrap_or(0);
							change(&|h| h.sheet = at);
						}>{options}</select>
					</label>
				}
			};
			view! {
				<div class="import-options">
					<Show when=move || kind.get() == Some(FileKind::Workbook)>{sheet}</Show>
					<Show when=move || kind.get() != Some(FileKind::Workbook)>{encoding}</Show>
					<Show when=is_text>{separator}</Show>
				</div>
				<div class="checks">
					<Show when=move || {
						kind.get() != Some(FileKind::Json)
					}>
						{check(
							t!("The first row has the names of the columns"),
							move || how.with(|h| h.as_ref().is_some_and(|h| h.header)),
							move |on| change(&|h| h.header = on),
						)}
					</Show>
					<Show when=is_text>
						{check(
							t!("The word NULL means no value"),
							move || how.with(|h| h.as_ref().is_some_and(|h| h.null_word)),
							move |on| change(&|h| h.null_word = on),
						)}
					</Show>
					{check(t!("Empty text means no value"), move || empty_is_null.get(), move |on| empty_is_null.set(on))}
				</div>
			}
		};
		view! {
			<fieldset class="card" disabled=busy>
				<legend>{t!("File")}</legend>
				<div class="list-tools">
					<label class="button-like">
						{icon("file-input")} {t!("Choose a file…")}
						<input
							type="file"
							class="visually-hidden"
							accept=".csv,.tsv,.txt,.tab,.json,.jsonl,.ndjson,.xlsx,.xlsm"
							on:change=choose
						/>
					</label>
					{about}
				</div>
				<Show
					when=move || kind.get().is_some()
					fallback=|| view! { <p class="hint">{t!("CSV and other text with separators, JSON, Excel (.xlsx).")}</p> }
				>
					{options}
				</Show>
			</fieldset>
		}
	};

	let preview = move || {
		contents.with(|c| {
			c.as_ref().map(|c| {
				let count = c.names.len();
				let head = c
					.names
					.iter()
					.map(|n| view! { <th scope="col">{n.clone()}</th> })
					.collect_view();
				let rows = c
					.first
					.iter()
					.map(|row| {
						let cells = (0..count)
							.map(|i| match row.fields.get(i).and_then(Option::as_deref) {
								Some(v) => {
									let short: String = v.chars().take(80).collect();
									view! { <td dir="auto">{short}</td> }.into_any()
								}
								None => view! { <td class="hint">"NULL"</td> }.into_any(),
							})
							.collect_view();
						view! {
							<tr>
								<td class="num hint">{thousands(row.line)}</td>
								{cells}
							</tr>
						}
					})
					.collect_view();
				view! {
					<section class="card" aria-label=t!("Preview")>
						<h3>
							{t!("Preview")} " "
							<span class="hint">{t!("Rows: {0}, columns: {1}", 0 = thousands(c.rows), 1 = count)}</span>
						</h3>
						<div class="grant-scroll import-preview">
							<table class="details-table static-rows">
								<caption class="visually-hidden">{t!("The first rows of the file")}</caption>
								<thead>
									<tr>
										<th scope="col">{t!("Line")}</th>
										{head}
									</tr>
								</thead>
								<tbody>{rows}</tbody>
							</table>
						</div>
					</section>
				}
			})
		})
	};

	let new_table = move || {
		let row = move |i: usize| {
			let column = move |get: fn(&NewColumn) -> String| columns.with(|c| c.get(i).map(get).unwrap_or_default());
			let set = move |with: &dyn Fn(&mut NewColumn)| {
				columns.update(|c| {
					if let Some(c) = c.get_mut(i) {
						with(c);
					}
				});
			};
			let name = contents.with_untracked(|c| c.as_ref().and_then(|c| c.names.get(i).cloned()).unwrap_or_default());
			view! {
				<tr>
					<td>
						<input
							type="checkbox"
							aria-label=t!("Import {0}", 0 = name.clone())
							prop:checked=move || columns.with(|c| c.get(i).is_some_and(|c| c.used))
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								set(&|c| c.used = on);
							}
						/>
					</td>
					<th scope="row">{name.clone()}</th>
					<td>
						<input
							class="cell-input"
							type="text"
							maxlength="128"
							autocomplete="off"
							aria-label=t!("Name of {0} in the table", 0 = name.clone())
							prop:value=move || column(|c| c.name.clone())
							on:input=move |ev| {
								let value = event_target_value(&ev);
								set(&|c| c.name.clone_from(&value));
							}
						/>
					</td>
					<td>
						<input
							class="cell-input"
							type="text"
							list="import-types"
							autocomplete="off"
							spellcheck="false"
							dir="ltr"
							aria-label=t!("Type of {0}", 0 = name.clone())
							prop:value=move || column(|c| c.type_text.clone())
							on:input=move |ev| {
								let value = event_target_value(&ev);
								set(&|c| c.type_text.clone_from(&value));
							}
						/>
					</td>
					<td>
						<input
							type="checkbox"
							aria-label=t!("{0} can be NULL", 0 = name)
							prop:checked=move || columns.with(|c| c.get(i).is_some_and(|c| c.nullable))
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								set(&|c| c.nullable = on);
							}
						/>
					</td>
				</tr>
			}
		};
		view! {
			<div class="import-options">
				<label>
					{t!("Schema")}
					<select on:change=move |ev| {
						new_schema.set(event_target_value(&ev));
					}>
						{move || {
							schemas
								.get()
								.into_iter()
								.map(|s| {
									let this = s.clone();
									view! {
										<option value=s.clone() selected=move || new_schema.with(|n| *n == this)>
											{s.clone()}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
				<label>{t!("Table name")} <input type="text" maxlength="128" autocomplete="off" bind:value=new_name /></label>
			</div>
			<datalist id="import-types">
				{TYPES
					.iter()
					.filter(|(name, _)| *name != "rowversion")
					.map(|(name, size)| {
						let text = match size {
							TypeSize::Length(..) => format!("{name}(50)"),
							TypeSize::Decimal => format!("{name}(18, 2)"),
							_ => (*name).to_owned(),
						};
						view! { <option value=text /> }
					})
					.collect_view()}
			</datalist>
			<div class="grant-scroll">
				<table class="details-table static-rows mapping-table">
					<caption class="visually-hidden">{t!("Columns of the new table")}</caption>
					<thead>
						<tr>
							<th scope="col">
								<span class="visually-hidden">{t!("Import")}</span>
							</th>
							<th scope="col">{t!("Column of the file")}</th>
							<th scope="col">{t!("Column")}</th>
							<th scope="col">{t!("Type")}</th>
							<th scope="col">"NULL"</th>
						</tr>
					</thead>
					<tbody>
						{move || {
							version.track();
							let count = contents.with(|c| c.as_ref().map_or(0, |c| c.names.len()));
							(0..count).map(row).collect_view()
						}}
					</tbody>
				</table>
			</div>
		}
	};
	let there_table = move || {
		let rows = move || {
			version.track();
			let names = contents.with(|c| c.as_ref().map(|c| c.names.clone()).unwrap_or_default());
			let targets = to.with_untracked(|t| t.as_ref().map(|t| t.targets.clone()).unwrap_or_default());
			targets
				.into_iter()
				.enumerate()
				.map(|(i, (target, type_text, needed))| {
					let from = move || to.with(|t| t.as_ref().and_then(|t| t.from.get(i).copied().flatten()));
					let options = names
						.iter()
						.enumerate()
						.map(|(at, name)| {
							view! {
								<option value=at.to_string() selected=move || from() == Some(at)>
									{name.clone()}
								</option>
							}
						})
						.collect_view();
					view! {
						<tr>
							<th scope="row">{target.name.clone()}</th>
							<td>
								<bdi dir="ltr">{type_text}</bdi>
							</td>
							<td>
								<select
									class="cell-input"
									aria-label=t!("Column of the file for {0}", 0 = target.name)
									aria-invalid=move || (needed && from().is_none()).then_some("true")
									on:change=move |ev| {
										let at = event_target_value(&ev).parse().ok();
										to.update(|t| {
											if let Some(t) = t {
												t.from[i] = at;
											}
										});
									}
								>
									<option value="" selected=move || from().is_none()>
										"—"
									</option>
									{options}
								</select>
							</td>
							<td class="warning">{move || (needed && from().is_none()).then(|| t!("needs a value"))}</td>
						</tr>
					}
				})
				.collect_view()
		};
		view! {
			<div class="import-options">
				<label>
					{t!("Table")}
					<select on:change=move |ev| {
						let at: Option<usize> = event_target_value(&ev).parse().ok();
						chosen.set(at.and_then(|at| tables.with_untracked(|t| t.get(at).cloned())));
						read_definition();
					}>
						<option value="" selected=move || chosen.with(Option::is_none)>
							"—"
						</option>
						{move || {
							tables
								.get()
								.into_iter()
								.enumerate()
								.map(|(at, t)| {
									let label = format!("{}.{}", t.0, t.1);
									view! {
										<option value=at.to_string() selected=move || chosen.with(|c| c.as_ref() == Some(&t))>
											{label}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
			</div>
			{move || {
				definition
					.with(|d| d.as_ref().and_then(|d| d.as_ref().err()).cloned())
					.map(|e| {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
					})
			}}
			<Show when=move || to.with(Option::is_some) && contents.with(Option::is_some)>
				<div class="grant-scroll">
					<table class="details-table static-rows import-there">
						<caption class="visually-hidden">{t!("Columns of the table")}</caption>
						<thead>
							<tr>
								<th scope="col">{t!("Column")}</th>
								<th scope="col">{t!("Type")}</th>
								<th scope="col">{t!("Column of the file")}</th>
								<th scope="col">
									<span class="visually-hidden">{t!("Note")}</span>
								</th>
							</tr>
						</thead>
						<tbody>{rows}</tbody>
					</table>
				</div>
				<div class="checks">
					{check(t!("Delete the rows that are there first"), move || replace.get(), move |on| replace.set(on))}
				</div>
			</Show>
		}
	};
	let target = move || {
		view! {
			<fieldset class="card" disabled=busy>
				<legend>{t!("Into")}</legend>
				{radio(
					t!("Into").to_owned(),
					format!("import-into-{connection}-{}", database.get_value()),
					create,
					[(true, t!("New table")), (false, t!("Existing table"))],
				)}
				<Show when=move || create.get() fallback=there_table>
					{new_table}
				</Show>
			</fieldset>
		}
	};
	// The columns whose dates can be read in two ways, and go where that matters.
	let unsure = move || {
		if order.get().is_some() {
			return Vec::new();
		}
		let is_moment = |type_name: &str| {
			matches!(
				Group::of(type_name.split('(').next().unwrap_or_default().trim()),
				Group::Date | Group::DateTime(_) | Group::Offset
			)
		};
		let into_moment = |i: usize| {
			if create.get() {
				columns.with(|c| c.get(i).is_some_and(|c| c.used && is_moment(&c.type_text)))
			} else {
				to.with(|t| {
					t.as_ref().is_some_and(|t| {
						t.targets
							.iter()
							.zip(&t.from)
							.any(|((t, ..), f)| *f == Some(i) && is_moment(&t.type_name))
					})
				})
			}
		};
		contents.with(|c| {
			let Some(c) = c else { return Vec::new() };
			let all = c.names.iter().zip(&c.guesses).enumerate();
			all
				.filter(|(i, (_, g))| g.is_unsure() && into_moment(*i))
				.map(|(_, (n, _))| n.clone())
				.collect()
		})
	};
	let values = move || {
		let orders = [
			(None, t!("As found")),
			(Some(DateOrder::Ymd), t!("Year, month, day")),
			(Some(DateOrder::Dmy), t!("Day, month, year")),
			(Some(DateOrder::Mdy), t!("Month, day, year")),
		];
		let marks = [(None, t!("As found")), (Some('.'), "1234.5"), (Some(','), "1234,5")];
		view! {
			<fieldset class="card" disabled=busy>
				<legend>{t!("Values")}</legend>
				<div class="import-options">
					<label>
						{t!("Dates are written")}
						<select on:change=move |ev| {
							let at: usize = event_target_value(&ev).parse().unwrap_or(0);
							order.set(orders[at].0);
							types_again();
						}>
							{orders
								.iter()
								.enumerate()
								.map(|(at, (o, label))| {
									let o = *o;
									view! {
										<option value=at.to_string() selected=move || order.get() == o>
											{*label}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("Decimals are written")}
						<select on:change=move |ev| {
							let at: usize = event_target_value(&ev).parse().unwrap_or(0);
							decimal.set(marks[at].0);
							types_again();
						}>
							{marks
								.iter()
								.enumerate()
								.map(|(at, (d, label))| {
									let d = *d;
									view! {
										<option value=at.to_string() selected=move || decimal.get() == d>
											{*label}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("Rows that may be left out")}
						<input
							type="number"
							min="0"
							max=MOST_REFUSED.to_string()
							prop:value=move || allowed.get().to_string()
							on:change=move |ev| allowed.set(event_target_value(&ev).parse().unwrap_or(0).min(MOST_REFUSED))
						/>
					</label>
				</div>
				<p class="hint">{t!("If SQL Server refuses more rows of the file than that, nothing is imported.")}</p>
				{move || {
					let columns = unsure();
					(!columns.is_empty())
						.then(|| {
							view! {
								<p class="warning">
									{t!(
										"The dates in {0} can be read with the day first or the month first. SSMW reads them with the day first: say above if that is wrong.",
										0 = columns.join(", ")
									)}
								</p>
							}
						})
				}}
			</fieldset>
		}
	};

	let refused = move || {
		let (list, all) = ended.with(|e| {
			let refused = e.as_ref().map(|e| e.refused.as_slice()).unwrap_or_default();
			(refused.iter().take(SHOWN).cloned().collect::<Vec<_>>(), refused.len())
		});
		(all > 0).then(|| {
			let save = move |_| {
				let names = contents.with_untracked(|c| c.as_ref().map(|c| c.names.clone()).unwrap_or_default());
				let text =
					ended.with_untracked(|e| refused_csv(&names, e.as_ref().map(|e| e.refused.as_slice()).unwrap_or_default()));
				let file = source.with_value(|s| s.as_ref().map(Source::name).unwrap_or_default());
				crate::files::download(
					&file_name(&t!("{0} refused", 0 = table_name(&file)), "csv"),
					text.as_bytes(),
				);
			};
			view! {
				<section class="card" aria-label=t!("Refused rows")>
					<div class="list-tools">
						<h3>{t!("Refused rows")} " " <span class="hint">{thousands(all as u64)}</span></h3>
						<button on:click=save>{icon("download")} {t!("Save them as CSV")}</button>
					</div>
					<ul class="problems">
						{list
							.into_iter()
							.map(|r| {
								view! { <li>{t!("Line {0}", 0 = thousands(r.row.line))} ": " <bdi>{r.why}</bdi></li> }
							})
							.collect_view()}
					</ul>
				</section>
			}
		})
	};
	let status = move || {
		if let Some(p) = progress.get() {
			return Some(progress_view(p));
		}
		if let Some(e) = ended.get() {
			return Some(if e.good {
				view! { <p class="success">{e.text}</p> }.into_any()
			} else {
				view! {
					<p class="auth-error" role="alert">
						{e.text}
					</p>
				}
				.into_any()
			});
		}
		if contents.with(Option::is_none) {
			return None;
		}
		let why = plan().err()?;
		Some(view! { <p class="hint">{why}</p> }.into_any())
	};
	let ready = Memo::new(move |_| contents.with(Option::is_some) && plan().is_ok());
	let loading = move || busy() && contents.with(Option::is_some);

	view! {
		<div class="page-form login-page move-page" role="form" aria-label=t!("Import Data")>
			<header class="page-head">
				<h2>{move || t!("Import Data · {0}", 0 = database.get_value())}</h2>
			</header>
			{file}
			{move || {
				problem
					.get()
					.map(|why| {
						view! {
							<p class="auth-error" role="alert">
								{why}
							</p>
						}
					})
			}}
			{preview}
			<Show when=move || contents.with(Option::is_some)>{target} {values}</Show>
			{refused}
			<footer class="page-actions">
				<div class="page-status" aria-live="polite">
					{status}
				</div>
				<Show
					when=loading
					fallback=move || {
						view! {
							<button class="primary" disabled=move || busy() || !ready.get() on:click=start>
								{t!("Import")}
							</button>
						}
					}
				>
					<button on:click=move |_| stop.with_value(|s| s.stop(api))>{t!("Cancel")}</button>
				</Show>
			</footer>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use ssmw_domain::metadata::TableColumn;
	use ssmw_tabular::kinds::Guess;

	use super::*;

	fn contents(columns: &[(&str, &[&str])]) -> Contents {
		let mut out = Contents::default();
		for (name, values) in columns {
			let mut guess = Guess::default();
			values.iter().for_each(|v| guess.see(Some(v)));
			out.names.push((*name).to_owned());
			out.guesses.push(guess);
		}
		out
	}

	#[test]
	fn a_new_table_for_a_file() {
		let c = contents(&[("Id", &["1", "2"]), ("Price", &["1,5"]), ("Day", &["1/2/2026"])]);
		let mut columns = new_columns(&c, None, None, None);
		let types = |c: &[NewColumn]| c.iter().map(|c| c.type_text.clone()).collect::<Vec<_>>();
		assert_eq!(types(&columns), ["int", "decimal(18, 1)", "date"]);
		// What was typed stays; the rest follows what the user says about the values.
		columns[0].type_text = "bigint".into();
		let columns = new_columns(&c, None, Some('.'), Some(&columns));
		assert_eq!(types(&columns), ["bigint", "nvarchar(50)", "date"]);

		let plan = plan_new("dbo", " T ", &columns, &[]).unwrap_or_else(|e| panic!("{e}"));
		assert_eq!((plan.import.table.as_str(), plan.fields.len()), ("T", 3));
		assert!(plan_new("dbo", " ", &columns, &[]).is_err());
		let mut twice = columns.clone();
		twice[1].name = "ID ".into();
		assert!(plan_new("dbo", "T", &twice, &[]).is_err());
		twice[1].used = false;
		assert!(plan_new("dbo", "T", &twice, &[]).is_ok());
		twice[2].type_text = "dates".into();
		assert!(plan_new("dbo", "T", &twice, &[]).is_err());
	}

	#[test]
	fn columns_are_found_by_their_names() {
		let mut key = TableColumn::plain("CustomerId", "int");
		key.nullable = false;
		let mut made = TableColumn::plain("Sum", "int");
		made.computed = Some("([a]+[b])".into());
		let table = TableDefinition {
			columns: vec![key, TableColumn::plain("Name", "nvarchar(50)"), made],
			..TableDefinition::new_in("dbo")
		};
		let names = ["name", "customer id", "more"].map(str::to_owned);
		let mut found = there(&table, &names);
		assert_eq!(found.from, [Some(1), Some(0)]);
		assert!(plan_there("dbo", "T", &found, &[], false).is_ok());
		found.from[0] = None;
		assert!(plan_there("dbo", "T", &found, &[], false).is_err());
	}

	#[test]
	fn names_from_files() {
		assert_eq!(table_name("customers 2026.csv"), "customers 2026");
		assert_eq!(table_name(".csv"), "Import");
	}
}
