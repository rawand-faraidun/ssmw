//! Restore Database dialog (a document tab): pick the source (a database's backup history, or backup files on the
//! server), review the chain of backup sets, the target and where its files go, then Script or Restore.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::backup::{
	BackupFile, BackupSet, BackupType, Broker, Coverage, FileKind, LogMark, MarkPlace, MediaLabel, MediaProblem, PageId,
	Recovery, RestorePlan, RestoreScope, RestoreStep, StopMark, chain_reaches, format_timestamp, mark_place,
	media_problem, point_in_time, restore_chain, restore_chain_from, restore_chain_to_mark, timestamp_seconds,
};
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::server::{Engine, ServerPaths};
use ssmw_protocol::{BackupCall, ConnectionId, Reply, ServerCall};

use ssmw_ui_kit::{HeadColumn, Sort, SortHead, SortKey, icon, known, sort_rows};

use crate::connection::use_link;
use crate::documents::{RunStep, use_documents};
use crate::features::backup::file_picker::PickMode;
use crate::features::backup::share_transfer::Progress;
use crate::lazy::FilePicker;
use crate::workspace::use_open_servers;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
	Database,
	Files,
	Pages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
	/// The `msdb` backup history of a database.
	History,
	/// Backup files on the SQL Server machine.
	Device,
}

fn kind_text(kind: BackupType) -> &'static str {
	match kind {
		BackupType::Full => t!("Full"),
		BackupType::Differential => t!("Differential"),
		BackupType::Log => t!("Transaction Log"),
	}
}

/// What a backup set holds: its type, and whether that is the whole database.
fn set_text(set: &BackupSet) -> String {
	let mut text = kind_text(set.kind).to_owned();
	text.push_str(match set.coverage {
		Coverage::Database => "",
		Coverage::Files => t!(" (files)"),
		Coverage::Partial => t!(" (partial)"),
	});
	if set.copy_only {
		text.push_str(t!(" (copy-only)"));
	}
	text
}

/// The backup sets' columns, in order.
const SET_COLUMNS: [HeadColumn; 7] = [
	HeadColumn::plain(n!("Restore")),
	HeadColumn::text(n!("Type")),
	HeadColumn::text(n!("Name")),
	HeadColumn::text(n!("Finished")),
	HeadColumn::text(n!("Database")),
	HeadColumn::number(n!("Position")),
	HeadColumn::text(n!("Files")),
];

/// Where each row of the list is in `sets`: ordered on the screen only, a restore goes by their own order.
fn set_order(sets: &[BackupSet], sort: Option<Sort>) -> Vec<usize> {
	let mut order: Vec<usize> = (0..sets.len()).collect();
	sort_rows(&mut order, sort, |&i, column| {
		let set = &sets[i];
		match column {
			1 => SortKey::text(&set_text(set)),
			2 => SortKey::text(&set.name),
			3 => SortKey::text(&set.finished),
			4 => SortKey::text(&set.database),
			5 => SortKey::wide(set.position.into()),
			_ => SortKey::text(&set.files.join(", ")),
		}
	});
	order
}

