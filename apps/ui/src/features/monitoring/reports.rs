//! Database reports (SSMS's Disk Usage and Index Usage / Physical Statistics standard reports): where the space goes,
//! how indexes are used, how fragmented they are, and a maintenance script for the ones that need it.

use std::fmt::Write as _;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::query::Value;
use ssmw_domain::reports::{DatabaseFile, DiskUsage, IndexAction, IndexReport, IndexStat};
use ssmw_domain::server::Engine;
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_scripting::maintenance::{index_maintenance, use_database};
use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, sort_rows};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::features::query::table_export::{ExportTable, Table, maybe, text};
use crate::workspace::use_open_servers;

/// Tables in the "Largest tables" chart.
const LARGEST: usize = 10;

/// A database's files, in order.
const FILE_COLUMNS: [HeadColumn; 7] = [
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Holds")),
	HeadColumn::number(n!("Size")),
	HeadColumn::number(n!("Used")),
	HeadColumn::hidden(n!("Share used")),
	HeadColumn::text(n!("Grows by")),
	HeadColumn::number(n!("Up to")),
];

fn file_sort_key(file: &DatabaseFile, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&file.name),
		1 => SortKey::text(&file.kind),
		2 => SortKey::Number(file.size_mb),
		3 => SortKey::optional(file.used_mb),
		5 => SortKey::text(&file.growth),
		// Without a limit is the most.
		_ => file.max_size_mb.map_or(SortKey::Number(f64::INFINITY), SortKey::wide),
	}
}

fn kb(value: i64) -> String {
	#[allow(clippy::cast_precision_loss, reason = "display")]
	let mb = value as f64 / 1024.0;
	if mb >= 1.0 {
		format!("{mb:.1} MB")
	} else {
		format!("{value} KB")
	}
}

fn action_label(action: IndexAction) -> &'static str {
	match action {
		IndexAction::Rebuild => t!("Rebuild"),
		IndexAction::Reorganize => t!("Reorganize"),
		IndexAction::UpdateStatistics => t!("Update statistics"),
	}
}

/// The suggested maintenance as one script: `USE` (except on Azure SQL Database) and one statement per index.
fn maintenance_script(database: &str, indexes: &[IndexStat], online: bool, azure_db: bool) -> Option<String> {
	let mut script = if azure_db {
		String::new()
	} else {
		use_database(database).ok()?
	};
	let mut any = false;
	for i in indexes {
		if let Some(action) = i.suggestion() {
			let _ = writeln!(
				script,
				"-- {:.1} % fragmented, {} pages",
				i.fragmentation.unwrap_or_default(),
				i.pages
			);
			script.push_str(&index_maintenance(&i.schema, &i.table, &i.index, action, online).ok()?);
			any = true;
		}
	}
	any.then_some(script)
}

/// "Largest tables" columns, in order.
const TABLE_COLUMNS: [HeadColumn; 6] = [
	HeadColumn::text(n!("Table")),
	HeadColumn::number(n!("Rows")),
	HeadColumn::number(n!("Reserved")),
	HeadColumn::number(n!("Data")),
	HeadColumn::number(n!("Indexes")),
	HeadColumn::number(n!("Unused")),
];

fn table_sort_key(t: &ssmw_domain::reports::TableSpace, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&format!("{}.{}", t.schema, t.table)),
		1 => SortKey::wide(t.rows),
		2 => SortKey::wide(t.reserved_kb),
		3 => SortKey::wide(t.data_kb),
		4 => SortKey::wide(t.index_kb),
		_ => SortKey::wide(t.unused_kb),
	}
}

/// Index statistics columns, in order.
const INDEX_COLUMNS: [HeadColumn; 12] = [
	HeadColumn::text(n!("Table")),
	HeadColumn::text(n!("Index")),
	HeadColumn::text(n!("Type")),
	HeadColumn::number(n!("Pages")),
	HeadColumn::number(n!("Fragmentation")),
	HeadColumn::number(n!("Seeks")),
	HeadColumn::number(n!("Scans")),
	HeadColumn::number(n!("Lookups")),
	HeadColumn::number(n!("Updates")),
	HeadColumn::text(n!("Last used")),
	HeadColumn::text(n!("Suggested")),
	HeadColumn::plain(n!("Note")),
];

