//! Client-side state shared across screens: open connections.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::connection::EnvironmentTag;
use ssmw_domain::server::ServerInfo;
use ssmw_domain::{LoginProfileId, RegistrationId};
use ssmw_protocol::{CatalogCall, ConnectionId};

use ssmw_ui_kit::{Confirm, Place, Question};

use crate::connection::Api;
use crate::documents::Documents;

/// A server connection opened in this tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenServer {
	pub(crate) connection: ConnectionId,
	pub(crate) server: RegistrationId,
	/// The saved login it connected with (`None`: the server's quick login).
	pub(crate) profile: Option<LoginProfileId>,
	pub(crate) name: String,
	pub(crate) login: String,
	pub(crate) environment: EnvironmentTag,
	pub(crate) info: ServerInfo,
	pub(crate) database: String,
}

/// Open connections of this tab (provided as context by the shell).
pub(crate) type OpenServers = RwSignal<Vec<OpenServer>>;

pub(crate) fn use_open_servers() -> OpenServers {
	use_context::<OpenServers>().expect("open servers provided by the shell")
}

/// CSS class for an environment tag (colors come from theme tokens; inline `style` attributes are blocked by CSP).
pub(crate) fn environment_class(tag: EnvironmentTag) -> &'static str {
	use ssmw_domain::connection::EnvironmentKind as K;
	match tag.kind {
		K::Production => "env-production",
		K::Staging => "env-staging",
		K::Test => "env-test",
		K::Development => "env-development",
		K::Unspecified => "env-none",
	}
}

/// Short text naming the environment (`PROD`, …): color alone must not carry it.
pub(crate) fn environment_badge(tag: EnvironmentTag) -> &'static str {
	use ssmw_domain::connection::EnvironmentKind as K;
	match tag.kind {
		K::Production => "PROD",
		K::Staging => "STAGING",
		K::Test => "TEST",
		K::Development => "DEV",
		K::Unspecified => "",
	}
}

/// A user-chosen color overriding the environment's, applied through CSSOM (`style:` in views), which CSP allows.
pub(crate) fn custom_color(tag: EnvironmentTag) -> Option<String> {
	tag.color.map(ssmw_domain::connection::Rgb::to_hex)
}

/// Disconnects a server: its workspace and documents close (after confirming open transactions), then the connection.
pub(crate) fn disconnect(link: Api, open: OpenServers, docs: Documents, connection: ConnectionId) {
	docs.close_workspace(connection, place(open, connection), move || {
		open.update(|o| o.retain(|s| s.connection != connection));
		spawn_local(async move {
			let _ = link.call(CatalogCall::Disconnect { connection }).await;
		});
	});
}

/// The server a connection is on, for confirm dialogs: its name and environment, loud when it is production.
pub(crate) fn place(open: OpenServers, connection: ConnectionId) -> Option<Place> {
	open.with_untracked(|o| {
		o.iter().find(|s| s.connection == connection).map(|s| Place {
			name: s.name.clone(),
			badge: environment_badge(s.environment).to_owned(),
			class: environment_class(s.environment).to_owned(),
			loud: s.environment.kind == ssmw_domain::connection::EnvironmentKind::Production,
		})
	})
}

/// Asks before a change to a server, naming it (and, loudly, a production one), then runs `then`. `always`: ask on
/// every server — the change interrupts or loses something; otherwise only on production. `action` names the
/// confirming button.
pub(crate) fn confirm_change(
	confirm: Confirm,
	open: OpenServers,
	connection: ConnectionId,
	what: &str,
	action: &str,
	always: bool,
	then: impl FnOnce() + 'static,
) {
	let place = place(open, connection);
	if !always && !place.as_ref().is_some_and(|p| p.loud) {
		then();
		return;
	}
	let mut question = Question::new(what, action);
	if always {
		question = question.danger();
	}
	question.place = place;
	confirm.ask(question, then);
}

/// Opens a script in a new query window on a connection (the Script alternative to running an action).
pub(crate) fn open_script(
	open: OpenServers,
	docs: Documents,
	connection: ConnectionId,
	database: Option<String>,
	text: String,
) {
	if let Some(server) = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone())) {
		docs.open_query(connection, server, database, Some(text));
	}
}
