/// Every command the page may call. `src/window.rs` allows them for SSMW's own window and address only.
const COMMANDS: &[&str] = &[
	"app_options",
	"can_update",
	"cancel_file",
	"choose_file",
	"choose_files",
	"choose_folder",
	"close_answer",
	"end_file",
	"file_changed",
	"files_to_open",
	"forget_recent_files",
	"install_update",
	"keep",
	"look_for_update",
	"notify",
	"open_link",
	"piece_of_file",
	"read_file",
	"recent_files",
	"restart_app",
	"set_app_options",
	"start_file",
	"unsaved",
];

fn main() {
	let mut commands = COMMANDS.to_vec();
	if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
		commands.extend(["second_key", "set_menu"]);
	}
	if std::env::var_os("CARGO_FEATURE_SMOKE").is_some() {
		commands.push("smoke");
	}
	let list = commands.join(",");
	let manifest = tauri_build::AppManifest::new().commands(Vec::leak(commands));
	tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest)).expect("tauri-build");
	println!("cargo:rustc-env=SSMW_COMMANDS={list}");
}