fn index_sort_key(i: &IndexStat, column: usize) -> SortKey {
	match column {
		0 => SortKey::text(&format!("{}.{}", i.schema, i.table)),
		1 => SortKey::text(&i.index),
		2 => SortKey::text(&i.kind),
		3 => SortKey::wide(i.pages),
		4 => SortKey::optional(i.fragmentation),
		5 => SortKey::wide(i.seeks),
		6 => SortKey::wide(i.scans),
		7 => SortKey::wide(i.lookups),
		8 => SortKey::wide(i.updates),
		9 => SortKey::text(i.last_used.as_deref().unwrap_or_default()),
		_ => SortKey::text(i.suggestion().map(action_label).unwrap_or_default()),
	}
}

/// `1,745 MB` (no decimals from 10 up).
fn size(megabytes: f64) -> String {
	if megabytes < 10.0 {
		return format!("{megabytes:.1} MB");
	}
	#[allow(
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "a size in MB, rounded"
	)]
	let whole = megabytes.round() as u64;
	format!("{} MB", crate::features::query::results::thousands(whole))
}

/// Where the space of the data files goes: the tables' data, their indexes, anything else used, free.
fn shares(usage: &DiskUsage) -> Vec<(&'static str, &'static str, f64)> {
	#[allow(clippy::cast_precision_loss, reason = "display")]
	let total =
		|of: fn(&ssmw_domain::reports::TableSpace) -> i64| usage.tables.iter().map(of).sum::<i64>() as f64 / 1024.0;
	let files = || usage.files.iter().filter(|f| f.kind == "ROWS");
	let all: f64 = files().map(|f| f.size_mb).sum();
	let used: f64 = files().map(|f| f.used_mb.unwrap_or(f.size_mb)).sum();
	let (data, indexes) = (total(|t| t.data_kb), total(|t| t.index_kb));
	vec![
		(t!("Data"), "data", data),
		(t!("Indexes"), "indexes", indexes),
		(t!("Other"), "other", (used - data - indexes).max(0.0)),
		(t!("Free"), "free", (all - used).max(0.0)),
	]
}

/// The largest tables by reserved space, as bars against the largest one (the sizes are in the table below too).
fn largest_tables(tables: &[ssmw_domain::reports::TableSpace]) -> Option<impl IntoView + use<>> {
	let mut top: Vec<_> = tables.iter().filter(|t| t.reserved_kb > 0).collect();
	top.sort_by_key(|t| std::cmp::Reverse(t.reserved_kb));
	top.truncate(LARGEST);
	#[allow(clippy::cast_precision_loss, reason = "display")]
	let most = top.first()?.reserved_kb as f64;
	let bars = top
		.into_iter()
		.map(|t| {
			#[allow(clippy::cast_precision_loss, reason = "display")]
			let share = t.reserved_kb as f64 / most * 100.0;
			let name = format!("{}.{}", t.schema, t.table);
			let title = name.clone();
			view! {
				<li>
					<bdi class="name" title=title>
						{name}
					</bdi>
					<span class="visually-hidden">": "</span>
					<span class="bar" aria-hidden="true">
						<i style:inline-size=format!("{share:.1}%") />
					</span>
					<b>{kb(t.reserved_kb)}</b>
				</li>
			}
		})
		.collect_view();
	Some(view! {
		<h3>{t!("Largest tables (reserved space)")}</h3>
		<ol class="largest-tables">{bars}</ol>
	})
}

