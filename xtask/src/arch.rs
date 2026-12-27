//! Architecture gate: the hexagonal dependency rule between SSMW crates.

use std::path::Path;

use anyhow::{Result, bail};
use cargo_metadata::{DependencyKind, MetadataCommand};

use crate::WASM_CRATES;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layer {
	Core,
	Application,
	Adapter,
	UiKit,
	/// The screens (`apps/ui`).
	Ui,
	/// Starts SSMW for either product.
	Host,
	/// The web product (`apps/web`).
	Web,
	/// The desktop app (`apps/desktop`).
	Desktop,
	Tool,
}

fn layer(name: &str) -> Option<Layer> {
	Some(match name {
		"ssmw-domain" | "ssmw-protocol" | "ssmw-tsql" | "ssmw-showplan" | "ssmw-scripting" | "ssmw-tabular" => Layer::Core,
		"ssmw-application" => Layer::Application,
		n if n.starts_with("ssmw-adapter-") => Layer::Adapter,
		"ssmw-ui-kit" => Layer::UiKit,
		"ssmw-ui" => Layer::Ui,
		"ssmw-host" => Layer::Host,
		"ssmw" => Layer::Web,
		"ssmw-desktop" => Layer::Desktop,
		"xtask" => Layer::Tool,
		_ => return None,
	})
}

/// Core crates may only use the core crates listed here (domain is the root).
fn core_allowed(from: &str, to: &str) -> bool {
	matches!(
		(from, to),
		(
			"ssmw-protocol" | "ssmw-showplan" | "ssmw-scripting" | "ssmw-tsql",
			"ssmw-domain"
		) | ("ssmw-scripting", "ssmw-tsql")
	)
}

fn allowed(from: &str, to: &str) -> bool {
	let (Some(a), Some(b)) = (layer(from), layer(to)) else {
		return true;
	};
	match (a, b) {
		(Layer::Core, Layer::Core) => core_allowed(from, to),
		(
			Layer::Application | Layer::Adapter | Layer::UiKit | Layer::Ui | Layer::Host | Layer::Web | Layer::Desktop,
			Layer::Core,
		)
		| (Layer::Adapter | Layer::Host | Layer::Web | Layer::Desktop, Layer::Application)
		| (Layer::Host | Layer::Web | Layer::Desktop, Layer::Adapter)
		| (Layer::Web | Layer::Desktop, Layer::Host)
		| (Layer::Ui, Layer::UiKit) => true,
		_ => false,
	}
}

/// Crates that must never be a *direct* dependency of anything compiled to wasm.
const WASM_BANNED: &[&str] = &[
	"regex",
	"chrono",
	"serde_json",
	"reqwest",
	"tokio",
	"hyper",
	"axum",
	"rusqlite",
];

/// Returns one message per violation. `packages` = (crate, direct normal/build dependencies).
fn violations(packages: &[(String, Vec<String>)]) -> Vec<String> {
	let mut out = Vec::new();
	for (pkg, deps) in packages {
		for dep in deps {
			if !allowed(pkg, dep) {
				out.push(format!("{pkg} must not depend on {dep} (dependency rule)"));
			}
			if WASM_CRATES.contains(&pkg.as_str()) && WASM_BANNED.contains(&dep.as_str()) {
				out.push(format!("{pkg} is compiled to wasm and must not depend on {dep}"));
			}
		}
	}
	out
}

pub(crate) fn check(root: &Path) -> Result<()> {
	let metadata = MetadataCommand::new().current_dir(root).no_deps().exec()?;
	let packages: Vec<(String, Vec<String>)> = metadata
		.workspace_packages()
		.iter()
		.map(|p| {
			let deps = p
				.dependencies
				.iter()
				.filter(|d| d.kind != DependencyKind::Development)
				.map(|d| d.name.clone())
				.collect();
			(p.name.to_string(), deps)
		})
		.collect();
	let found = violations(&packages);
	if found.is_empty() {
		return Ok(());
	}
	for v in &found {
		eprintln!("  {v}");
	}
	bail!("{} architecture violation(s)", found.len())
}

#[cfg(test)]
mod tests {
	use super::*;

	fn pkg(name: &str, deps: &[&str]) -> (String, Vec<String>) {
		(name.to_owned(), deps.iter().map(|d| (*d).to_owned()).collect())
	}

	#[test]
	fn accepts_the_intended_graph() {
		let graph = [
			pkg("ssmw-domain", &["thiserror"]),
			pkg("ssmw-protocol", &["ssmw-domain", "serde", "postcard"]),
			pkg("ssmw-scripting", &["ssmw-domain", "ssmw-tsql"]),
			pkg("ssmw-application", &["ssmw-domain", "ssmw-scripting"]),
			pkg("ssmw-adapter-mssql", &["ssmw-application", "ssmw-domain", "tokio"]),
			pkg("ssmw-ui-kit", &["leptos", "ssmw-protocol"]),
			pkg("ssmw-host", &["ssmw-adapter-http", "ssmw-application", "tokio"]),
			pkg("ssmw", &["ssmw-host", "ssmw-adapter-crypto", "clap"]),
			pkg("ssmw-desktop", &["ssmw-host", "tauri"]),
			pkg("ssmw-ui", &["ssmw-ui-kit", "ssmw-protocol", "leptos"]),
		];
		assert!(violations(&graph).is_empty(), "{:?}", violations(&graph));
	}

	#[test]
	fn rejects_inward_and_sideways_dependencies() {
		let graph = [
			pkg("ssmw-domain", &["ssmw-application"]),
			pkg("ssmw-application", &["ssmw-adapter-sqlite"]),
			pkg("ssmw-adapter-http", &["ssmw-adapter-mssql"]),
			pkg("ssmw-ui", &["ssmw-application"]),
			pkg("ssmw-tsql", &["ssmw-scripting"]),
			pkg("ssmw-host", &["ssmw"]),
			pkg("ssmw-desktop", &["ssmw", "ssmw-ui"]),
			pkg("ssmw", &["ssmw-desktop"]),
		];
		assert_eq!(violations(&graph).len(), 9);
	}

	#[test]
	fn rejects_heavy_crates_in_wasm() {
		let graph = [pkg("ssmw-tsql", &["regex"]), pkg("ssmw-ui", &["serde_json"])];
		assert_eq!(violations(&graph).len(), 2);
	}
}
