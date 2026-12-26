//! The Database Properties page's Files and Filegroups sections: a row per file and filegroup as edited (text fields,
//! so half-typed numbers stay as typed), and the change they make.

use leptos::prelude::*;
use ssmw_domain::database::{
	AddedFile, DatabaseFile, DatabaseProperties, FileChange, Filegroup, FilegroupChange, FilesChange, Growth, MaxSize,
	UserAccess,
};
use ssmw_domain::server::Engine;

/// A file as edited; `current`: as SQL Server has it (`None`: a file to add).
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools, reason = "a file row's independent settings")]
pub(crate) struct FileRow {
	pub(crate) current: Option<DatabaseFile>,
	pub(crate) name: String,
	pub(crate) log: bool,
	pub(crate) filegroup: String,
	pub(crate) path: String,
	/// Megabytes; empty: as it is.
	pub(crate) size: String,
	pub(crate) growth: String,
	pub(crate) percent: bool,
	/// Megabytes; empty: unlimited.
	pub(crate) max: String,
	pub(crate) remove: bool,
	/// A new file's folder, and whether its path still follows its name there (until the path is edited).
	pub(crate) folder: String,
	pub(crate) auto_path: bool,
}

impl FileRow {
	fn of(f: &DatabaseFile) -> Self {
		Self {
			current: Some(f.clone()),
			name: f.name.clone(),
			log: f.kind == "LOG",
			filegroup: f.filegroup.clone().unwrap_or_default(),
			path: f.path.clone(),
			size: String::new(),
			growth: f.growth.to_string(),
			percent: f.growth_percent,
			max: f.max_size_mb.as_deref().map(whole).unwrap_or_default(),
			remove: false,
			folder: String::new(),
			auto_path: false,
		}
	}

	/// A new data or log file, with SSMS's defaults (8 MB, 64 MB growth, unlimited).
	pub(crate) fn new(log: bool, filegroup: String, folder: &str, separator: char) -> Self {
		Self {
			current: None,
			name: String::new(),
			log,
			filegroup,
			path: String::new(),
			size: "8".to_owned(),
			growth: "64".to_owned(),
			percent: false,
			max: String::new(),
			remove: false,
			folder: folder.trim_end_matches(separator).to_owned() + &separator.to_string(),
			auto_path: true,
		}
	}

	/// A new name: a new file's path follows it until the path is edited (`folder/name.ndf` or `.ldf`).
	pub(crate) fn rename(&mut self, name: String) {
		if self.current.is_none() && self.auto_path {
			let ext = if self.log { "ldf" } else { "ndf" };
			self.path = if name.trim().is_empty() {
				String::new()
			} else {
				format!("{}{}.{ext}", self.folder, name.trim())
			};
		}
		self.name = name;
	}

	/// Data, log, or SQL Server's own kind (FILESTREAM, full-text).
	pub(crate) fn kind(&self) -> String {
		match &self.current {
			Some(c) if c.kind != "ROWS" && c.kind != "LOG" => c.kind.clone(),
			_ if self.log => t!("Log").to_owned(),
			_ => t!("Data").to_owned(),
		}
	}

	/// Shown and editable: SQL Server's own kinds of file stay as they are.
	pub(crate) fn editable(&self) -> bool {
		self
			.current
			.as_ref()
			.is_none_or(|c| c.kind == "ROWS" || c.kind == "LOG")
	}

	fn growth(&self) -> Option<Growth> {
		let n: u32 = self.growth.trim().parse().ok()?;
		Some(match (n, self.percent) {
			(0, _) => Growth::None,
			(n, true) => Growth::Percent(n),
			(n, false) => Growth::Megabytes(n),
		})
	}

	/// Empty: unlimited; not a number counts as 0 MB, which the checks refuse.
	fn max(&self) -> MaxSize {
		let text = self.max.trim();
		if text.is_empty() {
			return MaxSize::Unlimited;
		}
		MaxSize::Megabytes(text.parse().unwrap_or(0))
	}