/// The tables on show, for saving.
fn tables_table(list: &[ssmw_domain::reports::TableSpace]) -> Table {
	let mut table = Table::new(&TABLE_COLUMNS.map(|c| ssmw_ui_kit::tr(c.label)));
	table.rows = list
		.iter()
		.map(|t| {
			vec![
				text(format!("{}.{}", t.schema, t.table)),
				Value::Int(t.rows),
				Value::Int(t.reserved_kb),
				Value::Int(t.data_kb),
				Value::Int(t.index_kb),
				Value::Int(t.unused_kb),
			]
		})
		.collect();
	// Sizes are saved as numbers, in KB.
	for name in table.columns.iter_mut().skip(2) {
		name.push_str(" (KB)");
	}
	table
}

/// Column of the index table that holds the fragmentation.
const FRAGMENTATION: usize = 4;

/// The indexes on show, for saving.
fn indexes_table(list: &[IndexStat]) -> Table {
	let mut table = Table::new(&INDEX_COLUMNS.map(|c| ssmw_ui_kit::tr(c.label)));
	table.columns[FRAGMENTATION].push_str(" (%)");
	table.rows = list
		.iter()
		.map(|i| {
			vec![
				text(format!("{}.{}", i.schema, i.table)),
				text(i.index.clone()),
				text(i.kind.to_lowercase()),
				Value::Int(i.pages),
				// One decimal, as shown (the header says the unit).
				i.fragmentation
					.map_or_else(|| text(""), |f| Value::Float((f * 10.0).round() / 10.0)),
				Value::Int(i.seeks),
				Value::Int(i.scans),
				Value::Int(i.lookups),
				Value::Int(i.updates),
				maybe(i.last_used.clone()),
				maybe(i.suggestion().map(action_label)),
				text(if i.disabled {
					"disabled"
				} else if i.unused() {
					t!("unused (written, never read)")
				} else {
					""
				}),
			]
		})
		.collect();
	table
}

