//! SSMW as a desktop app: `ssmw-host` in this process, on 127.0.0.1, and its screens in the system's web view.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(all(feature = "smoke", not(debug_assertions)))]
compile_error!("the feature `smoke` lets a script drive the app: never in a release");

mod closing;
mod commands;
mod dialogs;
mod files;
mod kept;
mod log_file;
#[cfg(target_os = "macos")]
mod menu;
mod options;
#[cfg(feature = "smoke")]
mod smoke;
#[cfg(feature = "smoke")]
mod smoke_keys;
mod updates;
mod vault_key;
mod window;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Mutex, PoisonError};

use ssmw_host::{HostConfig, Running, SignIn, StopHandle, VaultKey, logging};
use tauri::async_runtime::{block_on, spawn};
use tauri::{App, AppHandle, Manager as _, RunEvent, WindowEvent};
use tokio::net::TcpListener;

use crate::closing::{Closing, Then};
use crate::files::Files;
use crate::kept::Kept;
use crate::log_file::LogFile;
use crate::options::Options;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// What the command line says.
#[derive(Debug, Default)]
struct Arguments {
	/// Another data folder: a second, separate SSMW, with its key in a file. For trying things out.
	data_dir: Option<PathBuf>,
	/// Scripts and plans to open: what a file manager starts SSMW with.
	files: Vec<PathBuf>,
}

impl Arguments {
	/// `folder`: where SSMW was started, for names without one.
	fn read(args: impl Iterator<Item = OsString>, folder: &Path) -> Self {
		let mut read = Self::default();
		let mut args = args.skip(1);
		while let Some(arg) = args.next() {
			if arg == "--data-dir" {
				read.data_dir = args.next().map(PathBuf::from);
			} else if !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"-") {
				read.files.push(folder.join(arg));
			}
		}
		read
	}
}

/// Opens these in the window, now or as soon as its page is there.
fn open_files(app: &AppHandle, files: Vec<PathBuf>) {
	if files.is_empty() {
		return;
	}
	app.state::<Files>().wanted(files);
	window::tell(app, "files", &());
	window::to_front(app);
}

fn main() -> ExitCode {
	let arguments = Arguments::read(std::env::args_os(), &std::env::current_dir().unwrap_or_default());
	let Some(folder) = arguments.data_dir.clone().or_else(own_folder) else {
		eprintln!("SSMW: this user has no folder for programs' data");
		return ExitCode::FAILURE;
	};
	init_tracing(&folder);

	let mut builder = tauri::Builder::default();
	if arguments.data_dir.is_none() {
		// First of all plugins: a second start ends here, and shows the window that is open already.
		builder = builder.plugin(tauri_plugin_single_instance::init(|app, args, folder| {
			window::to_front(app);
			let arguments = Arguments::read(args.into_iter().map(OsString::from), Path::new(&folder));
			open_files(app, arguments.files);
		}));
	}
	let separate = arguments.data_dir.is_some();
	let files = Files::load(&folder);
	files.wanted(arguments.files);
	#[cfg(feature = "smoke")]
	let builder = builder.manage(smoke::Smoke::read());
	#[cfg(target_os = "macos")]
	let builder = builder
		.enable_macos_default_menu(false)
		.manage(menu::Shown::default())
		.on_menu_event(|app, event| menu::chosen(app, event.id().as_ref()));
	let app = builder
		.plugin(tauri_plugin_dialog::init())
		.plugin(tauri_plugin_updater::Builder::new().build())
		.invoke_handler(tauri::generate_handler![
			updates::can_update,
			commands::cancel_file,
			commands::choose_file,
			commands::choose_files,
			commands::close_answer,
			commands::end_file,
			commands::file_changed,
			commands::files_to_open,
			commands::forget_recent_files,
			updates::install_update,
			commands::keep,
			updates::look_for_update,
			commands::notify,
			commands::open_link,
			options::app_options,
			options::choose_folder,
			options::restart_app,
			options::set_app_options,
			commands::piece_of_file,
			commands::read_file,
			commands::recent_files,
			#[cfg(target_os = "macos")]
			menu::second_key,
			#[cfg(target_os = "macos")]
			menu::set_menu,
			commands::start_file,
			#[cfg(feature = "smoke")]
			smoke::smoke,
			commands::unsaved,
		])
		.manage(Closing::default())
		.manage(updates::Updates::default())
		.manage(files)
		.manage(Folder(folder.clone()))
		.on_window_event(|window, event| {
			if let WindowEvent::CloseRequested { api, .. } = event
				&& !closing::request(window.app_handle(), Then::End)
			{
				api.prevent_close();
			}
			window::moved(window, event);
		})
		.setup(move |app| {
			#[cfg(target_os = "macos")]
			menu::begin(app.handle())?;
			if let Err(why) = open(app, &folder, separate) {
				tracing::error!("{why}");
				dialogs::cannot_start(app.handle(), &why.to_string());
			}
			Ok(())
		})
		.build(tauri::generate_context!());
	let app = match app {
		Ok(app) => app,
		Err(err) => {
			tracing::error!("{err}");
			return ExitCode::FAILURE;
		}
	};
	let code = app.run_return(|app, event| match event {
		RunEvent::Exit => close(app),
		// macOS names files this way, at the start and later.
		#[cfg(target_os = "macos")]
		RunEvent::Opened { urls } => {
			open_files(app, urls.iter().filter_map(|url| url.to_file_path().ok()).collect());
		}
		_ => {}
	});
	ExitCode::from(u8::try_from(code).unwrap_or(1))
}

