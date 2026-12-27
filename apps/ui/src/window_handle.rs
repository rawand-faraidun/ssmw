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