#[component]
fn DiskUsageCard(usage: DiskUsage, database: String) -> impl IntoView {
	let parts = shares(&usage);
	let whole = parts.iter().map(|p| p.2).sum::<f64>().max(0.01);
	let free = parts[3].2;
	let bar = parts
		.iter()
		.map(|(_, class, mb)| view! { <span class=*class style:width=format!("{:.2}%", mb / whole * 100.0) /> })
		.collect_view();
	let legend = parts
		.iter()
		.filter(|p| p.2 > 0.0)
		.map(|(name, class, mb)| {
			view! {
				<li>
					<i class=*class />
					{*name}
					<b>{size(*mb)}</b>
				</li>
			}
		})
		.collect_view();
	let file_sort = RwSignal::new(None::<Sort>);
	let all_files = usage.files;
	let files = move || {
		let mut list = all_files.clone();
		sort_rows(&mut list, file_sort.get(), file_sort_key);
		list
			.into_iter()
			.map(|f| {
				let percent = f.used_mb.filter(|_| f.size_mb > 0.0).map(|u| u / f.size_mb * 100.0);
				let kind = match f.kind.as_str() {
					"ROWS" => t!("Data").to_owned(),
					"LOG" => t!("Log").to_owned(),
					other => other.to_owned(),
				};
				let limit = f.max_size_mb.map_or_else(
					|| t!("Unlimited").to_owned(),
					|m| {
						format!(
							"{} MB",
							crate::features::query::results::thousands(u64::try_from(m).unwrap_or_default())
						)
					},
				);
				view! {
					<tr>
						<td>
							<strong>{f.name}</strong>
						</td>
						<td>{kind}</td>
						<td class="num">{size(f.size_mb)}</td>
						<td class="num">{f.used_mb.map(size)}</td>
						<td>
							{percent
								.map(|p| {
									view! {
										<span class="used-bar" title=t!("{p}% used", p = format_args!("{:.0}", p))>
											<i style:width=format!("{p:.1}%") />
										</span>
									}
								})}
						</td>
						<td class="num">{f.growth}</td>
						<td class="num">{limit}</td>
					</tr>
				}
			})
			.collect_view()
	};
	let table_sort = RwSignal::new(None::<Sort>);
	let largest = largest_tables(&usage.tables);
	let tables_visible = usage.tables_visible;
	let all_tables = StoredValue::new(usage.tables);
	let sorted_tables = move || {
		let mut list = all_tables.get_value();
		sort_rows(&mut list, table_sort.get_untracked(), table_sort_key);
		list
	};
	let save_tables = Callback::new(move |()| tables_table(&sorted_tables()));
	let tables_name = Signal::stored(format!("{database} - {}", t!("Tables by size")));
	let tables = move || {
		table_sort.track();
		sorted_tables()
			.into_iter()
			.map(|t| {
				view! {
					<tr>
						<td>{icon("table-2")} {format!("{}.{}", t.schema, t.table)}</td>
						<td class="num">{crate::features::query::results::thousands(u64::try_from(t.rows).unwrap_or_default())}</td>
						<td class="num">
							<strong>{kb(t.reserved_kb)}</strong>
						</td>
						<td class="num">{kb(t.data_kb)}</td>
						<td class="num">{kb(t.index_kb)}</td>
						<td class="num">{kb(t.unused_kb)}</td>
					</tr>
				}
			})
			.collect_view()
	};
	view! {
		<section class="disk-usage" aria-label=t!("Disk usage")>
			<div class="space-head">
				<strong>{t!("{0} used of {1}", 0 = size(whole - free), 1 = size(whole))}</strong>
				<span>{t!("{0}% free", 0 = format_args!("{:.0}", free / whole * 100.0))}</span>
			</div>
			<div class="space-bar" role="img" aria-label=t!("What the data files hold; the sizes are listed below")>
				{bar}
			</div>
			<ul class="space-legend">{legend}</ul>
			{largest}
			<h3>{t!("Files")}</h3>
			<div class="table-scroll">
				<table class="details-table boxed" aria-label=t!("Files")>
					<thead>
						<SortHead columns=FILE_COLUMNS.to_vec() sort=file_sort />
					</thead>
					<tbody>{files}</tbody>
				</table>
			</div>
			<div class="section-head">
				<h3>{t!("Tables by size")}</h3>
				<Show when=move || tables_visible>
					<ExportTable name=tables_name rows=save_tables />
				</Show>
			</div>
			{if usage.tables_visible {
				view! {
					<div class="table-scroll tall">
						<table class="details-table boxed" aria-label=t!("Tables by size")>
							<thead>
								<SortHead columns=TABLE_COLUMNS.to_vec() sort=table_sort />
							</thead>
							<tbody>{tables}</tbody>
						</table>
					</div>
				}
					.into_any()
			} else {
				view! { <p class="hint">{t!("Table sizes need the VIEW DATABASE STATE permission.")}</p> }.into_any()
			}}
		</section>
	}
}

