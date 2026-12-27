//! Scripts and execution plans that are files: opened with the menu, from the list of recent ones or from the system's
//! file manager, in the server in front. Without one they wait until the user picks a server.

use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_tsql::file::{FileForm, FileText};

use crate::documents::{DocKind, Documents};
use crate::features::query::drafts::{self, Draft};
use crate::notices::{self, Kind};
use crate::platform::{self, DiskFile, Picked};
use crate::workspace::{OpenServer, OpenServers};

/// A file as SSMW read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Opened {
	pub(crate) name: String,
	/// Where it is, if it can be written there again.
	pub(crate) place: Option<DiskFile>,
	pub(crate) text: String,
	pub(crate) form: FileForm,
	/// The script that is opened with it was made from an older one.
	pub(crate) newer: bool,
}

impl Opened {
	pub(crate) fn read(name: String, place: Option<DiskFile>, bytes: &[u8]) -> Self {
		let FileText { text, form, guessed } = ssmw_tsql::file::read(bytes);
		let file = Self {
			name,
			place,
			text,
			form,
			newer: false,
		};
		if guessed && !file.is_plan() {
			notices::tell(
				Kind::Bad,
				&t!("{0} is in an unknown encoding", 0 = file.name),
				t!("It was read as Western European text (Windows-1252). Saving writes UTF-8."),
			);
		}
		file
	}

	/// An execution plan, not a script.
	pub(crate) fn is_plan(&self) -> bool {
		self.name.to_ascii_lowercase().ends_with(".sqlplan")
	}
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OpenFiles {
	docs: Documents,
	servers: OpenServers,
	/// Read, but no server is in front that they could open in.
	pub(crate) waiting: RwSignal<Vec<Arc<Opened>>>,
	/// The files used last; always empty in a browser.
	pub(crate) recent: RwSignal<Vec<DiskFile>>,
}

impl OpenFiles {
	pub(crate) fn start(docs: Documents, servers: OpenServers) -> Self {
		let files = Self {
			docs,
			servers,
			waiting: RwSignal::new(Vec::new()),
			recent: RwSignal::new(Vec::new()),
		};
		files.look_up_recent();
		platform::on_files(move |list| files.open(list.into_iter().map(Picked::Place).collect()));
		Effect::new(move |_| files.settle());
		files
	}

	/// The list of recent files changed.
	pub(crate) fn look_up_recent(self) {
		if platform::files_stay() {
			spawn_local(async move {
				let recent = platform::recent().await;
				let _ = self.recent.try_set(recent);
			});
		}
	}

	pub(crate) fn forget_recent(self) {
		platform::forget_recent();
		self.recent.set(Vec::new());
	}

	/// Asks for files and opens them.
	pub(crate) fn ask(self) {
		spawn_local(async move {
			match platform::pick(t!("Scripts and execution plans"), &["sql", "sqlplan", "txt"]).await {
				Ok(files) => self.open(files),
				Err(why) => notices::tell(Kind::Bad, t!("No file was opened"), &why),
			}
		});
	}

	pub(crate) fn open(self, files: Vec<Picked>) {
		spawn_local(crate::lazy::read_files(Box::new(self), files));
	}

	/// Opens what waits once a server is in front: the first in a query window nothing was written in yet.
	fn settle(self) {
		if self.waiting.with(Vec::is_empty) {
			return;
		}
		let Some(connection) = self.docs.current.get() else {
			return;
		};
		let Some(server) = self
			.servers
			.with(|s| s.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
		else {
			return;
		};
		let active = self.docs.active.get();
		let window = self.docs.window();
		let is_query = self.docs.docs.with(|d| {
			d.iter()
				.any(|d| d.id == active && matches!(d.kind, DocKind::Query { .. }))
		});
		if is_query && !window.is_some_and(|w| w.mounted.get()) {
			return;
		}
		let files = untrack(|| self.waiting.try_update(std::mem::take)).unwrap_or_default();
		untrack(|| {
			let mut blank = window;
			for file in files {
				if let Some(open) = file
					.place
					.as_ref()
					.and_then(|place| self.docs.window_of(connection, place))
				{
					self.docs.active.set(open);
				} else if !blank.take().is_some_and(|w| w.load.run(Arc::clone(&file))) {
					self.docs.open_file(connection, server.clone(), None, file);
				}
			}
		});
	}
}

pub(crate) fn use_open_files() -> OpenFiles {
	use_context::<OpenFiles>().expect("open files provided by the shell")
}

/// Reads files and opens them, here or once a server is there.
pub(crate) fn read(files: Box<OpenFiles>, picked: Vec<Picked>) {
	spawn_local(async move {
		let mut read = Vec::new();
		for file in picked {
			match file {
				Picked::Copy(name, bytes) => read.push(Arc::new(Opened::read(name, None, &bytes))),
				Picked::Place(place) => match platform::read(&place).await {
					Ok(bytes) => read.push(Arc::new(Opened::read(place.name.clone(), Some(place), &bytes))),
					Err(why) => notices::tell(
						Kind::Bad,
						&t!("{name} was not opened", name = place.name),
						&format!("{} ({why})", place.place()),
					),
				},
			}
		}
		files.look_up_recent();
		if read.is_empty() {
			return;
		}
		if files.docs.current.get_untracked().is_none() {
			let only = files.servers.with_untracked(|s| match &s[..] {
				[server] => Some(server.connection),
				_ => None,
			});
			if only.is_some() {
				files.docs.switch(only);
			} else {
				files.docs.go_home();
			}
		}
		files.waiting.update(|w| w.extend(read));
	});
}

/// Opens a script that was kept, with the file it came from if that is still there.
pub(crate) fn recover(files: &OpenFiles, server: &OpenServer, draft: Draft) {
	let files = *files;
	let (connection, server) = (server.connection, server.name.clone());
	let recent = files.recent.get_untracked();
	let Some(place) = recent.into_iter().find(|f| f.place() == draft.file) else {
		files.docs.open_query(connection, server, None, Some(draft.text));
		return;
	};
	spawn_local(async move {
		let Ok(bytes) = platform::read(&place).await else {
			files.docs.open_query(connection, server, None, Some(draft.text));
			return;
		};
		let mut file = Opened::read(place.name.clone(), Some(place), &bytes);
		file.newer = drafts::mark(&file.text) != draft.base;
		files
			.docs
			.open_file(connection, server, Some(draft.text), Arc::new(file));
	});
}
