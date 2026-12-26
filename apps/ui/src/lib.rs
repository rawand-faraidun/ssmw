//! SSMW browser application (Leptos, client-side rendered).

#![allow(unreachable_pub, reason = "Leptos #[component] expands to `pub` items")]
#![allow(clippy::needless_pass_by_value, reason = "Leptos component props are taken by value")]
#![allow(clippy::too_many_lines, reason = "view! markup makes components long")]

#[macro_use]
extern crate ssmw_ui_kit;

mod accounts;
mod activity;
mod activity_active;
mod activity_blocking;
mod activity_locks;
mod activity_stats;
mod alert_page;
mod api;
mod audit_page;
mod auth;
mod backup;
mod backup_history;
mod backup_secrets;
mod cell_viewer;
mod client_stats;
mod command_palette;
mod connection;
mod credential_page;
mod database_files;
mod database_page;
mod database_task;
mod details;
mod documents;
mod drafts;
mod edit_rows;
mod editor;
mod encryption_page;
mod explorer;
mod explorer_menu;
mod export;
mod file_picker;
mod files;
mod find_object;
mod governor_page;
mod history;
mod home;
mod job_edit;
mod job_page;
mod jobs;
mod key_page;
mod language;
mod layout;
mod lazy;
mod linked_page;
mod log_viewer;
mod login_mapping;
mod login_page;
mod mail_page;
mod masking_page;
mod menubar;
mod multi_backup;
mod new_database;
mod notices;
mod notify;
mod operator_page;
mod ordering;
mod plan_view;
mod platform;
mod policy_page;
mod pretty;
mod properties;
mod proxy_page;
mod query;
mod query_options;
mod query_store;
mod reports;
mod restore;
mod result_edit;
mod results;
mod results_file;
mod role_checks;
mod role_page;
mod schedule;
mod schema_page;
mod scripts;
mod securables_page;
mod server_config;
mod server_page;
mod server_reports;
mod settings;
mod settings_page;
mod share_transfer;
mod shell;
mod shortcuts;
mod spatial;
mod spatial_view;
mod steps;
mod system_menu;
mod table_export;
mod templates;
mod user_page;
mod window_handle;
mod workspace;
mod xe_data_page;
mod xe_page;
mod xlsx;

use wasm_bindgen::prelude::wasm_bindgen;

/// Build identifier, injected by CI (`SSMW_BUILD`), `dev` locally.
pub(crate) const BUILD: &str = match option_env!("SSMW_BUILD") {
	Some(b) => b,
	None => "dev",
};

/// Entry point called by the generated JS glue.
#[wasm_bindgen(start)]
pub fn start() {
	console_error_panic_hook::set_once();
	settings::first_paint();
	shortcuts::begin();
	language::begin(|| leptos::mount::mount_to_body(auth::Gate));
}