/// The last part of a path or URL.
fn file_name(path: &str) -> &str {
	path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Where the restore stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Until {
	/// The latest backup, or a point in time.
	Time,
	/// A marked transaction.
	Mark,
}

/// Default new paths for the files when restoring under another name, in the server's data (or log) folder:
/// `<target>.mdf`, `<target>_n.ndf`, `<target>_log[_n].ldf`, and a `<target>_<logical name>` folder for FILESTREAM
/// and full-text containers.
fn relocated(paths: &ServerPaths, target: &str, files: &[BackupFile]) -> Vec<String> {
	let (mut data, mut logs) = (0, 0);
	files
		.iter()
		.map(|file| {
			let folder = match file.kind {
				FileKind::Log => paths.log.clone().or_else(|| paths.data.clone()),
				_ => paths.data.clone(),
			}
			.unwrap_or_else(|| paths.backup_folder());
			let name = match file.kind {
				FileKind::Log => {
					logs += 1;
					if logs == 1 {
						format!("{target}_log.ldf")
					} else {
						format!("{target}_log_{}.ldf", logs - 1)
					}
				}
				FileKind::Data => {
					data += 1;
					if data == 1 {
						format!("{target}.mdf")
					} else {
						format!("{target}_{}.ndf", data - 1)
					}
				}
				FileKind::Other => format!("{target}_{}", file.logical_name),
			};
			paths.join(&folder, &name)
		})
		.collect()
}

/// Backup "files" that are URLs (Azure Blob Storage or S3-compatible).
fn is_url(text: &str) -> bool {
	let t = text.trim_start().to_ascii_lowercase();
	t.starts_with("https://") || t.starts_with("http://") || t.starts_with("s3://")
}

/// `yyyy_mm_dd_hh_mm_ss` now (local time), for file names.
fn stamp() -> String {
	let d = js_sys::Date::new_0();
	format!(
		"{:04}_{:02}_{:02}_{:02}_{:02}_{:02}",
		d.get_full_year(),
		d.get_month() + 1,
		d.get_date(),
		d.get_hours(),
		d.get_minutes(),
		d.get_seconds()
	)
}

/// A backup set on the timeline: position in percent, kind, tooltip.
type Tick = (f64, BackupType, String);

/// A point-in-time timeline: from the oldest full backup to the newest log backup, with a tick per backup set
/// (`(percent, kind, tooltip)`). `None` without log backups after a full one.
#[allow(clippy::cast_precision_loss, reason = "screen positions")]
fn timeline(all: &[BackupSet]) -> Option<(i64, i64, Vec<Tick>)> {
	let secs = |s: &BackupSet| timestamp_seconds(&s.finished);
	let start = all
		.iter()
		.filter(|s| s.kind == BackupType::Full)
		.filter_map(secs)
		.min()?;
	let end = all
		.iter()
		.filter(|s| s.kind == BackupType::Log)
		.filter_map(secs)
		.max()?;
	if end <= start {
		return None;
	}
	let span = (end - start) as f64;
	let ticks = all
		.iter()
		.filter_map(|s| {
			let t = secs(s).filter(|t| *t >= start)?;
			Some((
				(t - start) as f64 / span * 100.0,
				s.kind,
				format!("{} · {}", kind_text(s.kind), s.finished),
			))
		})
		.collect();
	Some((start, end, ticks))
}

#[component]
pub(crate) fn RestoreDialog(doc: u32, connection: ConnectionId, database: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	// Online file and page restores come with the same editions as online index operations.
	let (engine, can_online) = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map_or((Engine::SqlServer, false), |s| {
				let engine = s.info.engine;
				(engine, engine == Engine::SqlServer && s.info.online_index_ops())
			})
	});
	let source = RwSignal::new(if database.is_some() {
		Source::History
	} else {
		Source::Device
	});
	let source_db = RwSignal::new(database.clone().unwrap_or_default());
	let device_files = RwSignal::new(String::new());
	let sets = RwSignal::new(Vec::<BackupSet>::new());
	let chosen = RwSignal::new(Vec::<bool>::new());
	let sort = RwSignal::new(None::<Sort>);
	let stop_at = RwSignal::new(String::new());
	let target = RwSignal::new(database.unwrap_or_default());
	let files = RwSignal::new(Vec::<BackupFile>::new());
	let moves = RwSignal::new(Vec::<String>::new());
	let paths = RwSignal::new(ServerPaths::default());
	let replace = RwSignal::new(false);
	let recovery = RwSignal::new(Recovery::Recovery);
	let tail_log = RwSignal::new(None::<String>);
	let close_connections = RwSignal::new(false);
	let checksum = RwSignal::new(false);
	let step_by_step = RwSignal::new(false);
	let (keep_replication, keep_cdc, restricted) = (RwSignal::new(false), RwSignal::new(false), RwSignal::new(false));
	let broker = RwSignal::new(Broker::Disabled);
	// SQL Server takes these only when the database is brought back for use.
	let recovers = move || recovery.with(|r| *r == Recovery::Recovery);
	let error = RwSignal::new(None::<String>);
	let loading = RwSignal::new(false);
	let picking = RwSignal::new(false);
	// Backup shares (folders SSMW and SQL Server both reach): a .bak file from this computer can be uploaded there.
	let shares = RwSignal::new(Vec::<String>::new());
	let upload_progress = RwSignal::new(None::<Progress>);
	// The upload stops with the window; what arrived is kept for a day.
	let stop_upload = StoredValue::new_local(crate::features::backup::share_transfer::Stop::default());
	on_cleanup(move || {
		let _ = stop_upload.try_with_value(crate::features::backup::share_transfer::Stop::stop);
	});
	spawn_local(async move {
		if let Ok(list) = crate::api::get::<Vec<String>>("/api/shares").await {
			let _ = shares.try_set(list);
		}
	});

	spawn_local(async move {
		if let Ok(Reply::ServerPaths(p)) = api.call(ServerCall::Paths { connection }).await {
			let _ = paths.try_set(p);
		}
	});

	// Stop at a marked transaction: one the server remembers, or a name typed in (backups from another server).
	let until = RwSignal::new(Until::Time);
	let marks = RwSignal::new(None::<Vec<LogMark>>);
	let mark = RwSignal::new(StopMark::default());
	let picked = Memo::new(move |_| {
		let m = mark.get();
		marks.with(|all| {
			all
				.as_ref()?
				.iter()
				.find(|x| x.name == m.mark && Some(&x.time) == m.after.as_ref())
				.cloned()
		})
	});

	// Which sets belong to the chain (as of the point in time) — preselected like SSMS.
	let select_chain = move || {
		let all = sets.get_untracked();
		let chain = if until.get_untracked() == Until::Mark {
			match picked.get_untracked() {
				Some(m) => restore_chain_to_mark(&all, &m.lsn),
				None => restore_chain(&all, mark.with_untracked(|m| m.after.clone()).as_deref()),
			}
		} else {
			let at = stop_at.get_untracked();
			restore_chain(&all, Some(at.trim()).filter(|t| !t.is_empty()))
		};
		chosen.set(all.iter().map(|s| chain.contains(s)).collect());
	};
	let scope_files = RwSignal::new(Vec::<String>::new());
	// The files of the chosen full backup, with default new paths.
	let load_files = move || {
		let Some(full) = sets.with_untracked(|all| {
			chosen.with_untracked(|c| {
				all
					.iter()
					.zip(c)
					.find(|(s, on)| **on && s.kind == BackupType::Full)
					.map(|(s, _)| s.clone())
			})
		}) else {
			files.set(Vec::new());
			return;
		};
		spawn_local(async move {
			let call = BackupCall::Files {
				connection,
				files: full.files.clone(),
				url: full.url,
				position: full.position,
			};
			if let Ok(Reply::BackupFiles(list)) = api.call(call).await {
				let same = full.database.eq_ignore_ascii_case(&target.get_untracked());
				let new_paths: Vec<String> = if same {
					list.iter().map(|f| f.physical_name.clone()).collect()
				} else {
					relocated(&paths.get_untracked(), &target.get_untracked(), &list)
				};
				let _ = moves.try_set(new_paths);
				scope_files.update(|chosen| {
					chosen.retain(|name| list.iter().any(|f| f.present && f.logical_name == *name));
				});
				let _ = files.try_set(list);
			}
		});
	};
	// The media set each backup file says it belongs to: a missing stripe is told before the restore fails on it.
	let labels = RwSignal::new(Vec::<MediaLabel>::new());
	let load_labels = move |files: Vec<String>, url: bool| {
		labels.set(Vec::new());
		spawn_local(async move {
			if let Ok(Reply::MediaLabels(list)) = api.call(BackupCall::Labels { connection, files, url }).await {
				let _ = labels.try_set(list);
			}
		});
	};
	let load = move || {
		error.set(None);
		labels.set(Vec::new());
		// Marked transactions belong to the database read before.
		marks.set(None);
		mark.set(StopMark::default());
		loading.set(true);
		let call = match source.get_untracked() {
			Source::History => BackupCall::History {
				connection,
				database: source_db.get_untracked(),
			},
			Source::Device => BackupCall::Sets {
				connection,
				files: device_files
					.get_untracked()
					.lines()
					.map(str::trim)
					.filter(|l| !l.is_empty())
					.map(str::to_owned)
					.collect(),
				url: is_url(&device_files.get_untracked()),
			},
		};
		if let BackupCall::Sets { files, url, .. } = &call
			&& !files.is_empty()
		{
			load_labels(files.clone(), *url);
		}
		spawn_local(async move {
			let result = api.call(call).await;
			let _ = loading.try_set(false);
			match result {
				Ok(Reply::BackupSets(mut list)) => {
					// Oldest first, as they are restored.
					list.sort_by(|a, b| a.finished.cmp(&b.finished).then(a.position.cmp(&b.position)));
					if target.get_untracked().is_empty()
						&& let Some(first) = list.first()
					{
						target.set(first.database.clone());
					}
					sets.set(list);
					select_chain();
					load_files();
				}
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
		});
	};
	if source.get_untracked() == Source::History {
		load();
	}

	// A file or page restore from the full backup at `i`: its chain. `false` if that isn't a full backup.
	let start_from = move |i: usize| {
		let all = sets.get_untracked();
		let Some(full) = all.get(i).filter(|s| s.kind == BackupType::Full) else {
			return false;
		};
		let full = full.clone();
		let choose = move |all: &[BackupSet], chain: &[BackupSet]| {
			let _ = chosen.try_set(all.iter().map(|s| chain.contains(s)).collect());
			load_files();
		};
		let chain = restore_chain_from(&all, &full, None);
		choose(&all, &chain);
		// A differential of some files may hold fewer of them than the backup it is based on: then the log backups
		// do without it.
		if let Some(diff) = chain
			.into_iter()
			.find(|s| s.kind == BackupType::Differential && s.coverage == Coverage::Files)
		{
			spawn_local(async move {
				let present = async |set: &BackupSet| {
					let call = BackupCall::Files {
						connection,
						files: set.files.clone(),
						url: set.url,
						position: set.position,
					};
					match api.call(call).await {
						Ok(Reply::BackupFiles(list)) => list
							.into_iter()
							.filter(|f| f.present)
							.map(|f| f.logical_name)
							.collect::<Vec<_>>(),
						_ => Vec::new(),
					}
				};
				let (base, later) = (present(&full).await, present(&diff).await);
				if base.iter().any(|f| !later.contains(f)) && sets.try_with_untracked(|now| *now == all) == Some(true) {
					let without: Vec<BackupSet> = all.iter().filter(|s| **s != diff).cloned().collect();
					choose(&all, &restore_chain_from(&without, &full, None));
				}
			});
		}
		true
	};

	// What to restore: the whole database, some of its files, or damaged pages (both in place).
	let what = RwSignal::new(What::Database);
	let pages = RwSignal::new(String::new());
	let after_log = RwSignal::new(String::new());
	let online = RwSignal::new(false);
	let pages_note = RwSignal::new(None::<String>);
	let load_pages = move || {
		let database = target.get_untracked();
		spawn_local(async move {
			let note = match api.call(BackupCall::SuspectPages { connection, database }).await {
				Ok(Reply::SuspectPages(list)) if list.is_empty() => {
					t!("No damaged pages are recorded for this database.").to_owned()
				}
				Ok(Reply::SuspectPages(list)) => {
					let text = list.iter().map(|p| p.page.to_string()).collect::<Vec<_>>().join(", ");
					let _ = pages.try_set(text);
					list
						.iter()
						.map(|p| {
							t!(
								"{0} ({1}, {2}×, last {3})",
								0 = p.page,
								1 = p.event,
								2 = p.errors,
								3 = p.last_seen
							)
						})
						.collect::<Vec<_>>()
						.join("; ")
				}
				Ok(_) => String::new(),
				Err(e) => e.message,
			};
			let _ = pages_note.try_set(Some(note));
		});
	};
	let load_marks = move || {
		// Marks are kept under the name of the database the backups came from.
		let database = sets
			.with_untracked(|s| s.first().map(|s| s.database.clone()))
			.unwrap_or_else(|| source_db.get_untracked());
		marks.set(None);
		spawn_local(async move {
			let list = match api.call(BackupCall::Marks { connection, database }).await {
				Ok(Reply::LogMarks(list)) => list,
				Ok(_) => Vec::new(),
				Err(e) => {
					let _ = error.try_set(Some(e.message));
					Vec::new()
				}
			};
			if marks.try_set(Some(list)).is_none() {
				if mark.with_untracked(|m| m.mark.is_empty())
					&& let Some(newest) = marks.with_untracked(|m| m.as_ref().and_then(|m| m.first().cloned()))
				{
					mark.update(|m| {
						m.mark = newest.name;
						m.after = Some(newest.time);
					});
				}
				select_chain();
				load_files();
			}
		});
	};
	let chosen_sets = move || -> Vec<BackupSet> {
		sets.with(|all| {
			chosen.with(|c| {
				all
					.iter()
					.zip(c)
					.filter(|(_, on)| **on)
					.map(|(s, _)| s.clone())
					.collect()
			})
		})
	};
	// The tail of the log belongs to the database the backups came from: only when restoring over it.
	let tail_possible = move || {
		chosen_sets()
			.first()
			.is_some_and(|full| full.database.eq_ignore_ascii_case(target.get().trim()))
	};
	let stop_mark = move || (until.get() == Until::Mark).then(|| mark.get());
	// RESTORE … WITH CHECKSUM fails on a set written without checksums.
	let checksums_possible = move || {
		let chosen = chosen_sets();
		!chosen.is_empty() && chosen.iter().all(|s| s.has_checksums)
	};
	let plan = move || {
		let steps: Vec<RestoreStep> = sets.with(|all| {
			chosen.with(|c| {
				all
					.iter()
					.zip(c)
					.filter(|(_, on)| **on)
					.map(|(s, _)| RestoreStep::from(s))
					.collect()
			})
		});
		let relocate: Vec<(String, String)> = files.with(|f| {
			moves.with(|m| {
				f.iter()
					.zip(m)
					.filter(|(file, to)| file.physical_name != **to)
					.map(|(file, to)| (file.logical_name.clone(), to.clone()))
					.collect()
			})
		});
		let at = stop_at.get();
		let scope = match what.get() {
			What::Database => RestoreScope::Database,
			What::Files => RestoreScope::Files(scope_files.get()),
			What::Pages => RestoreScope::Pages(PageId::parse_list(&pages.get()).unwrap_or_default()),
		};
		if scope != RestoreScope::Database {
			// In place, offline, to the latest point: tail-log first, the chain, the tail restored last. Files may
			// move (a lost disk); only the chosen files' new paths count.
			let chosen_files = scope_files.get();
			return RestorePlan {
				relocate: relocate
					.into_iter()
					.filter(|(logical, _)| chosen_files.contains(logical))
					.collect(),
				tail_log_backup: Some(after_log.get()).filter(|f| !f.trim().is_empty()),
				checksum: checksum.get() && checksums_possible(),
				managed_instance: engine == Engine::AzureSqlManagedInstance,
				scope,
				online: online.get(),
				..RestorePlan::new(&target.get(), steps)
			};
		}
		RestorePlan {
			relocate,
			replace: replace.get(),
			recovery: recovery.get(),
			stop_at: Some(at.trim().to_owned()).filter(|t| !t.is_empty() && until.get() == Until::Time),
			stop_mark: stop_mark(),
			keep_replication: keep_replication.get() && recovers(),
			keep_cdc: keep_cdc.get() && recovers(),
			broker: if recovers() { broker.get() } else { Broker::Disabled },
			restricted_user: restricted.get(),
			tail_log_backup: tail_log.get().filter(|_| tail_possible()),
			close_connections: close_connections.get(),
			checksum: checksum.get() && checksums_possible(),
			managed_instance: engine == Engine::AzureSqlManagedInstance,
			..RestorePlan::new(&target.get(), steps)
		}
	};
	// RESTORE VERIFYONLY of the chosen sets, in a query window (the dialog stays open).
	let verify = move || {
		let text = ssmw_scripting::restore::verify_script(&plan().steps, checksums_possible());
		if let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		{
			crate::notify::ask();
			docs.open_query_and_run(connection, server, Some("master".to_owned()), text);
		}
	};
	// DBCC CHECKDB in a query window (not run: it reads the whole database); "Load damaged pages" lists what it finds.
	let check = move || {
		let text = ssmw_scripting::restore::check_script(&target.get_untracked());
		if let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		{
			docs.open_query(connection, server, Some("master".to_owned()), Some(text));
		}
	};
	let problems = move || {
		let plan = plan();
		let mut out = plan.problems();
		match labels.with(|l| media_problem(l)) {
			Some(MediaProblem::Mixed) => {
				out.push(
					t!("These files belong to different backups. Keep the files of one backup, then read the backup sets again.")
						.to_owned(),
				);
			}
			Some(MediaProblem::Missing { parts, missing }) => out.push(t!(
				"The backup is split over {parts} files. Add the missing ones ({missing}), then read the backup sets again.",
				parts = parts,
				missing = missing.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
			)),
			Some(MediaProblem::Repeated(part)) => out.push(t!(
				"Two of the files hold the same part ({part}) of the backup: keep one of them, then read the backup sets again.",
				part = part
			)),
			None => {}
		}
		if plan.stop_mark.is_some()
			&& let Some(m) = picked.get()
		{
			match sets.with(|all| mark_place(all, &chosen_sets(), &m)) {
				MarkPlace::Held => {}
				MarkPlace::Tail if plan.tail_log_backup.is_some() => {}
				MarkPlace::Tail => {
					out.push(t!("No log backup holds this transaction yet: take a tail-log backup first.").to_owned());
				}
				MarkPlace::Unreachable => out.push(
					t!(
						"The log backups up to this transaction aren't all chosen, or it belongs to an earlier database of the same name."
					)
					.to_owned(),
				),
			}
		}
		if plan.scope != RestoreScope::Database {
			if !tail_possible() {
				out.push(t!("Files and pages are restored into the database the backups came from.").to_owned());
			}
			// Every log backup up to the newest, or the tail can't be applied.
			let newest_log = sets.with(|all| {
				all
					.iter()
					.filter(|s| s.kind == BackupType::Log)
					.max_by(|a, b| a.finished.cmp(&b.finished))
					.cloned()
			});
			let last_chosen = chosen_sets().into_iter().rev().find(|s| s.kind == BackupType::Log);
			if newest_log.is_some() && newest_log != last_chosen {
				out.push(t!("Choose every log backup up to the newest one.").to_owned());
			}
			if let (true, RestoreScope::Files(chosen)) = (plan.online, &plan.scope)
				&& files.with(|f| {
					f.iter()
						.any(|f| f.filegroup.eq_ignore_ascii_case("PRIMARY") && chosen.contains(&f.logical_name))
				}) {
				out.push(t!("Files of the PRIMARY filegroup can't be restored while the database is online.").to_owned());
			}
			if what.get() == What::Pages && PageId::parse_list(&pages.get()).is_none() {
				out.push(t!("Pages are written file:page, separated by commas (1:57, 1:202).").to_owned());
			}
		}
		// A point in time past the last log backup: SQL Server would stop early and leave the database restoring.
		if let Some(at) = plan.stop_at.as_deref().filter(|a| point_in_time(a).is_some())
			&& plan.tail_log_backup.is_none()
			&& !chain_reaches(&chosen_sets(), at)
		{
			out.push(t!(
				"No chosen log backup reaches {at}. Choose an earlier time, or take a tail-log backup first.",
				at = at
			));
		}
		out
	};
	let run_or_script = move |run: bool| {
		let Ok(text) = ssmw_scripting::restore::restore_script(&plan()) else {
			return;
		};
		let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		else {
			return;
		};
		// From master: a window in the database being restored would keep it busy.
		let master = Some("master".to_owned());
		if run {
			crate::notify::ask();
			let steps = if step_by_step.get_untracked() && what.get_untracked() == What::Database {
				ssmw_scripting::restore::restore_steps(&plan()).unwrap_or_default()
			} else {
				Vec::new()
			};
			if steps.len() > 1 {
				let steps = steps
					.into_iter()
					.map(|s| RunStep {
						title: if s.backs_up {
							t!("back up the tail of the log").to_owned()
						} else {
							format!(
								"{} · {} ({})",
								kind_text(s.kind),
								s.files.first().map(|f| file_name(f)).unwrap_or_default(),
								s.position
							)
						},
						text: s.text,
					})
					.collect();
				docs.open_query_steps(connection, server, master, steps);
			} else {
				docs.open_query_and_run_then(connection, server, master, text, ObjectKind::DatabasesFolder);
			}
			docs.close(doc);
		} else {
			docs.open_query(connection, server, master, Some(text));
		}
	};
	let confirm = ssmw_ui_kit::use_confirm();
	let finish = move |run: bool| {
		if !run {
			run_or_script(false);
			return;
		}
		let question = t!(
			"Restore {database}? Until it is done nobody else can use it, and what it holds now is replaced.",
			database = target.get_untracked()
		);
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Restore"), false, move || {
			run_or_script(true);
		});
	};
	let tail_default = move || {
		let p = paths.get_untracked();
		p.join(
			&p.backup_folder(),
			&format!("{}_LogBackup_{}.trn", target.get_untracked(), stamp()),
		)
	};

	view! {
		<div class="page-form restore-dialog" role="form" aria-label=t!("Restore Database")>
			<header class="page-head">
				<h2>{t!("Restore Database")}</h2>
				<p class="hint">{t!("Backup files are read on the SQL Server machine.")}</p>
			</header>

			<fieldset class="card">
				<legend>{t!("Source")}</legend>
				<div class="segmented" role="radiogroup" aria-label=t!("Restore from")>
					<label class="segment">
						<input
							type="radio"
							name="source"
							prop:checked=move || source.get() == Source::History
							on:change=move |_| source.set(Source::History)
						/>
						{t!("Database (backup history)")}
					</label>
					<label class="segment">
						<input
							type="radio"
							name="source"
							prop:checked=move || source.get() == Source::Device
							on:change=move |_| source.set(Source::Device)
						/>
						{t!("Backup files")}
					</label>
				</div>
				<Show
					when=move || source.get() == Source::History
					fallback=move || {
						view! {
							<label>
								{t!("Backup files (one per line; several for a striped backup)")}
								<textarea
									rows="2"
									prop:value=move || device_files.get()
									on:input=move |ev| device_files.set(event_target_value(&ev))
								/>
							</label>
							<div class="inline-fields">
								<button class="ghost" title=t!("Find a backup file on the server") on:click=move |_| picking.set(true)>
									{t!("Browse…")}
								</button>
								<Show when=move || !shares.with(Vec::is_empty)>
									<label
										class="button-like ghost"
										title=t!("Upload a backup file from this computer to the backup share")
									>
										{t!("Upload…")}
										<input
											type="file"
											class="visually-hidden"
											accept=".bak,.trn,.dif"
											disabled=move || upload_progress.get().is_some()
											on:change=move |ev| {
												let input: web_sys::HtmlInputElement = event_target(&ev);
												let Some(file) = input.files().and_then(|f| f.get(0)) else {
													return;
												};
												let Some(folder) = shares.with_untracked(|s| s.first().cloned()) else {
													return;
												};
												input.set_value("");
												error.set(None);
												upload_progress.set(Some(Progress::Sending(0.0)));
												let stop = crate::features::backup::share_transfer::Stop::default();
												stop_upload.set_value(stop.clone());
												spawn_local(async move {
													let result = crate::features::backup::share_transfer::upload(
															&folder,
															&file,
															&stop,
															move |p| {
																let _ = upload_progress.try_set(Some(p));
															},
														)
														.await;
													let closed = upload_progress.try_set(None).is_some();
													match result {
														Ok(Some(path)) if !closed => {
															device_files.set(path);
															load();
														}
														Ok(None) if !closed => {
															crate::features::backup::share_transfer::discard(&folder, &file).await;
														}
														Err(e) => {
															let _ = error.try_set(Some(e));
														}
														Ok(_) => {}
													}
												});
											}
										/>
									</label>
								</Show>
								<Show when=move || upload_progress.get().is_some()>
									<progress
										max="1"
										aria-label=t!("Upload")
										prop:value=move || upload_progress.get().map_or(0.0, Progress::part)
									/>
									<span class="hint">
										{move || {
											let percent = |part: f64| format!("{:.0}", part * 100.0);
											match upload_progress.get() {
												Some(Progress::Waiting(part)) => {
													t!("Connection lost at {0} %, trying again…", 0 = percent(part))
												}
												now => t!("Uploading… {0} %", 0 = percent(now.map_or(0.0, Progress::part))),
											}
										}}
									</span>
									<button
										class="ghost"
										on:click=move |_| stop_upload.with_value(crate::features::backup::share_transfer::Stop::stop)
									>
										{t!("Cancel upload")}
									</button>
								</Show>
							</div>
						}
					}
				>
					<label>
						{t!("Database")}
						<input prop:value=move || source_db.get() on:input=move |ev| source_db.set(event_target_value(&ev)) />
					</label>
				</Show>
				<div class="inline-fields at-end">
					<button disabled=move || loading.get() on:click=move |_| load()>
						{move || if loading.get() { t!("Reading…") } else { t!("Read backup sets") }}
					</button>
					<label class="inline">
						{t!("Restore up to")}
						<select
							disabled=move || what.get() != What::Database
							on:change=move |ev| {
								let mark = event_target_value(&ev) == "mark";
								until.set(if mark { Until::Mark } else { Until::Time });
								if mark && marks.with_untracked(Option::is_none) {
									load_marks();
								}
								select_chain();
								load_files();
							}
						>
							<option value="time" selected=move || until.get() == Until::Time>
								{t!("The latest backup, or a point in time")}
							</option>
							<option value="mark" selected=move || until.get() == Until::Mark>
								{t!("A marked transaction")}
							</option>
						</select>
					</label>
					<Show when=move || until.get() == Until::Time>
						<label class="inline">
							{t!("Restore to a point in time")}
							<input
								placeholder=t!("yyyy-mm-dd hh:mm:ss (latest when empty)")
								prop:value=move || stop_at.get()
								on:change=move |ev| {
									stop_at.set(event_target_value(&ev));
									select_chain();
								}
							/>
						</label>
					</Show>
				</div>
				<Show when=move || until.get() == Until::Mark>
					<div class="inline-fields at-end">
						<Show when=move || marks.with(|m| m.as_ref().is_some_and(|m| !m.is_empty()))>
							<label class="inline">
								{t!("Marked transactions")}
								<select on:change=move |ev| {
									let chosen = event_target_value(&ev)
										.parse::<usize>()
										.ok()
										.and_then(|i| marks.with_untracked(|m| m.as_ref()?.get(i).cloned()));
									mark
										.update(|m| {
											m.after = chosen.as_ref().map(|c| c.time.clone());
											m.mark = chosen.map(|c| c.name).unwrap_or_default();
										});
									select_chain();
									load_files();
								}>
									<option value="" selected=move || picked.with(Option::is_none)>
										{t!("Type a name…")}
									</option>
									{move || {
										marks
											.get()
											.unwrap_or_default()
											.into_iter()
											.enumerate()
											.map(|(i, m)| {
												let mut label = format!("{} · {}", m.name, m.time.replace('T', " "));
												if !m.description.is_empty() {
													label = format!("{label} · {}", m.description);
												}
												view! {
													<option value=i selected=move || picked.with(|p| p.as_ref() == Some(&m))>
														{label}
													</option>
												}
											})
											.collect_view()
									}}
								</select>
							</label>
						</Show>
						<Show when=move || marks.with(Option::is_some) && picked.with(Option::is_none)>
							<label class="inline">
								{t!("Transaction name")}
								<input
									placeholder=t!("name of the mark, or lsn:number")
									prop:value=move || mark.with(|m| m.mark.clone())
									on:input=move |ev| mark.update(|m| m.mark = event_target_value(&ev))
								/>
							</label>
							<label class="inline">
								{t!("At or after (optional)")}
								<input
									placeholder=t!("yyyy-mm-dd hh:mm:ss")
									prop:value=move || mark.with(|m| m.after.clone().unwrap_or_default())
									on:change=move |ev| {
										let at = event_target_value(&ev);
										mark.update(|m| m.after = Some(at.trim().to_owned()).filter(|t| !t.is_empty()));
										select_chain();
									}
								/>
							</label>
						</Show>
						<label class="check">
							<input
								type="checkbox"
								prop:checked=move || mark.with(|m| m.before)
								on:change=move |ev| mark.update(|m| m.before = event_target_checked(&ev))
							/>
							{t!("Stop just before it")}
						</label>
					</div>
					<Show when=move || marks.with(|m| m.as_ref().is_some_and(Vec::is_empty))>
						<p class="hint">
							{t!(
								"This server remembers no marked transactions of that database. Type the name used with BEGIN TRANSACTION … WITH MARK, and choose the log backups up to the one that holds it."
							)}
						</p>
					</Show>
				</Show>
				<Show when=move || labels.with(|l| l.iter().any(|l| l.parts > 1 || !l.name.is_empty()))>
					<ul class="hint media-labels" aria-label=t!("Backup files")>
						{move || {
							labels
								.get()
								.into_iter()
								.map(|l| {
									let text = t!(
										"{0}: file {1} of {2}, written {3}", 0 = file_name(&l.file), 1 = l.part, 2 = l.parts, 3 = l.written
									);
									let more = [l.name, l.description, l.software]
										.into_iter()
										.filter(|more| !more.is_empty())
										.map(|more| {
											view! {
												" · "
												<bdi>{more}</bdi>
											}
										})
										.collect_view();
									view! { <li>{text} {more}</li> }
								})
								.collect_view()
						}}
					</ul>
				</Show>
				<Show when=move || error.get().is_some()>
					<p class="auth-error" role="alert">
						{move || error.get()}
					</p>
				</Show>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Backup sets to restore")}</legend>
				{move || {
					sets
						.with(|all| timeline(all))
						.filter(|_| until.get() == Until::Time)
						.map(|(start, end, ticks)| {
							view! {
								<div class="timeline">
									<div class="timeline-track" aria-hidden="true">
										{ticks
											.into_iter()
											.map(|(left, kind, title)| {
												let class = match kind {
													BackupType::Full => "tick tick-full",
													BackupType::Differential => "tick tick-diff",
													BackupType::Log => "tick tick-log",
												};
												view! { <span class=class style:left=format!("{left:.2}%") title=title /> }
											})
											.collect_view()}
									</div>
									<input
										type="range"
										aria-label=t!("Point in time")
										min=start
										max=end
										step="1"
										prop:value=move || {
											stop_at.with(|t| timestamp_seconds(t)).unwrap_or(end).clamp(start, end).to_string()
										}
										on:input=move |ev| {
											if let Ok(v) = event_target_value(&ev).parse::<i64>() {
												stop_at.set(if v >= end { String::new() } else { format_timestamp(v) });
												select_chain();
											}
										}
										on:change=move |_| load_files()
									/>
									<div class="timeline-ends hint">
										<span>{format_timestamp(start)}</span>
										<span>{move || stop_at.get()}</span>
										<span>{t!("{0} (latest)", 0 = format_timestamp(end))}</span>
									</div>
								</div>
							}
						})
				}}
				<table class="details-table sets-table">
					<thead>
						<SortHead columns=SET_COLUMNS.to_vec() sort=sort />
					</thead>
					<tbody>
						<For each=move || sets.with(|s| set_order(s, sort.get())) key=|i| *i let:i>
							{move || {
								sets
									.with(|all| all.get(i).cloned())
									.map(|s| {
										let whole = s.coverage == Coverage::Database;
										view! {
											<tr class:dimmed=s.copy_only>
												<td>
													<input
														type="checkbox"
														aria-label=t!("Restore set {0}", 0 = i + 1)
														disabled=move || what.get() == What::Database && !whole
														prop:checked=move || chosen.with(|c| c.get(i).copied().unwrap_or(false))
														on:change=move |ev| {
															let on = event_target_checked(&ev);
															if on && what.get_untracked() != What::Database && start_from(i) {
																return;
															}
															chosen
																.update(|c| {
																	if let Some(slot) = c.get_mut(i) {
																		*slot = on;
																	}
																});
															load_files();
														}
													/>
												</td>
												<td>{set_text(&s)}</td>
												<td>{s.name.clone()}</td>
												<td>{s.finished.clone()}</td>
												<td>{s.database.clone()}</td>
												<td class="num">{s.position}</td>
												<td class="hint">{s.files.join(", ")}</td>
											</tr>
										}
									})
							}}
						</For>
					</tbody>
				</table>
				<Show when=move || sets.with(Vec::is_empty) && !loading.get()>
					<p class="empty">{t!("No backup sets yet — read them from the source above.")}</p>
				</Show>
				<Show when=move || {
					what.get() == What::Database && sets.with(|s| s.iter().any(|s| s.coverage != Coverage::Database))
				}>
					<p class="hint">
						{t!("Backups of some files can't restore the whole database: choose Files or Pages below to use them.")}
					</p>
				</Show>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("What to restore")}</legend>
				<div class="segmented" role="radiogroup" aria-label=t!("What to restore")>
					{[(What::Database, t!("Whole database")), (What::Files, t!("Files")), (What::Pages, t!("Pages"))]
						.into_iter()
						.map(|(w, label)| {
							view! {
								<label class="segment">
									<input
										type="radio"
										name="what"
										prop:checked=move || what.get() == w
										on:change=move |_| {
											what.set(w);
											if w != What::Database {
												if after_log.with_untracked(String::is_empty) {
													after_log.set(tail_default());
												}
												stop_at.set(String::new());
												until.set(Until::Time);
											}
											select_chain();
											load_files();
										}
									/>
									{label}
								</label>
							}
						})
						.collect_view()}
				</div>
				<Show when=move || what.get() != What::Database>
					<Show when=move || can_online>
						<label class="check">
							<input
								type="checkbox"
								prop:checked=move || online.get()
								on:change=move |ev| online.set(event_target_checked(&ev))
							/>
							{t!("Keep the database online (Enterprise)")}
						</label>
					</Show>
					<Show when=move || online.get()>
						<p class="hint">
							{t!(
								"In place, up to now, while others keep working: the chosen backup sets, then a log backup of what was written meanwhile (copy-only). Pause scheduled log backups until it is done. The files or pages being restored can't be read until then. Needs the FULL or BULK_LOGGED recovery model."
							)}
						</p>
					</Show>
					<Show when=move || !online.get()>
						<p class="hint">
							{t!(
								"In place, into the database the backups came from, up to now, with the database offline (single-user): a tail-log backup first (copy-only, so the log chain stays as it was), the chosen backup sets, then the tail. Needs the FULL or BULK_LOGGED recovery model."
							)}
						</p>
					</Show>
					<Show when=move || what.get() == What::Files>
						<div class="options-checks">
							{move || {
								files
									.get()
									.into_iter()
									.filter(|f| f.kind != FileKind::Log && f.present)
									.map(|f| {
										let (check, toggle) = (f.logical_name.clone(), f.logical_name.clone());
										view! {
											<label class="check">
												<input
													type="checkbox"
													prop:checked=move || scope_files.with(|c| c.contains(&check))
													on:change=move |ev| {
														let on = event_target_checked(&ev);
														scope_files
															.update(|c| {
																c.retain(|x| *x != toggle);
																if on {
																	c.push(toggle.clone());
																}
															});
													}
												/>
												{t!(
													"{0} ({1}, filegroup {2}{3})", 0 = f.logical_name, 1 = f.physical_name, 2 = if f.filegroup.is_empty() { "—" } else { &f.filegroup }, 3 = if f.read_only { t!(", read-only") } else { "" }
												)}
											</label>
										}
									})
									.collect_view()
							}}
						</div>
					</Show>
					<Show when=move || what.get() == What::Pages>
						<div class="inline-fields">
							<input
								class="grow"
								aria-label=t!("Pages")
								placeholder=t!("file:page, … e.g. 1:57, 1:202")
								prop:value=move || pages.get()
								on:input=move |ev| pages.set(event_target_value(&ev))
							/>
							<button class="ghost" on:click=move |_| load_pages()>
								{t!("Load damaged pages")}
							</button>
							<button
								class="ghost"
								title=t!(
									"Opens a DBCC CHECKDB script that reads the whole database. The damaged pages it finds can then be loaded here."
								)
								disabled=move || target.with(|t| t.trim().is_empty())
								on:click=move |_| check()
							>
								{t!("Find damaged pages")}
							</button>
						</div>
						{move || pages_note.get().map(|n| view! { <p class="hint">{n}</p> })}
					</Show>
					<label>
						{move || {
							if online.get() { t!("Log backup (taken at the end)") } else { t!("Tail-log backup (taken first)") }
						}}
						<input
							aria-label=t!("Tail-log backup file")
							prop:value=move || after_log.get()
							on:input=move |ev| after_log.set(event_target_value(&ev))
						/>
					</label>
				</Show>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Target")}</legend>
				<label>
					{t!("Database")}
					<input
						aria-label=t!("Target database")
						prop:value=move || target.get()
						on:change=move |ev| {
							target.set(event_target_value(&ev));
							load_files();
						}
					/> <span class="hint">{t!("A new name restores a copy; the files below move to new names.")}</span>
				</label>
				<table class="details-table files-table">
					<thead>
						<tr>
							<th>{t!("Logical name")}</th>
							<th>{t!("Type")}</th>
							<th>{t!("Original file")}</th>
							<th>{t!("Restore as")}</th>
						</tr>
					</thead>
					<tbody>
						<For each=move || 0..files.with(Vec::len) key=|i| *i let:i>
							{move || {
								files
									.with(|all| all.get(i).cloned())
									.map(|f| {
										view! {
											<tr>
												<td>{f.logical_name.clone()}</td>
												<td>
													{match f.kind {
														FileKind::Data => t!("Rows data"),
														FileKind::Log => t!("Log"),
														FileKind::Other => t!("Other"),
													}}
												</td>
												<td class="hint">{f.physical_name.clone()}</td>
												<td>
													<input
														class="grow"
														aria-label=t!("Restore {0} as", 0 = f.logical_name)
														prop:value=move || moves.with(|m| m.get(i).cloned().unwrap_or_default())
														on:input=move |ev| {
															let v = event_target_value(&ev);
															moves
																.update(|m| {
																	if let Some(slot) = m.get_mut(i) {
																		*slot = v;
																	}
																});
														}
													/>
												</td>
											</tr>
										}
									})
							}}
						</For>
					</tbody>
				</table>
			</fieldset>

			<fieldset class="card">
				<legend>{t!("Options")}</legend>
				<div class="options-checks">
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || replace.get()
							on:change=move |ev| replace.set(event_target_checked(&ev))
						/>
						{t!("Overwrite the existing database (WITH REPLACE)")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							prop:checked=move || close_connections.get()
							on:change=move |ev| close_connections.set(event_target_checked(&ev))
						/>
						{t!("Close existing connections to the database")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !tail_possible()
							prop:checked=move || tail_log.with(Option::is_some) && tail_possible()
							on:change=move |ev| tail_log.set(event_target_checked(&ev).then(tail_default))
						/>
						{t!("Take a tail-log backup first and restore it last (single-user meanwhile)")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !checksums_possible()
							prop:checked=move || checksum.get() && checksums_possible()
							on:change=move |ev| checksum.set(event_target_checked(&ev))
						/>
						{t!("Verify checksums")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || what.get() != What::Database
							prop:checked=move || step_by_step.get() && what.get() == What::Database
							on:change=move |ev| step_by_step.set(event_target_checked(&ev))
						/>
						{t!("Ask before restoring each backup set")}
					</label>
				</div>
				<Show when=move || tail_log.with(Option::is_some) && tail_possible()>
					<label>
						{t!("Tail-log backup file")}
						<input
							prop:value=move || tail_log.get().unwrap_or_default()
							on:input=move |ev| tail_log.set(Some(event_target_value(&ev)))
						/>
					</label>
				</Show>
				<label>
					{t!("Recovery state")}
					<select on:change=move |ev| {
						let r = match event_target_value(&ev).as_str() {
							"norecovery" => Recovery::NoRecovery,
							"standby" => Recovery::Standby(String::new()),
							_ => Recovery::Recovery,
						};
						recovery.set(r);
					}>
						<option value="recovery">{t!("RESTORE WITH RECOVERY — ready to use")}</option>
						<option value="norecovery">{t!("RESTORE WITH NORECOVERY — more backups to restore")}</option>
						<option value="standby">{t!("RESTORE WITH STANDBY — read-only between log restores")}</option>
					</select>
				</label>
				<Show when=move || matches!(recovery.get(), Recovery::Standby(_))>
					<label>
						{t!("Standby (undo) file")}
						<input on:input=move |ev| recovery.set(Recovery::Standby(event_target_value(&ev))) />
					</label>
				</Show>
			</fieldset>

			<Show when=move || what.get() == What::Database && engine != Engine::AzureSqlManagedInstance>
				<details class="card">
					<summary>{t!("Advanced")}</summary>
					<div class="options-checks">
						<label class="check">
							<input
								type="checkbox"
								disabled=move || !recovers()
								prop:checked=move || keep_replication.get() && recovers()
								on:change=move |ev| keep_replication.set(event_target_checked(&ev))
							/>
							{t!("Keep the replication settings (KEEP_REPLICATION)")}
						</label>
						<label class="check">
							<input
								type="checkbox"
								disabled=move || !recovers()
								prop:checked=move || keep_cdc.get() && recovers()
								on:change=move |ev| keep_cdc.set(event_target_checked(&ev))
							/>
							{t!("Keep change data capture (KEEP_CDC)")}
						</label>
						<label class="check">
							<input
								type="checkbox"
								prop:checked=move || restricted.get()
								on:change=move |ev| restricted.set(event_target_checked(&ev))
							/>
							{t!("Let only owners and administrators in afterwards (RESTRICTED_USER)")}
						</label>
					</div>
					<label>
						{t!("Service Broker")}
						<select
							disabled=move || !recovers()
							on:change=move |ev| {
								broker
									.set(
										match event_target_value(&ev).as_str() {
											"enable" => Broker::Enable,
											"new" => Broker::New,
											"end" => Broker::EndConversations,
											_ => Broker::Disabled,
										},
									);
							}
						>
							<option value="" selected=move || broker.get() == Broker::Disabled>
								{t!("Off, as SQL Server leaves it")}
							</option>
							<option value="enable" selected=move || broker.get() == Broker::Enable>
								{t!("On, with the same identifier (ENABLE_BROKER): the database moved")}
							</option>
							<option value="new" selected=move || broker.get() == Broker::New>
								{t!("On, with a new identifier (NEW_BROKER): a copy of the database")}
							</option>
							<option value="end" selected=move || broker.get() == Broker::EndConversations>
								{t!("Same identifier, conversations end with an error (ERROR_BROKER_CONVERSATIONS)")}
							</option>
						</select>
					</label>
					<Show when=move || !recovers()>
						<p class="hint">
							{t!("Replication, change data capture and Service Broker can only be chosen with RESTORE WITH RECOVERY.")}
						</p>
					</Show>
				</details>
			</Show>

			<Show when=move || picking.get()>
				<FilePicker
					connection=connection
					start=paths.with_untracked(|p| if *p == ServerPaths::default() { String::new() } else { p.backup_folder() })
					mode=PickMode::File
					on_cancel=Callback::new(move |()| picking.set(false))
					on_pick=Callback::new(move |file: String| {
						device_files
							.update(|f| {
								if !f.trim().is_empty() && !f.ends_with('\n') {
									f.push('\n');
								}
								f.push_str(&file);
							});
						picking.set(false);
					})
				/>
			</Show>
			<footer class="page-actions">
				<button class="flat" disabled=move || !problems().is_empty() on:click=move |_| finish(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					<ul class="problems">
						{move || problems().into_iter().map(|p| view! { <li class="auth-error">{known(&p)}</li> }).collect_view()}
					</ul>
				</div>
				<button on:click=move |_| docs.close(doc)>{t!("Cancel")}</button>
				<button
					title=t!("RESTORE VERIFYONLY: check the chosen backup sets are complete and readable, without restoring")
					disabled=move || chosen_sets().is_empty()
					on:click=move |_| verify()
				>
					{t!("Verify backup media")}
				</button>
				<button class="primary" disabled=move || !problems().is_empty() on:click=move |_| finish(true)>
					{t!("Restore")}
				</button>
			</footer>
		</div>
	}
}