/// This user's folder for SSMW's data.
fn own_folder() -> Option<PathBuf> {
	Some(dirs::data_local_dir()?.join(if cfg!(target_os = "linux") { "ssmw" } else { "SSMW" }))
}

fn init_tracing(folder: &Path) {
	use tracing_subscriber::layer::SubscriberExt as _;
	use tracing_subscriber::util::SubscriberInitExt as _;
	use tracing_subscriber::{EnvFilter, Layer as _};
	let filter = || EnvFilter::new(logging::filter("info"));
	let file = LogFile::open(folder);
	let no_file = file.as_ref().err().map(ToString::to_string);
	tracing_subscriber::registry()
		.with(cfg!(debug_assertions).then(|| {
			tracing_subscriber::fmt::layer()
				.with_target(false)
				.with_filter(filter())
		}))
		.with(file.ok().map(|file| {
			tracing_subscriber::fmt::layer()
				.with_ansi(false)
				.with_target(false)
				.with_writer(file)
				.with_filter(filter())
		}))
		.with(logging::AuditLayer::filtered())
		.init();
	if let Some(why) = no_file {
		tracing::warn!("no log file: {why}");
	}
}

struct Folder(PathBuf);

/// The SSMW behind the window, until the app ends.
struct Server {
	stop: StopHandle,
	running: Mutex<Option<Running>>,
}

/// Starts SSMW and shows it.
fn open(app: &App, folder: &Path, separate: bool) -> Result<(), Box<dyn std::error::Error>> {
	// A program that changes with every build would make the keychain ask each time.
	let vault_key = if separate || cfg!(debug_assertions) {
		VaultKey::File
	} else {
		vault_key::find(folder)?
	};
	let options = Options::load(folder)?;
	let config = options.apply(HostConfig {
		vault_key,
		sign_in: SignIn::OwnWindows,
		..HostConfig::new(folder.to_owned())
	})?;
	app.manage(options::Chosen::new(folder, options));
	let running = block_on(async {
		let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
		ssmw_host::start(listener, config).await
	})?;
	let address = running.window_address().ok_or("no address for the window")?;
	app.manage(Server {
		stop: running.stop_handle(),
		running: Mutex::new(Some(running)),
	});
	app.manage(Kept::load(folder));
	let handle = app.handle().clone();
	spawn(async move { handle.state::<Kept>().write_changes().await });
	window::open(app, &address, folder)
}

/// Keeps what the page left and closes every connection before the process ends.
fn close(app: &AppHandle) {
	if let Some(kept) = app.try_state::<Kept>() {
		kept.write();
	}
	window::remember(app, &app.state::<Folder>().0);
	app.state::<Files>().close();
	let Some(server) = app.try_state::<Server>() else {
		return;
	};
	server.stop.stop();
	let running = server.running.lock().unwrap_or_else(PoisonError::into_inner).take();
	if let Some(running) = running
		&& let Err(err) = block_on(running.wait())
	{
		tracing::error!("{err}");
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn files_are_named_from_where_ssmw_was_started() {
		let read = |args: &[&str]| Arguments::read(args.iter().map(OsString::from), Path::new("/work"));
		let arguments = read(&[
			"ssmw",
			"one.sql",
			"--data-dir",
			"/tmp/other",
			"/two.sqlplan",
			"--unknown",
			"",
		]);
		assert_eq!(arguments.data_dir, Some(PathBuf::from("/tmp/other")));
		assert_eq!(
			arguments.files,
			[PathBuf::from("/work/one.sql"), PathBuf::from("/two.sqlplan")]
		);
		assert_eq!(read(&["ssmw"]).files.len(), 0);
	}
}
