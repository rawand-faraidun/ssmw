//! New Database: name, owner, files (data and log with sizes, growth and paths), recovery model, compatibility level
//! and collation — then Script or Create (CREATE DATABASE in a query window), like SSMS's New Database dialog.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::database::{Growth, NewDatabase, NewFile, RecoveryModel};
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::server::{Engine, ServerPaths};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::database::create_database_script;
use ssmw_ui_kit::{icon, known, takes_focus};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// Compatibility levels a server of `major` version offers (2016 = 13 → 130); Azure offers up to 170 whatever version
/// it reports.
pub(crate) fn levels(major: u8, engine: Engine) -> Vec<u16> {
	let top = if matches!(engine, Engine::AzureSqlDatabase | Engine::AzureSqlManagedInstance) {
		170
	} else {
		u16::from(major) * 10
	};
	(10..=top / 10)
		.map(|v| v * 10)
		.filter(|l| *l >= 100 && *l <= top)
		.rev()
		.collect()
}

/// A file row as edited (text fields, so half-typed numbers don't jump around).
#[derive(Debug, Clone, PartialEq)]
struct FileRow {
	logical: String,
	/// Follows the database name until edited.
	auto: bool,
	log: bool,
	folder: String,
	size: String,
	growth: String,
	percent: bool,
	max: String,
}

impl FileRow {
	fn to_file(&self, database: &str, separator: char) -> Option<NewFile> {
		let logical = self.logical_name(database);
		let ext = if self.log { "ldf" } else { "mdf" };
		let folder = self.folder.trim().trim_end_matches(['/', '\\']);
		let growth = match self.growth.trim().parse::<u32>().ok()? {
			0 => Growth::None,
			n if self.percent => Growth::Percent(n),
			n => Growth::Megabytes(n),
		};
		Some(NewFile {
			path: format!("{folder}{separator}{logical}.{ext}"),
			logical_name: logical,
			log: self.log,
			size_mb: self.size.trim().parse().ok()?,
			growth,
			max_size_mb: if self.max.trim().is_empty() {
				None
			} else {
				Some(self.max.trim().parse().ok()?)
			},
		})
	}

	fn logical_name(&self, database: &str) -> String {
		if self.auto {
			if self.log {
				format!("{database}_log")
			} else {
				database.to_owned()
			}
		} else {
			self.logical.trim().to_owned()
		}
	}
}

fn default_rows(paths: &ServerPaths) -> Vec<FileRow> {
	let row = |log: bool, folder: Option<&String>| FileRow {
		logical: String::new(),
		auto: true,
		log,
		folder: folder.cloned().unwrap_or_default(),
		size: "8".into(),
		growth: "64".into(),
		percent: false,
		max: String::new(),
	};
	vec![
		row(false, paths.data.as_ref()),
		row(true, paths.log.as_ref().or(paths.data.as_ref())),
	]
}

