//! SSMW as a desktop app: `ssmw-host` in this process, on 127.0.0.1, and its screens in the system's web view.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::ExitCode;

use ssmw_host::{HostConfig, Running, StopHandle, logging};
use tauri::async_runtime::block_on;
use tauri::{Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tokio::net::TcpListener;

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> ExitCode {
	init_tracing();
	let app = tauri::Builder::default()
		.setup(|app| open(app))
		.build(tauri::generate_context!());
	let app = match app {
		Ok(app) => app,
		Err(err) => {
			tracing::error!("{err}");
			return ExitCode::FAILURE;
		}
	};
	app.run(|app, event| {
		if let RunEvent::Exit = event {
			close(app);
		}
	});
	ExitCode::SUCCESS
}

fn init_tracing() {
	use tracing_subscriber::layer::SubscriberExt as _;
	use tracing_subscriber::util::SubscriberInitExt as _;
	use tracing_subscriber::{EnvFilter, Layer as _};
	tracing_subscriber::registry()
		.with(
			tracing_subscriber::fmt::layer()
				.with_target(false)
				.with_filter(EnvFilter::new(logging::filter("info"))),
		)
		.with(logging::AuditLayer::filtered())
		.init();
}

/// The SSMW behind the window, until the app ends.
struct Server {
	stop: StopHandle,
	running: std::sync::Mutex<Option<Running>>,
}

/// Where this user's SSMW keeps its data, or `--data-dir <folder>`.
fn data_dir(app: &tauri::App) -> tauri::Result<PathBuf> {
	let mut args = std::env::args_os().skip(1);
	while let Some(arg) = args.next() {
		if arg == "--data-dir"
			&& let Some(dir) = args.next()
		{
			return Ok(dir.into());
		}
	}
	let name = if cfg!(target_os = "linux") { "ssmw" } else { "SSMW" };
	Ok(app.path().local_data_dir()?.join(name))
}

/// Starts SSMW and shows it.
fn open(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
	let config = HostConfig::new(data_dir(app)?);
	let running = block_on(async {
		let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
		ssmw_host::start(listener, config).await
	})?;
	let address = format!("http://{}/", running.addr());
	app.manage(Server {
		stop: running.stop_handle(),
		running: std::sync::Mutex::new(Some(running)),
	});
	WebviewWindowBuilder::new(app, "main", WebviewUrl::External(address.parse()?))
		.title("SSMW")
		.inner_size(1280.0, 820.0)
		.min_inner_size(800.0, 560.0)
		.build()?;
	Ok(())
}

/// Closes every connection before the process ends.
fn close(app: &tauri::AppHandle) {
	let server = app.state::<Server>();
	server.stop.stop();
	let running = server.running.lock().ok().and_then(|mut r| r.take());
	if let Some(running) = running
		&& let Err(err) = block_on(running.wait())
	{
		tracing::error!("{err}");
	}
}