#[component]
pub(crate) fn ReportsView(connection: ConnectionId, database: String) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let (server, online, azure_db) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((None, false, false), |s| {
				(
					Some(s.name.clone()),
					s.info.online_index_ops(),
					s.info.engine == Engine::AzureSqlDatabase,
				)
			})
	});
	let server = StoredValue::new(server);
	let database = StoredValue::new(database);
	let usage = RwSignal::new(None::<Result<DiskUsage, String>>);
	let indexes = RwSignal::new(None::<Result<IndexReport, String>>);
	let index_sort = RwSignal::new(None::<Sort>);
	let measured = RwSignal::new(false);

	let load_usage = move || {
		usage.set(None);
		spawn_local(async move {
			let call = DiagnosticsCall::DiskUsage {
				connection,
				database: database.get_value(),
			};
			let result = match api.call(call).await {
				Ok(Reply::DiskUsage(u)) => Ok(u),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = usage.try_set(Some(result));
		});
	};
	load_usage();
	let load_indexes = move |fragmentation: bool| {
		indexes.set(None);
		spawn_local(async move {
			let call = DiagnosticsCall::IndexStats {
				connection,
				database: database.get_value(),
				fragmentation,
			};
			let result = match api.call(call).await {
				Ok(Reply::IndexStats(r)) => Ok(r),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = measured.try_set(fragmentation && result.is_ok());
			let _ = indexes.try_set(Some(result));
		});
	};
	load_indexes(false);
	let script = move || {
		let Some(Ok(report)) = indexes.get_untracked() else {
			return;
		};
		let (Some(server), Some(text)) = (
			server.get_value(),
			maintenance_script(&database.get_value(), &report.indexes, online, azure_db),
		) else {
			return;
		};
		docs.open_query(connection, server, Some(database.get_value()), Some(text));
	};
	let save_indexes = Callback::new(move |()| {
		let mut list = indexes
			.with_untracked(|r| r.as_ref().and_then(|r| r.as_ref().ok()).map(|r| r.indexes.clone()))
			.unwrap_or_default();
		sort_rows(&mut list, index_sort.get_untracked(), index_sort_key);
		indexes_table(&list)
	});
	let indexes_name = Signal::derive(move || format!("{} - {}", database.get_value(), t!("Index statistics")));

	view! {
		<div class="page-form activity-monitor" role="region" aria-label=t!("Reports")>
			<header class="page-head">
				<h2>{move || t!("Disk usage of {0}", 0 = database.get_value())}</h2>
				<button
					class="head-action"
					on:click=move |_| {
						load_usage();
						load_indexes(false);
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
			</header>
			{move || match usage.get() {
				None => view! { <p class="empty">{t!("Loading disk usage…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(u)) => view! { <DiskUsageCard usage=u database=database.get_value() /> }.into_any(),
			}}
			<section class="disk-usage" aria-label=t!("Indexes")>
				<h3>{t!("Indexes")}</h3>
				<div class="toolbar">
					<button on:click=move |_| load_indexes(true)>{icon("gauge")} {t!("Measure fragmentation")}</button>
					<span class="hint grow">
						{t!("Reads the upper levels of every index (LIMITED mode). Takes a while on a large database.")}
					</span>
					<Show when=move || measured.get()>
						<button class="primary" on:click=move |_| script()>
							{t!("Script suggested maintenance")}
						</button>
					</Show>
					<ExportTable
						name=indexes_name
						rows=save_indexes
						disabled=Signal::derive(move || !indexes.with(|r| matches!(r, Some(Ok(_)))))
					/>
				</div>
				{move || match indexes.get() {
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
					Some(Err(e)) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					Some(Ok(report)) => {
						let limits = [
							(!report.sizes_visible, t!("Index sizes need VIEW DATABASE STATE.")),
							(!report.usage_visible, t!("Usage counts need VIEW SERVER STATE.")),
						]
							.into_iter()
							.filter(|(missing, _)| *missing)
							.map(|(_, text)| view! { <p class="hint">{text}</p> })
							.collect_view();
						let mut list = report.indexes;
						sort_rows(&mut list, index_sort.get(), index_sort_key);
						let rows = list
							.into_iter()
							.map(|i| {
								let suggestion = i.suggestion().map(action_label);
								let note = if i.disabled {
									"disabled"
								} else if i.unused() {
									t!("unused (written, never read)")
								} else {
									""
								};
								view! {
									<tr class:dimmed=i.disabled>
										<td>{format!("{}.{}", i.schema, i.table)}</td>
										<td>{i.index.clone()}</td>
										<td>{i.kind.to_lowercase()}</td>
										<td class="num">{i.pages}</td>
										<td class="num">{i.fragmentation.map(|f| format!("{f:.1}%"))}</td>
										<td class="num">{i.seeks}</td>
										<td class="num">{i.scans}</td>
										<td class="num">{i.lookups}</td>
										<td class="num">{i.updates}</td>
										<td>{i.last_used.clone()}</td>
										<td class="warning">{suggestion}</td>
										<td>{note}</td>
									</tr>
								}
							})
							.collect_view();
						view! {
							{limits}
							<div class="table-scroll tall">
								<table class="details-table boxed" aria-label=t!("Index statistics")>
									<thead>
										<SortHead columns=INDEX_COLUMNS.to_vec() sort=index_sort />
									</thead>
									<tbody>{rows}</tbody>
								</table>
							</div>
						}
							.into_any()
					}
				}}
			</section>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn stat(index: &str, pages: i64, fragmentation: f64) -> IndexStat {
		IndexStat {
			schema: "sales".into(),
			table: "Order".into(),
			index: index.into(),
			kind: "NONCLUSTERED".into(),
			primary_key: false,
			unique: false,
			disabled: false,
			page_locks: true,
			pages,
			fragmentation: Some(fragmentation),
			seeks: 1,
			scans: 0,
			lookups: 0,
			updates: 0,
			last_used: None,
		}
	}

	#[test]
	fn saved_tables_match_their_headers() {
		let t = ssmw_domain::reports::TableSpace {
			schema: "dbo".into(),
			table: "T".into(),
			rows: 1,
			reserved_kb: 2,
			data_kb: 3,
			index_kb: 4,
			unused_kb: 5,
		};
		let tables = tables_table(&[t]);
		assert!(tables.rows.iter().all(|r| r.len() == tables.columns.len()));
		assert!(!tables.columns[1].ends_with("(KB)") && tables.columns[2..].iter().all(|c| c.ends_with(" (KB)")));
		let indexes = indexes_table(&[stat("IX", 2000, 12.345)]);
		assert!(indexes.rows.iter().all(|r| r.len() == indexes.columns.len()));
		assert!(indexes.columns[FRAGMENTATION].ends_with(" (%)"));
		assert_eq!(indexes.rows[0][FRAGMENTATION], Value::Float(12.3));
	}

	#[test]
	fn space_is_shared_out() {
		let file = |kind: &str, size_mb, used_mb| ssmw_domain::reports::DatabaseFile {
			name: kind.into(),
			kind: kind.into(),
			size_mb,
			used_mb: Some(used_mb),
			max_size_mb: None,
			growth: "64 MB".into(),
		};
		let usage = DiskUsage {
			files: vec![file("ROWS", 100.0, 60.0), file("LOG", 50.0, 1.0)],
			tables: vec![ssmw_domain::reports::TableSpace {
				schema: "dbo".into(),
				table: "t".into(),
				rows: 1,
				reserved_kb: 0,
				data_kb: 40 * 1024,
				index_kb: 10 * 1024,
				unused_kb: 0,
			}],
			tables_visible: true,
		};
		let mb: Vec<_> = shares(&usage).iter().map(|s| format!("{} {:.0}", s.0, s.2)).collect();
		assert_eq!(mb, ["Data 40", "Indexes 10", "Other 10", "Free 40"]);
		assert_eq!((size(1745.2), size(0.75)), ("1,745 MB".into(), "0.8 MB".into()));
	}

	#[test]
	fn script_holds_the_suggested_actions() {
		let list = [
			stat("IX_A", 5000, 40.0),
			stat("IX_B", 5000, 10.0),
			stat("IX_C", 5000, 1.0),
		];
		let script = maintenance_script("Shop", &list, false, false).expect("script");
		assert!(script.starts_with("USE [Shop];\nGO\n"));
		assert!(script.contains("ALTER INDEX [IX_A] ON [sales].[Order] REBUILD;"));
		assert!(script.contains("ALTER INDEX [IX_B] ON [sales].[Order] REORGANIZE;"));
		assert!(!script.contains("IX_C"));
		assert!(
			!maintenance_script("Shop", &list, false, true)
				.expect("script")
				.contains("USE")
		);
		assert_eq!(maintenance_script("Shop", &list[2..], false, false), None);
		assert_eq!(kb(512), "512 KB");
		assert_eq!(kb(2048), "2.0 MB");
	}
}