#[component]
pub(crate) fn NewDatabaseView(connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let (server, engine, major) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((String::new(), Engine::SqlServer, 16), |s| {
				(s.name.clone(), s.info.engine, s.info.major_version)
			})
	});
	let server = StoredValue::new(server);
	// Azure SQL Database places files itself.
	let with_files = engine != Engine::AzureSqlDatabase;
	let name = RwSignal::new(String::new());
	let owner = RwSignal::new(String::new());
	let collation = RwSignal::new(String::new());
	let recovery = RwSignal::new(None::<RecoveryModel>);
	let compatibility = RwSignal::new(None::<u16>);
	let separator = RwSignal::new('/');
	let rows = RwSignal::new(Vec::<FileRow>::new());

	if with_files {
		spawn_local(async move {
			if let Ok(Reply::ServerPaths(p)) = api.call(ServerCall::Paths { connection }).await {
				let _ = separator.try_set(p.separator());
				let _ = rows.try_set(default_rows(&p));
			}
		});
	}

	let database = move || -> Result<NewDatabase, Vec<String>> {
		let db_name = name.get().trim().to_owned();
		let sep = separator.get();
		let files = rows.with(|r| r.iter().map(|f| f.to_file(&db_name, sep)).collect::<Option<Vec<_>>>());
		let Some(files) = files else {
			return Err(vec![
				t!("Sizes, growth and maximum are whole numbers of MB (or %).").to_owned(),
			]);
		};
		let db = NewDatabase {
			name: db_name,
			owner: Some(owner.get().trim().to_owned()).filter(|o| !o.is_empty()),
			files,
			collation: Some(collation.get().trim().to_owned()).filter(|c| !c.is_empty()),
			recovery: recovery.get(),
			compatibility: compatibility.get(),
		};
		let problems = db.problems();
		if problems.is_empty() { Ok(db) } else { Err(problems) }
	};
	let to_window = move |run: bool| {
		let Ok(db) = database() else { return };
		let Ok(text) = create_database_script(&db) else { return };
		if run {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				Some("master".into()),
				text,
				ObjectKind::DatabasesFolder,
			);
		} else {
			docs.open_query(connection, server.get_value(), Some("master".into()), Some(text));
		}
	};
	let update = move |i: usize, f: &dyn Fn(&mut FileRow)| {
		rows.update(|r| {
			if let Some(row) = r.get_mut(i) {
				f(row);
			}
		});
	};

	view! {
		<div class="page-form" role="form" aria-label=t!("New Database")>
			<header class="page-head">
				<h2>{t!("New Database")}</h2>
			</header>
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Database name")}
						<input use:takes_focus prop:value=move || name.get() on:input=move |ev| name.set(event_target_value(&ev)) />
					</label>
					<label>
						{t!("Owner (login; empty: you)")}
						<input prop:value=move || owner.get() on:input=move |ev| owner.set(event_target_value(&ev)) />
					</label>
				</div>
			</fieldset>
			<Show when=move || with_files>
				<fieldset class="card">
					<legend>{t!("Files")}</legend>
					<div class="table-scroll">
						<table class="details-table file-table" aria-label=t!("Database files")>
							<thead>
								<tr>
									<th>{t!("Logical name")}</th>
									<th>{t!("Type")}</th>
									<th>{t!("Folder")}</th>
									<th>{t!("Size (MB)")}</th>
									<th>{t!("Growth")}</th>
									<th>{t!("Up to (MB)")}</th>
									<th>
										<span class="visually-hidden">{t!("Remove")}</span>
									</th>
								</tr>
							</thead>
							<tbody>
								<For each=move || 0..rows.with(Vec::len) key=|i| *i let:i>
									{
										let row = move || rows.with(|r| r.get(i).cloned());
										let is_log = move || row().is_some_and(|r| r.log);
										view! {
											<tr>
												<td>
													<input
														aria-label=t!("Logical name")
														prop:value=move || { row().map(|r| r.logical_name(name.get().trim())).unwrap_or_default() }
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(
																i,
																&|r| {
																	r.logical.clone_from(&v);
																	r.auto = false;
																},
															);
														}
													/>
												</td>
												<td>{move || if is_log() { t!("Log") } else { t!("Data (PRIMARY)") }}</td>
												<td>
													<input
														aria-label=t!("Folder")
														prop:value=move || row().map(|r| r.folder).unwrap_or_default()
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(i, &|r| r.folder.clone_from(&v));
														}
													/>
												</td>
												<td>
													<input
														class="cell-input number"
														aria-label=t!("Initial size in MB")
														prop:value=move || row().map(|r| r.size).unwrap_or_default()
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(i, &|r| r.size.clone_from(&v));
														}
													/>
												</td>
												<td class="nowrap">
													<input
														class="cell-input number"
														aria-label=t!("Growth (0: off)")
														prop:value=move || row().map(|r| r.growth).unwrap_or_default()
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(i, &|r| r.growth.clone_from(&v));
														}
													/>
													<select
														aria-label=t!("Growth unit")
														on:change=move |ev| {
															let pct = event_target_value(&ev) == "pct";
															update(i, &|r| r.percent = pct);
														}
													>
														<option value="mb" selected=move || row().is_some_and(|r| !r.percent)>
															"MB"
														</option>
														<option value="pct" selected=move || row().is_some_and(|r| r.percent)>
															"%"
														</option>
													</select>
												</td>
												<td>
													<input
														class="cell-input number"
														aria-label=t!("Maximum size in MB")
														placeholder=t!("Unlimited")
														prop:value=move || row().map(|r| r.max).unwrap_or_default()
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(i, &|r| r.max.clone_from(&v));
														}
													/>
												</td>
												<td>
													<Show when=move || 1 < i>
														<button
															class="ghost"
															on:click=move |_| {
																rows
																	.update(|r| {
																		r.remove(i);
																	});
															}
														>
															{t!("Remove")}
														</button>
													</Show>
												</td>
											</tr>
										}
									}
								</For>
							</tbody>
						</table>
					</div>
					<div class="toolbar">
						<button
							class="ghost"
							on:click=move |_| {
								rows
									.update(|r| {
										let mut extra = r
											.first()
											.cloned()
											.unwrap_or_else(|| FileRow {
												logical: String::new(),
												auto: false,
												log: false,
												folder: String::new(),
												size: "8".into(),
												growth: "64".into(),
												percent: false,
												max: String::new(),
											});
										extra.auto = false;
										extra.logical = format!("{}_{}", name.get_untracked().trim(), r.len());
										r.push(extra);
									});
							}
						>
							{icon("plus")}
							{t!("Add data file")}
						</button>
						<span class="hint">{t!("File names are the logical name with .mdf (data) or .ldf (log).")}</span>
					</div>
				</fieldset>
			</Show>
			<fieldset class="card">
				<legend>{t!("Options")}</legend>
				<div class="form-grid">
					<label>
						{t!("Recovery model")}
						<select on:change=move |ev| {
							recovery
								.set(
									match event_target_value(&ev).as_str() {
										"full" => Some(RecoveryModel::Full),
										"bulk" => Some(RecoveryModel::BulkLogged),
										"simple" => Some(RecoveryModel::Simple),
										_ => None,
									},
								);
						}>
							<option value="">{t!("As model (the server's default)")}</option>
							<option value="full">{t!("Full")}</option>
							<option value="bulk">{t!("Bulk-logged")}</option>
							<option value="simple">{t!("Simple")}</option>
						</select>
					</label>
					<label>
						{t!("Compatibility level")}
						<select on:change=move |ev| compatibility.set(event_target_value(&ev).parse().ok())>
							<option value="">{t!("The server's default")}</option>
							{levels(major, engine)
								.into_iter()
								.map(|l| view! { <option value=l.to_string()>{l.to_string()}</option> })
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("Collation (empty: the server's)")}
						<input
							placeholder=t!("e.g. Latin1_General_100_CI_AS_SC_UTF8")
							prop:value=move || collation.get()
							on:input=move |ev| collation.set(event_target_value(&ev))
						/>
					</label>
				</div>
			</fieldset>
			<footer class="page-actions">
				<button class="flat" disabled=move || database().is_err() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						database()
							.err()
							.map(|problems| {
								view! {
									<div role="alert">
										<ul class="problems">
											{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
										</ul>
									</div>
								}
							})
					}}
				</div>
				<button class="primary" disabled=move || database().is_err() on:click=move |_| to_window(true)>
					{t!("Create database")}
				</button>
			</footer>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rows_become_files() {
		let paths = ServerPaths {
			backup: None,
			data: Some("/var/opt/mssql/data/".into()),
			log: None,
			linux: true,
		};
		let rows = default_rows(&paths);
		let data = rows[0].to_file("Shop", '/').expect("file");
		assert_eq!(
			(data.logical_name.as_str(), data.path.as_str()),
			("Shop", "/var/opt/mssql/data/Shop.mdf")
		);
		let log = rows[1].to_file("Shop", '/').expect("file");
		assert_eq!(log.path, "/var/opt/mssql/data/Shop_log.ldf");
		assert_eq!(levels(16, Engine::SqlServer), [160, 150, 140, 130, 120, 110, 100]);
		assert_eq!(levels(12, Engine::AzureSqlDatabase)[0], 170, "Azure reports 12");
	}
}