	/// What this row changes (`None`: nothing); `with_paths`: new files name their path (not on Managed Instance).
	fn change(&self, with_paths: bool) -> Option<FileChange> {
		let Some(now) = &self.current else {
			if self.remove {
				return None;
			}
			return Some(FileChange {
				name: self.name.trim().to_owned(),
				added: Some(AddedFile {
					log: self.log,
					filegroup: (!self.log && !self.filegroup.is_empty()).then(|| self.filegroup.clone()),
					path: with_paths.then(|| self.path.trim().to_owned()),
				}),
				size_mb: Some(self.size.trim().parse().unwrap_or(0)),
				growth: Some(self.growth().unwrap_or(Growth::Megabytes(0))),
				max_size: Some(self.max()),
				..FileChange::default()
			});
		};
		let growth = self.growth().filter(|g| {
			*g != match (now.growth, now.growth_percent) {
				(0, _) => Growth::None,
				(n, true) => Growth::Percent(u32::try_from(n).unwrap_or(0)),
				(n, false) => Growth::Megabytes(u32::try_from(n).unwrap_or(0)),
			}
		});
		let max_now = now.max_size_mb.as_deref().map(whole).unwrap_or_default();
		let max = (self.max.trim() != max_now).then(|| self.max());
		let change = FileChange {
			name: now.name.clone(),
			rename: (self.name.trim() != now.name).then(|| self.name.trim().to_owned()),
			size_mb: (!self.size.trim().is_empty()).then(|| self.size.trim().parse().unwrap_or(0)),
			growth,
			max_size: max,
			remove: self.remove,
			..FileChange::default()
		};
		(change
			!= FileChange {
				name: now.name.clone(),
				..FileChange::default()
			})
		.then_some(change)
	}
}

/// `12.00` → `12` (a whole number of megabytes, as typed back).
fn whole(mb: &str) -> String {
	mb.split('.').next().unwrap_or(mb).to_owned()
}

/// A filegroup as edited; `current`: as SQL Server has it (`None`: one to add).
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools, reason = "a filegroup's independent settings")]
pub(crate) struct GroupRow {
	pub(crate) current: Option<Filegroup>,
	pub(crate) name: String,
	pub(crate) default: bool,
	pub(crate) read_only: bool,
	pub(crate) autogrow_all: bool,
	pub(crate) remove: bool,
}

impl GroupRow {
	fn of(g: &Filegroup) -> Self {
		Self {
			current: Some(g.clone()),
			name: g.name.clone(),
			default: g.default,
			read_only: g.read_only,
			autogrow_all: g.autogrow_all,
			remove: false,
		}
	}

	pub(crate) fn new() -> Self {
		Self {
			current: None,
			name: String::new(),
			default: false,
			read_only: false,
			autogrow_all: false,
			remove: false,
		}
	}

	fn change(&self) -> Option<FilegroupChange> {
		let Some(now) = &self.current else {
			return (!self.remove).then(|| FilegroupChange {
				name: self.name.trim().to_owned(),
				add: true,
				make_default: self.default,
				autogrow_all: self.autogrow_all.then_some(true),
				..FilegroupChange::default()
			});
		};
		let change = FilegroupChange {
			name: now.name.clone(),
			make_default: self.default && !now.default,
			read_only: (self.read_only != now.read_only).then_some(self.read_only),
			autogrow_all: (self.autogrow_all != now.autogrow_all).then_some(self.autogrow_all),
			remove: self.remove,
			..FilegroupChange::default()
		};
		(change
			!= FilegroupChange {
				name: now.name.clone(),
				..FilegroupChange::default()
			})
		.then_some(change)
	}
}

/// New data files follow their filegroup: renamed with it, back to PRIMARY when it is left out or removed.
pub(crate) fn follow_groups(rows: &mut [FileRow], old: &str, new: Option<&str>) {
	for r in rows
		.iter_mut()
		.filter(|r| r.current.is_none() && !r.log && r.filegroup == old)
	{
		new.unwrap_or("PRIMARY").clone_into(&mut r.filegroup);
	}
}

