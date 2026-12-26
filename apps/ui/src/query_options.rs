//! Query Options dialog (SSMS: Query → Query Options…): the window's `SET` options and how many rows it keeps.

use leptos::prelude::*;
use ssmw_domain::query::{DeadlockPriority, Isolation, QueryOptions};
use ssmw_domain::settings::{DEFAULT_MAX_ROWS, MAX_ROWS_LIMIT};
use ssmw_ui_kit::Dialog;

/// What the dialog edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WindowOptions {
	pub(crate) set: QueryOptions,
	/// Rows kept per result set in the browser.
	pub(crate) max_rows: u64,
}

impl Default for WindowOptions {
	fn default() -> Self {
		Self {
			set: QueryOptions::default(),
			max_rows: DEFAULT_MAX_ROWS,
		}
	}
}

/// The batches the options run, as one script with `GO` between them.
pub(crate) fn script(options: &QueryOptions) -> String {
	let mut text = ssmw_scripting::query_options::set_batches(options).join("\nGO\n");
	text.push_str("\nGO\n");
	text
}

type Flag = (&'static str, fn(&QueryOptions) -> bool, fn(&mut QueryOptions, bool));

const ADVANCED: &[Flag] = &[
	("SET NOCOUNT", |o| o.nocount, |o, v| o.nocount = v),
	("SET NOEXEC", |o| o.noexec, |o, v| o.noexec = v),
	("SET PARSEONLY", |o| o.parseonly, |o, v| o.parseonly = v),
	(
		"SET CONCAT_NULL_YIELDS_NULL",
		|o| o.concat_null_yields_null,
		|o, v| o.concat_null_yields_null = v,
	),
	("SET ARITHABORT", |o| o.arithabort, |o, v| o.arithabort = v),
	(
		"SET STATISTICS TIME",
		|o| o.statistics_time,
		|o, v| o.statistics_time = v,
	),
	("SET STATISTICS IO", |o| o.statistics_io, |o, v| o.statistics_io = v),
	("SET XACT_ABORT", |o| o.xact_abort, |o, v| o.xact_abort = v),
];

const ANSI: &[Flag] = &[
	(
		"SET QUOTED_IDENTIFIER",
		|o| o.quoted_identifier,
		|o, v| o.quoted_identifier = v,
	),
	(
		"SET ANSI_NULL_DFLT_ON",
		|o| o.ansi_null_dflt_on,
		|o, v| o.ansi_null_dflt_on = v,
	),
	(
		"SET IMPLICIT_TRANSACTIONS",
		|o| o.implicit_transactions,
		|o, v| o.implicit_transactions = v,
	),
	(
		"SET CURSOR_CLOSE_ON_COMMIT",
		|o| o.cursor_close_on_commit,
		|o, v| o.cursor_close_on_commit = v,
	),
	("SET ANSI_PADDING", |o| o.ansi_padding, |o, v| o.ansi_padding = v),
	("SET ANSI_WARNINGS", |o| o.ansi_warnings, |o, v| o.ansi_warnings = v),
	("SET ANSI_NULLS", |o| o.ansi_nulls, |o, v| o.ansi_nulls = v),
];

const ISOLATIONS: [(Isolation, &str); 5] = [
	(Isolation::ReadUncommitted, "READ UNCOMMITTED"),
	(Isolation::ReadCommitted, "READ COMMITTED"),
	(Isolation::RepeatableRead, "REPEATABLE READ"),
	(Isolation::Snapshot, "SNAPSHOT"),
	(Isolation::Serializable, "SERIALIZABLE"),
];

const PRIORITIES: [(DeadlockPriority, &str); 3] = [
	(DeadlockPriority::Low, "LOW"),
	(DeadlockPriority::Normal, "NORMAL"),
	(DeadlockPriority::High, "HIGH"),
];

fn checkboxes(draft: RwSignal<WindowOptions>, flags: &'static [Flag]) -> impl IntoView {
	flags
		.iter()
		.map(|&(label, get, set)| {
			view! {
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || draft.with(|d| get(&d.set))
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							draft.update(|d| set(&mut d.set, on));
						}
					/>
					{label}
				</label>
			}
		})
		.collect_view()
}

/// Number field bound to part of the draft; invalid input is ignored.
fn number<T: std::str::FromStr + std::fmt::Display + Copy + Send + Sync + 'static>(
	draft: RwSignal<WindowOptions>,
	label: &'static str,
	hint: &'static str,
	get: fn(&WindowOptions) -> T,
	set: fn(&mut WindowOptions, T),
) -> impl IntoView {
	view! {
		<label>
			{label}
			<input
				inputmode="numeric"
				prop:value=move || draft.with(|d| get(d).to_string())
				on:change=move |ev| {
					if let Ok(v) = event_target_value(&ev).trim().parse::<T>() {
						draft.update(|d| set(d, v));
					}
				}
			/> <span class="hint">{hint}</span>
		</label>
	}
}

