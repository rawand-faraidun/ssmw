//! Pages that take a database's structure or rows somewhere else: scripts, diagrams, files, another database.
//!
//! They work in the page itself: they read one object after the other over the open connection (rows over a connection
//! of their own) and put together what comes back.

pub(crate) mod compare;
pub(crate) mod diagram;
mod drawing;
mod export;
mod form;
mod import;
mod loading;
pub(crate) mod reader;
pub(crate) mod scripts;
mod source;

use leptos::prelude::*;
use ssmw_domain::outline::PartKind;
use ssmw_protocol::ConnectionId;
use ssmw_ui_kit::tr;

/// Which of the pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Tool {
	Scripts,
	Diagram,
	/// With another database, here or on another server.
	Compare,
	/// Into a table, or (`None`) into one that is chosen or made.
	Import {
		table: Option<(String, String)>,
	},
	/// A table or view.
	Export {
		schema: String,
		name: String,
	},
}

impl Tool {
	pub(crate) fn title(&self, database: &str) -> String {
		match self {
			Self::Scripts => t!("Generate Scripts · {0}", 0 = database),
			Self::Diagram => t!("Database Diagram · {0}", 0 = database),
			Self::Compare => t!("Compare · {0}", 0 = database),
			Self::Import { table: None } => t!("Import Data · {0}", 0 = database),
			Self::Import {
				table: Some((schema, name)),
			} => t!("Import Data · {0}", 0 = format!("{schema}.{name}")),
			Self::Export { schema, name } => t!("Export Data · {0}", 0 = format!("{schema}.{name}")),
		}
	}

	pub(crate) const fn icon(&self) -> &'static str {
		match self {
			Self::Scripts => "file-code",
			Self::Diagram => "workflow",
			Self::Compare => "columns-2",
			Self::Import { .. } => "file-input",
			Self::Export { .. } => "download",
		}
	}
}

/// The page of a tool.
pub(crate) fn page(connection: ConnectionId, database: String, tool: Tool) -> AnyView {
	match tool {
		Tool::Scripts => view! { <scripts::ScriptsPage connection=connection database=database /> }.into_any(),
		Tool::Diagram => view! { <diagram::DiagramPage connection=connection database=database /> }.into_any(),
		// In a chunk of its own: it brings the table designer's scripts with it.
		Tool::Compare => crate::lazy::compare_document(connection, database).into_any(),
		Tool::Import { table } => {
			view! { <import::ImportPage connection=connection database=database table=table /> }.into_any()
		}
		Tool::Export { schema, name } => {
			view! { <export::ExportPage connection=connection database=database schema=schema name=name /> }.into_any()
		}
	}
}

/// What a kind of part is called, as a heading of many.
pub(crate) fn kinds_label(kind: PartKind) -> &'static str {
	tr(match kind {
		PartKind::User => n!("Users"),
		PartKind::Role => n!("Roles"),
		PartKind::Schema => n!("Schemas"),
		PartKind::PartitionFunction => n!("Partition Functions"),
		PartKind::PartitionScheme => n!("Partition Schemes"),
		PartKind::XmlSchemas => n!("XML schema collections"),
		PartKind::Type => n!("Types"),
		PartKind::Sequence => n!("Sequences"),
		PartKind::Synonym => n!("Synonyms"),
		PartKind::Table => n!("Tables"),
		PartKind::Function => n!("Functions"),
		PartKind::View => n!("Views"),
		PartKind::Procedure => n!("Procedures"),
		PartKind::Trigger => n!("Triggers"),
		PartKind::DatabaseTrigger => n!("Database triggers"),
	})
}