/// The rows a database's files and filegroups start as.
pub(crate) fn rows_of(p: &DatabaseProperties) -> (Vec<FileRow>, Vec<GroupRow>) {
	(
		p.files.iter().map(FileRow::of).collect(),
		p.filegroups.iter().map(GroupRow::of).collect(),
	)
}

/// The change the rows make; `with_paths`: new files name their path (SQL Server itself, not Managed Instance).
pub(crate) fn files_change(
	database: &str,
	files: &[FileRow],
	groups: &[GroupRow],
	with_paths: bool,
	close_connections: bool,
	access: UserAccess,
) -> FilesChange {
	FilesChange {
		database: database.to_owned(),
		files: files.iter().filter_map(|f| f.change(with_paths)).collect(),
		filegroups: groups.iter().filter_map(GroupRow::change).collect(),
		close_connections,
		access,
	}
}

/// Tells each Database Properties tab's default-filegroup radios apart (every tab stays in the page).
static RADIO_GROUP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The Files and Filegroups cards; `locked`: why they only show (`None`: they can be changed).
#[allow(clippy::too_many_lines, reason = "two tables of fields")]
pub(crate) fn files_cards(
	rows: RwSignal<Vec<FileRow>>,
	groups: RwSignal<Vec<GroupRow>>,
	locked: Option<String>,
	engine: Engine,
	files: &[DatabaseFile],
) -> impl IntoView {
	let reason = locked.clone();
	let locked = locked.is_some();
	// Managed Instance places new files itself.
	let with_paths = engine == Engine::SqlServer;
	let separator = if files.iter().any(|f| f.path.contains('\\')) {
		'\\'
	} else {
		'/'
	};
	let folder_of = move |log: bool| {
		files
			.iter()
			.find(|f| (f.kind == "LOG") == log)
			.and_then(|f| f.path.rsplit_once(separator).map(|(d, _)| d.to_owned()))
			.unwrap_or_default()
	};
	let (data_folder, log_folder) = (folder_of(false), folder_of(true));
	let radio = format!(
		"default-filegroup-{}",
		RADIO_GROUP.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
	);
	let update = move |i: usize, f: &dyn Fn(&mut FileRow)| {
		rows.update(|r| {
			if let Some(row) = r.get_mut(i) {
				f(row);
			}
		});
	};
	let update_group = move |i: usize, f: &dyn Fn(&mut GroupRow)| {
		groups.update(|g| {
			if let Some(row) = g.get_mut(i) {
				f(row);
			}
		});
	};
	let group_names = move || {
		groups.with(|g| {
			g.iter()
				.filter(|g| !g.remove && !g.name.trim().is_empty())
				.filter(|g| g.current.as_ref().is_none_or(|c| c.kind == "ROWS_FILEGROUP"))
				.map(|g| g.name.trim().to_owned())
				.collect::<Vec<_>>()
		})
	};
	// A row's name in its controls' labels (a new one: by its place).
	let label_of = move |i: usize| {
		rows
			.with(|r| r.get(i).map(|r| r.name.trim().to_owned()))
			.filter(|n| !n.is_empty())
			.unwrap_or_else(|| t!("new file {0}", 0 = i + 1))
	};
	let field = move |i: usize, label: &'static str| t!("{0}: {1}", 0 = label_of(i), 1 = label);
	view! {
		<fieldset class="card">
			<legend>{t!("Files")}</legend>
			{reason.clone().map(|r| view! { <p class="hint">{r}</p> })}
			<div class="table-scroll">
				<table class="details-table file-table" aria-label=t!("Files")>
					<thead>
						<tr>
							<th>{t!("Logical name")}</th>
							<th>{t!("Type")}</th>
							<th>{t!("Filegroup")}</th>
							<th>{t!("Size (MB)")}</th>
							<th>{t!("Growth (0: off)")}</th>
							<th>{t!("Maximum (MB; empty: unlimited)")}</th>
							<th>{t!("Path")}</th>
							<th>
								<span class="visually-hidden">{t!("Remove")}</span>
							</th>
						</tr>
					</thead>
					<tbody>
						<For each=move || 0..rows.with(Vec::len) key=|i| *i let(i)>
							{move || {
								let row = rows.with(|r| r.get(i).cloned());
								let Some(row) = row else { return ().into_any() };
								let fixed = locked || !row.editable();
								let added = row.current.is_none();
								let now_size = row.current.as_ref().map(|c| c.size_mb.clone()).unwrap_or_default();
								view! {
									<tr class:removed=row.remove>
										<td>
											<input
												class="cell-input"
												aria-label=field(i, t!("Logical name"))
												disabled=fixed
												prop:value=move || rows.with(|r| r.get(i).map(|r| r.name.clone()).unwrap_or_default())
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(i, &|r| r.rename(v.clone()));
												}
											/>
										</td>
										<td>{row.kind()}</td>
										<td>
											{if added && !row.log {
												view! {
													<select
														aria-label=field(i, t!("Filegroup"))
														disabled=locked
														prop:value=move || rows.with(|r| r.get(i).map(|r| r.filegroup.clone()).unwrap_or_default())
														on:change=move |ev| {
															let v = event_target_value(&ev);
															update(i, &|r| r.filegroup.clone_from(&v));
														}
													>
														{move || {
															let chosen = rows.with(|r| r.get(i).map(|r| r.filegroup.clone()).unwrap_or_default());
															group_names()
																.into_iter()
																.map(|g| {
																	let selected = g == chosen;
																	let value = g.clone();
																	view! {
																		<option value=value selected=selected>
																			{g}
																		</option>
																	}
																})
																.collect_view()
														}}
													</select>
												}
													.into_any()
											} else {
												view! { {row.filegroup.clone()} }.into_any()
											}}
										</td>
										<td>
											<input
												class="cell-input number"
												inputmode="numeric"
												aria-label=field(i, t!("Size (MB)"))
												disabled=fixed
												placeholder=now_size
												prop:value=move || rows.with(|r| r.get(i).map(|r| r.size.clone()).unwrap_or_default())
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(i, &|r| r.size.clone_from(&v));
												}
											/>
										</td>
										<td class="nowrap">
											<input
												class="cell-input number"
												inputmode="numeric"
												aria-label=field(i, t!("Growth (0: off)"))
												disabled=fixed
												prop:value=move || rows.with(|r| r.get(i).map(|r| r.growth.clone()).unwrap_or_default())
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(i, &|r| r.growth.clone_from(&v));
												}
											/>
											<select
												aria-label=field(i, t!("Growth unit"))
												disabled=fixed
												on:change=move |ev| {
													let pct = event_target_value(&ev) == "pct";
													update(i, &|r| r.percent = pct);
												}
											>
												<option value="mb" selected=!row.percent>
													"MB"
												</option>
												<option value="pct" selected=row.percent>
													"%"
												</option>
											</select>
										</td>
										<td>
											<input
												class="cell-input number"
												inputmode="numeric"
												aria-label=field(i, t!("Maximum size in MB"))
												placeholder=t!("Unlimited")
												disabled=fixed
												prop:value=move || rows.with(|r| r.get(i).map(|r| r.max.clone()).unwrap_or_default())
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(i, &|r| r.max.clone_from(&v));
												}
											/>
										</td>
										<td class="mono">
											{if added && with_paths {
												view! {
													<input
														class="cell-input path"
														dir="ltr"
														aria-label=field(i, t!("Path"))
														disabled=locked
														prop:value=move || rows.with(|r| r.get(i).map(|r| r.path.clone()).unwrap_or_default())
														on:input=move |ev| {
															let v = event_target_value(&ev);
															update(
																i,
																&|r| {
																	r.path.clone_from(&v);
																	r.auto_path = false;
																},
															);
														}
													/>
												}
													.into_any()
											} else {
												view! {
													<bdi dir="ltr">{row.current.as_ref().map(|c| c.path.clone()).unwrap_or_default()}</bdi>
												}
													.into_any()
											}}
										</td>
										<td>
											<label class="check">
												<input
													type="checkbox"
													aria-label=field(i, if added { t!("Leave out") } else { t!("Remove") })
													disabled=fixed
													prop:checked=row.remove
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														update(i, &|r| r.remove = on);
													}
												/>
												{if added { t!("Leave out") } else { t!("Remove") }}
											</label>
										</td>
									</tr>
								}
									.into_any()
							}}
						</For>
					</tbody>
				</table>
			</div>
			<Show when=move || !locked>
				<div class="inline-fields">
					<button
						class="ghost"
						on:click={
							let folder = data_folder.clone();
							move |_| {
								let group = group_names().into_iter().next().unwrap_or_else(|| "PRIMARY".to_owned());
								rows.update(|r| r.push(FileRow::new(false, group, &folder, separator)));
							}
						}
					>
						{ssmw_ui_kit::icon("plus")}
						{t!("Add data file")}
					</button>
					<button
						class="ghost"
						// Managed Instance keeps one log file.
						hidden=!with_paths
						on:click={
							let folder = log_folder.clone();
							move |_| rows.update(|r| r.push(FileRow::new(true, String::new(), &folder, separator)))
						}
					>
						{ssmw_ui_kit::icon("plus")}
						{t!("Add log file")}
					</button>
				</div>
				<p class="hint">
					{t!(
						"A file only grows here (Shrink makes it smaller); a file to remove has to be empty first (Shrink can empty it)."
					)}
				</p>
			</Show>
		</fieldset>
		<fieldset class="card">
			<legend>{t!("Filegroups")}</legend>
			{reason.map(|r| view! { <p class="hint">{r}</p> })}
			<div class="table-scroll">
				<table class="details-table" aria-label=t!("Filegroups")>
					<thead>
						<tr>
							<th>{t!("Name")}</th>
							<th>{t!("Files")}</th>
							<th>{t!("Default")}</th>
							<th>{t!("Read-only")}</th>
							<th>{t!("Grow all files")}</th>
							<th>
								<span class="visually-hidden">{t!("Remove")}</span>
							</th>
						</tr>
					</thead>
					<tbody>
						<For each=move || 0..groups.with(Vec::len) key=|i| *i let(i)>
							{
								let radio = radio.clone();
								move || {
									let row = groups.with(|g| g.get(i).cloned());
									let Some(row) = row else { return ().into_any() };
									let primary = row.current.as_ref().is_some_and(|c| c.name == "PRIMARY");
									let rows_group = row.current.as_ref().is_none_or(|c| c.kind == "ROWS_FILEGROUP");
									let added = row.current.is_none();
									let name = if row.name.trim().is_empty() {
										t!("new filegroup").to_owned()
									} else {
										row.name.trim().to_owned()
									};
									let label = move |what: &'static str| t!("{0}: {1}", 0 = name.clone(), 1 = what);
									let keep_why = (primary || row.default).then(|| t!("PRIMARY and the default filegroup stay."));
									view! {
										<tr class:removed=row.remove>
											<td>
												{if added {
													view! {
														<input
															class="cell-input"
															aria-label=label(t!("Filegroup name"))
															disabled=locked
															prop:value=move || groups.with(|g| g.get(i).map(|g| g.name.clone()).unwrap_or_default())
															on:input=move |ev| {
																let v = event_target_value(&ev);
																let old = groups.with_untracked(|g| g.get(i).map(|g| g.name.trim().to_owned()));
																update_group(i, &|g| g.name.clone_from(&v));
																if let Some(old) = old {
																	rows.update(|r| follow_groups(r, &old, Some(v.trim())));
																}
															}
														/>
													}
														.into_any()
												} else {
													view! { {row.name.clone()} }.into_any()
												}}
											</td>
											<td class="num">{row.current.as_ref().map(|c| c.files.to_string()).unwrap_or_default()}</td>
											<td>
												{rows_group
													.then(|| {
														view! {
															<input
																type="radio"
																name=radio.clone()
																aria-label=label(t!("Default"))
																disabled=locked || row.remove
																prop:checked=row.default
																on:change=move |_| {
																	groups
																		.update(|g| {
																			for (j, r) in g.iter_mut().enumerate() {
																				let data = r.current.as_ref().is_none_or(|c| c.kind == "ROWS_FILEGROUP");
																				if data {
																					r.default = i == j;
																				}
																			}
																		});
																}
															/>
														}
													})}
											</td>
											<td>
												<input
													type="checkbox"
													aria-label=label(t!("Read-only"))
													disabled=locked || primary || added || !rows_group
													prop:checked=row.read_only
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														update_group(i, &|g| g.read_only = on);
													}
												/>
											</td>
											<td>
												<input
													type="checkbox"
													aria-label=label(t!("Grow all files"))
													disabled=locked || !rows_group
													prop:checked=row.autogrow_all
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														update_group(i, &|g| g.autogrow_all = on);
													}
												/>
											</td>
											<td>
												<label class="check" title=keep_why>
													<input
														type="checkbox"
														aria-label=label(if added { t!("Leave out") } else { t!("Remove") })
														disabled=locked || primary || (row.default && !row.remove)
														prop:checked=row.remove
														on:change=move |ev| {
															let on = event_target_checked(&ev);
															let name = groups.with_untracked(|g| g.get(i).map(|g| g.name.trim().to_owned()));
															update_group(i, &|g| g.remove = on);
															if on && let Some(name) = name {
																rows.update(|r| follow_groups(r, &name, None));
															}
														}
													/>
													{if added { t!("Leave out") } else { t!("Remove") }}
												</label>
											</td>
										</tr>
									}
										.into_any()
								}
							}
						</For>
					</tbody>
				</table>
			</div>
			<Show when=move || !locked>
				<button class="ghost" on:click=move |_| groups.update(|g| g.push(GroupRow::new()))>
					{ssmw_ui_kit::icon("plus")}
					{t!("Add filegroup")}
				</button>
				<p class="hint">
					{t!(
						"A new filegroup needs a file before it can be the default; making one read-only needs the database to itself."
					)}
				</p>
			</Show>
		</fieldset>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn file(name: &str, kind: &str, id: i32) -> DatabaseFile {
		DatabaseFile {
			file_id: id,
			name: name.into(),
			kind: kind.into(),
			filegroup: (kind == "ROWS").then(|| "PRIMARY".into()),
			path: format!("/d/{name}"),
			size_mb: "8.00".into(),
			max_size_mb: None,
			growth: 64,
			growth_percent: false,
			state: "ONLINE".into(),
		}
	}

	#[test]
	fn untouched_rows_change_nothing_and_edits_change_only_themselves() {
		let files = vec![file("Shop", "ROWS", 1), file("Shop_log", "LOG", 2)];
		let mut rows: Vec<FileRow> = files.iter().map(FileRow::of).collect();
		assert_eq!(
			files_change("Shop", &rows, &[], true, false, UserAccess::Multi).files,
			[]
		);
		rows[0].size = "100".into();
		rows[1].max = "2048".into();
		let mut added = FileRow::new(false, "PRIMARY".into(), "/d", '/');
		added.rename("Shop2".into());
		assert_eq!(added.path, "/d/Shop2.ndf", "the path follows the name");
		rows.push(added);
		let change = files_change("Shop", &rows, &[], true, false, UserAccess::Multi);
		assert_eq!(change.files.len(), 3);
		assert_eq!(change.files[0].size_mb, Some(100));
		assert_eq!(change.files[0].growth, None, "growth untouched");
		assert_eq!(change.files[1].max_size, Some(MaxSize::Megabytes(2048)));
		assert_eq!(
			change.files[2]
				.added
				.as_ref()
				.and_then(|a| a.filegroup.clone())
				.as_deref(),
			Some("PRIMARY")
		);
		assert_eq!(change.problems(&files, &[]), Vec::<String>::new());
	}
}
