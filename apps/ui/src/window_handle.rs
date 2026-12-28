//! What the rest of the app can ask of an open query window: the menu bar and the command palette run the same
//! actions as the window's own toolbar and keys.

use std::sync::Arc;

use leptos::prelude::*;

use crate::open_files::Opened;

/// Results as grids, as text like SSMS's "Results to Text", or written to a `.csv` file as they arrive ("Results to
/// File").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
	Grid,
	Text,
	File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
	Execute,
	Parse,
	EstimatedPlan,
	Stop,
	Save,
	/// Asks for a new place first.
	SaveAs,
	SaveToScripts,
	Format,
	Options,
	ChangeConnection,
	TemplateValues,
	/// Runs this instead of the script.
	Run(&'static str),
	/// Runs one of the user's own queries, by its place.
	Own(usize),
	/// Opens another window with the same script.
	Duplicate,
	/// A named command of the editor (`commands` in `js/editor/src/index.ts`).
	Editor(&'static str),
}

/// An open query window's switches, and the way to run its actions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WindowHandle {
	/// Connected and not running anything.
	pub(crate) ready: Signal<bool>,
	pub(crate) running: Signal<bool>,
	/// Values typed over in the results that were not applied (closing asks first).
	pub(crate) unapplied: Signal<usize>,
	pub(crate) actual_plan: RwSignal<bool>,
	pub(crate) live_stats: RwSignal<bool>,
	pub(crate) client_stats: RwSignal<bool>,
	pub(crate) sqlcmd: RwSignal<bool>,
	pub(crate) split: RwSignal<bool>,
	pub(crate) results_hidden: RwSignal<bool>,
	pub(crate) output: RwSignal<Output>,
	pub(crate) act: Callback<Action>,
	/// The editor is there.
	pub(crate) mounted: Signal<bool>,
	/// The script's file, as it is on disk.
	pub(crate) file: Callback<(), Option<Arc<Opened>>>,
	/// Shows a file here; `false` when the window isn't blank any more.
	pub(crate) load: Callback<Arc<Opened>, bool>,
}

/// What a button of the query toolbar does.
#[derive(Clone, Copy)]
pub(crate) enum Does {
	Act(Action),
	Switch(fn(WindowHandle) -> RwSignal<bool>),
}

/// A button the toolbar of query windows can have: command, icon, name, what it is for, what it does, and whether it
/// needs a connection that isn't busy.
pub(crate) struct Tool {
	pub(crate) id: &'static str,
	pub(crate) icon: &'static str,
	pub(crate) name: &'static str,
	pub(crate) about: &'static str,
	pub(crate) does: Does,
	pub(crate) ready: bool,
}

const fn tool(
	(id, icon, name, about): (&'static str, &'static str, &'static str, &'static str),
	does: Does,
	ready: bool,
) -> Tool {
	Tool {
		id,
		icon,
		name,
		about,
		does,
		ready,
	}
}

/// In the order they stand in the toolbar.
pub(crate) const TOOLS: [Tool; 16] = [
	tool(
		(
			"parse",
			"check",
			n!("Parse"),
			n!("Parse (Ctrl+F5): check the syntax without running"),
		),
		Does::Act(Action::Parse),
		true,
	),
	tool(
		(
			"estimated-plan",
			"route",
			n!("Estimated plan"),
			n!("Display Estimated Execution Plan (Ctrl+L): the plan without running the query"),
		),
		Does::Act(Action::EstimatedPlan),
		true,
	),
	tool(
		(
			"actual-plan",
			"map",
			n!("Include actual plan"),
			n!("Include Actual Execution Plan (Ctrl+M): runs return their plans with the results"),
		),
		Does::Switch(|w| w.actual_plan),
		false,
	),
	tool(
		(
			"live-statistics",
			"activity",
			n!("Live statistics"),
			n!(
				"While it runs, the plan with its rows and time so far (SQL Server 2019+ profiles every query; before that, runs turn on STATISTICS XML)"
			),
		),
		Does::Switch(|w| w.live_stats),
		false,
	),
	tool(
		(
			"client-statistics",
			"chart-no-axes-column",
			n!("Client statistics"),
			n!("Each run's rows and times, the last ten side by side (Shift+Alt+S)"),
		),
		Does::Switch(|w| w.client_stats),
		false,
	),
	tool(
		(
			"sqlcmd",
			"variable",
			n!("SQLCMD mode"),
			n!("SQLCMD mode: :setvar, :on error, :exit and $(variables)"),
		),
		Does::Switch(|w| w.sqlcmd),
		false,
	),
	tool(
		(
			"split-editor",
			"rows-3",
			n!("Split"),
			n!("The script in two panes, each scrolled on its own"),
		),
		Does::Switch(|w| w.split),
		false,
	),
	tool(
		(
			"format",
			"text-align-start",
			n!("Format"),
			n!("Format the script (keywords upper case, one clause per line)"),
		),
		Does::Act(Action::Format),
		false,
	),
	tool(
		("comment", "hash", n!("Comment lines"), ""),
		Does::Act(Action::Editor("comment")),
		false,
	),
	tool(
		("uncomment", "eraser", n!("Uncomment lines"), ""),
		Does::Act(Action::Editor("uncomment")),
		false,
	),
	tool(
		("find", "search", n!("Find and replace…"), ""),
		Does::Act(Action::Editor("find")),
		false,
	),
	tool(("save", "save", n!("Save"), ""), Does::Act(Action::Save), false),
	tool(
		("save-to-scripts", "file-stack", n!("Save to Scripts…"), ""),
		Does::Act(Action::SaveToScripts),
		false,
	),
	tool(
		(
			"template-values",
			"text-cursor-input",
			n!("Fill in template values…"),
			"",
		),
		Does::Act(Action::TemplateValues),
		false,
	),
	tool(
		("change-connection", "plug-zap", n!("Change connection…"), ""),
		Does::Act(Action::ChangeConnection),
		false,
	),
	tool(
		("query-options", "settings-2", n!("Query options…"), ""),
		Does::Act(Action::Options),
		true,
	),
];