#[component]
pub(crate) fn OptionsDialog(
	initial: WindowOptions,
	on_apply: Callback<WindowOptions>,
	on_script: Callback<QueryOptions>,
	on_cancel: Callback<()>,
	/// Keep the options as the ones new windows start with (also applied here); `None` outside the shell.
	on_default: Option<Callback<WindowOptions>>,
) -> impl IntoView {
	let draft = RwSignal::new(initial);
	view! {
		<Dialog label=t!("Query Options") class="query-options" on_close=on_cancel>
			<h2>{t!("Query Options")}</h2>
			<fieldset class="card">
				<legend>{t!("Execution")}</legend>
				<div class="form-grid">
					{number(
						draft,
						"SET ROWCOUNT",
						t!("0 = all rows"),
						|d| d.set.rowcount,
						|d, v| d.set.rowcount = v.min(i32::MAX.unsigned_abs()),
					)}
					{number(
						draft,
						t!("SET TEXTSIZE (bytes)"),
						t!("largest (n)varchar(max) / varbinary(max) value"),
						|d| d.set.textsize,
						|d, v| d.set.textsize = v.max(1),
					)}
					{number(
						draft,
						t!("SET LOCK_TIMEOUT (ms)"),
						t!("-1 = wait forever"),
						|d| d.set.lock_timeout_ms,
						|d, v| d.set.lock_timeout_ms = v.max(-1),
					)}
					{number(
						draft,
						t!("Rows kept per result set"),
						t!("in this browser tab"),
						|d| d.max_rows,
						|d, v| d.max_rows = v.clamp(1, MAX_ROWS_LIMIT),
					)}
					<label>
						"SET TRANSACTION ISOLATION LEVEL"
						<select on:change=move |ev| {
							let v = event_target_value(&ev);
							if let Some((level, _)) = ISOLATIONS.iter().find(|(_, name)| *name == v) {
								draft.update(|d| d.set.isolation = *level);
							}
						}>
							{ISOLATIONS
								.iter()
								.map(|&(level, name)| {
									view! {
										<option value=name selected=move || draft.with(|d| d.set.isolation == level)>
											{name}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						"SET DEADLOCK_PRIORITY"
						<select on:change=move |ev| {
							let v = event_target_value(&ev);
							if let Some((p, _)) = PRIORITIES.iter().find(|(_, name)| *name == v) {
								draft.update(|d| d.set.deadlock_priority = *p);
							}
						}>
							{PRIORITIES
								.iter()
								.map(|&(p, name)| {
									view! {
										<option value=name selected=move || draft.with(|d| d.set.deadlock_priority == p)>
											{name}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Advanced")}</legend>
				<div class="options-checks">{checkboxes(draft, ADVANCED)}</div>
			</fieldset>
			<fieldset class="card">
				<legend>"ANSI"</legend>
				<div class="options-checks">{checkboxes(draft, ANSI)}</div>
			</fieldset>
			<div class="modal-actions">
				<button class="ghost" on:click=move |_| draft.set(WindowOptions::default())>
					{t!("Reset to defaults")}
				</button>
				<button
					title=t!("Open the SET statements in a new query window")
					on:click=move |_| on_script.run(draft.get_untracked().set)
				>
					{t!("Script")}
				</button>
				{on_default
					.map(|keep| {
						view! {
							<button
								title=t!("New query windows start with these options (kept with your settings)")
								on:click=move |_| {
									let chosen = draft.get_untracked();
									keep.run(chosen.clone());
									on_apply.run(chosen);
								}
							>
								{t!("Make default")}
							</button>
						}
					})}
				<button on:click=move |_| on_cancel.run(())>{t!("Cancel")}</button>
				<button class="primary" on:click=move |_| on_apply.run(draft.get_untracked())>
					{t!("OK")}
				</button>
			</div>
		</Dialog>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn script_separates_batches_with_go() {
		let text = script(&QueryOptions {
			parseonly: true,
			..QueryOptions::default()
		});
		assert!(text.starts_with("SET PARSEONLY OFF;\nGO\nSET SHOWPLAN_XML OFF;\nGO\n"));
		assert!(text.contains("GO\nSET NOEXEC OFF;\nSET FMTONLY OFF;"));
		assert!(text.ends_with("GO\nSET PARSEONLY ON;\nGO\n"));
	}
}
