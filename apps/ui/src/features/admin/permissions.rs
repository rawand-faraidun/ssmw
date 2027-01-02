//! Explicit permissions, from either end: a principal's (SSMS: Securables of a login, user or role) lists what it has
//! permissions on; an object's (SSMS: Permissions) lists who has permissions on it. For the pair picked there is a row
//! per permission (and grantor), set to nothing, Grant, With Grant or Deny, on the whole object or on one of its columns.
//! Changes wait for Save, which runs them in one transaction; Open as script shows the same statements. For a user or
//! login, Effective shows what SQL Server says it ends up with on the securable (roles and ownership included).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::permissions::{
	EffectivePermissions, PermissionChange, PermissionState, PermissionsChange, PermissionsForm, Principal,
	PrincipalKind, Securable, SecurableKind, Subject, column_states,
};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::permission::permissions_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::{Documents, use_documents};
use crate::workspace::use_open_servers;

/// Names offered while typing in the field that adds to the list.
const OFFERED: usize = 200;

/// The kind of a securable, as the list and the grid's legend name it.
fn kind_text(kind: SecurableKind) -> &'static str {
	match kind {
		SecurableKind::Database => t!("Database"),
		SecurableKind::Schema => t!("Schema"),
		SecurableKind::Table => t!("Table"),
		SecurableKind::View => t!("View"),
		SecurableKind::Procedure => t!("Procedure"),
		SecurableKind::ScalarFunction | SecurableKind::TableFunction | SecurableKind::InlineFunction => t!("Function"),
		SecurableKind::Synonym => t!("Synonym"),
		SecurableKind::Sequence => t!("Sequence"),
		SecurableKind::Queue => t!("Queue"),
		SecurableKind::Object => t!("Object"),
		SecurableKind::Type => t!("Type"),
		SecurableKind::XmlSchemaCollection => t!("XML schema collection"),
		SecurableKind::User => t!("User"),
		SecurableKind::Role => t!("Role"),
		SecurableKind::ApplicationRole => t!("Application role"),
		SecurableKind::Assembly => t!("Assembly"),
		SecurableKind::Certificate => t!("Certificate"),
		SecurableKind::AsymmetricKey => t!("Asymmetric key"),
		SecurableKind::SymmetricKey => t!("Symmetric key"),
		SecurableKind::Server => t!("Server"),
		SecurableKind::Login => t!("Login"),
		SecurableKind::ServerRole => t!("Server role"),
		SecurableKind::Endpoint => t!("Endpoint"),
		SecurableKind::AvailabilityGroup => t!("Availability group"),
	}
}

fn principal_text(kind: PrincipalKind) -> &'static str {
	match kind {
		PrincipalKind::User => t!("User"),
		PrincipalKind::Role => t!("Role"),
		PrincipalKind::ApplicationRole => t!("Application role"),
		PrincipalKind::Login => t!("Login"),
		PrincipalKind::ServerRole => t!("Server role"),
	}
}

/// The classes a principal's page can add, as its list names them; objects are one class whatever their kind.
const IN_DATABASE: [SecurableKind; 12] = [
	SecurableKind::Schema,
	SecurableKind::Object,
	SecurableKind::Database,
	SecurableKind::Type,
	SecurableKind::XmlSchemaCollection,
	SecurableKind::User,
	SecurableKind::Role,
	SecurableKind::ApplicationRole,
	SecurableKind::Assembly,
	SecurableKind::Certificate,
	SecurableKind::AsymmetricKey,
	SecurableKind::SymmetricKey,
];
const ON_SERVER: [SecurableKind; 5] = [
	SecurableKind::Server,
	SecurableKind::Login,
	SecurableKind::ServerRole,
	SecurableKind::Endpoint,
	SecurableKind::AvailabilityGroup,
];

/// One line of the list: what a principal has permissions on, or who has permissions on a securable.
#[derive(Debug, Clone, PartialEq)]
enum Side {
	On(Securable),
	For(String, PrincipalKind),
}

impl Side {
	fn same(&self, other: &Self) -> bool {
		match (self, other) {
			(Self::On(a), Self::On(b)) => a.same(b),
			(Self::For(a, _), Self::For(b, _)) => a == b,
			_ => false,
		}
	}

	fn key(&self) -> String {
		match self {
			Self::On(s) => format!("{}|{}", s.kind.class(), s.display()),
			Self::For(name, _) => name.clone(),
		}
	}

	/// Its kind, then its name kept left to right.
	fn label(&self) -> impl IntoView + use<> {
		let (kind, name) = match self {
			Self::On(s) => (kind_text(s.kind), s.display()),
			Self::For(name, kind) => (principal_text(*kind), name.clone()),
		};
		let name = (!name.is_empty()).then(|| {
			view! {
				" "
				<bdi dir="ltr">{name}</bdi>
			}
		});
		view! {
			{kind}
			{name}
		}
	}
}

fn state_text(state: PermissionState) -> &'static str {
	match state {
		PermissionState::None => t!("None"),
		PermissionState::Grant => t!("Grant"),
		PermissionState::WithGrant => t!("With Grant"),
		PermissionState::Deny => t!("Deny"),
		PermissionState::ColumnRevoke => t!("Revoke"),
	}
}

const STATES: [(PermissionState, &str); 5] = [
	(PermissionState::None, "none"),
	(PermissionState::Grant, "grant"),
	(PermissionState::WithGrant, "with-grant"),
	(PermissionState::Deny, "deny"),
	(PermissionState::ColumnRevoke, "revoke"),
];

/// The select value of a state.
fn state_value(state: PermissionState) -> &'static str {
	STATES.iter().find(|(s, _)| *s == state).map_or("none", |(_, v)| *v)
}

/// The other side of every entry, each once: the server or database first, then schemas.
fn listed_of(form: &PermissionsForm, subject: &Subject) -> Vec<Side> {
	let mut out: Vec<Side> = Vec::new();
	for e in &form.entries {
		let side = match subject {
			Subject::Grantee(_) => Side::On(e.securable.clone()),
			Subject::Securable(_) => Side::For(
				e.grantee.clone(),
				form.principal(&e.grantee).map_or(PrincipalKind::User, |p| p.kind),
			),
		};
		if !out.iter().any(|s| s.same(&side)) {
			out.push(side);
		}
	}
	out.sort_by_key(|s| match s {
		Side::On(s) => (!s.kind.is_whole(), s.kind != SecurableKind::Schema, s.display()),
		Side::For(name, _) => (false, false, name.to_lowercase()),
	});
	out
}

/// One row of the grid: a permission, and the grantor of its entry (`None`: no entry yet).
#[derive(Clone, PartialEq)]
struct Row {
	/// Securable, permission, grantor and loaded state: a reload with other entries renders fresh rows.
	key: String,
	permission: String,
	grantor: Option<String>,
	state: PermissionState,
	/// A column's row: what the whole object has from that grantor.
	whole: PermissionState,
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its parts in order")]
pub(crate) fn PermissionsView(
	doc: u32,
	connection: ConnectionId,
	/// `None`: the server's permissions.
	database: Option<String>,
	subject: Subject,
) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let database = StoredValue::new(database);
	let by_grantee = matches!(subject, Subject::Grantee(_));
	let subject = StoredValue::new(subject);
	let on_server = database.with_value(Option::is_none);
	let form = RwSignal::new(None::<Result<PermissionsForm, String>>);
	let listed = RwSignal::new(Vec::<Side>::new());
	let selected = RwSignal::new(None::<Side>);
	// `None`: the whole object.
	let column = RwSignal::new(None::<String>);
	let columns = RwSignal::new(Vec::<String>::new());
	let edits = RwSignal::new(Vec::<PermissionChange>::new());
	let filter = RwSignal::new(String::new());
	let adding_kind = RwSignal::new(if on_server { ON_SERVER[0] } else { IN_DATABASE[0] });
	let adding = RwSignal::new(String::new());
	let status = RwSignal::new(None::<Result<String, String>>);
	let busy = RwSignal::new(false);
	let status_line = NodeRef::<leptos::html::Div>::new();

	let load = move || {
		spawn_local(async move {
			let call = SecurityCall::PermissionsForm {
				connection,
				database: database.get_value(),
				subject: subject.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::PermissionsForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				// What was added by hand stays in the list after a save.
				let mut list = subject.with_value(|s| listed_of(f, s));
				let _ = listed.try_update(|old| {
					let kept: Vec<Side> = old
						.iter()
						.filter(|s| !list.iter().any(|l| l.same(s)))
						.cloned()
						.collect();
					list.extend(kept);
					*old = list;
				});
				let _ = edits.try_set(Vec::new());
				let _ = selected.try_update(|sel| {
					if sel.is_none() {
						*sel = listed.get_untracked().first().cloned();
					}
				});
			}
			let _ = form.try_set(Some(loaded));
			let _ = busy.try_set(false);
		});
	};
	load();

	// The securable the page is about, as the server read it.
	let form_on = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.on.clone()));
	// The pair the grid is about.
	let pair = move || -> Option<(String, Securable)> {
		let side = selected.get()?;
		Some(match (subject.get_value(), side) {
			(Subject::Grantee(g), Side::On(s)) => (g, s),
			// With the kind the catalog has it as: the tree says only "function".
			(Subject::Securable(s), Side::For(g, _)) => (g, form_on().unwrap_or(s)),
			_ => return None,
		})
	};
	let pair_now = move || untrack(pair);

	// The columns of the object picked: another object starts at the whole of it.
	Effect::new(move |before: Option<Option<Securable>>| {
		let now = pair().map(|(_, s)| s);
		if before.as_ref() == Some(&now) {
			return now;
		}
		column.set(None);
		columns.set(Vec::new());
		if let Some(s) = now.clone().filter(|s| !s.kind.column_permissions().is_empty()) {
			spawn_local(async move {
				let call = SecurityCall::PermissionsForm {
					connection,
					database: database.get_value(),
					subject: Subject::Securable(s.clone()),
				};
				if let Ok(Reply::PermissionsForm(p)) = api.call(call).await
					&& let Ok(f) = p.open()
					&& pair_now().is_some_and(|(_, on)| on == s)
				{
					let _ = columns.try_set(f.columns);
				}
			});
		}
		now
	});

	// Effective permissions of the picked pair, read when that view is on (and again after each load).
	let effective_view = RwSignal::new(false);
	let effective = RwSignal::new(None::<Result<EffectivePermissions, String>>);
	Effect::new(move |_| {
		form.track();
		if !effective_view.get() {
			return;
		}
		let Some((who, sec)) = pair() else { return };
		let asked = (who.clone(), sec.clone());
		effective.set(None);
		spawn_local(async move {
			let call = SecurityCall::EffectivePermissions {
				connection,
				database: database.get_value(),
				grantee: who,
				securable: sec,
			};
			let got = match api.call(call).await.map(|r| match r {
				Reply::EffectivePermissions(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(e)) => Ok(e),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			// Only if that pair is still the one picked.
			if pair_now().as_ref() == Some(&asked) {
				let _ = effective.try_set(Some(got));
			}
		});
	});
	let effective_panel = move || {
		let needle = filter.with(|t| t.trim().to_uppercase());
		let who = pair().map(|(g, _)| g).unwrap_or_default();
		match effective.get() {
			None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
			Some(Err(e)) => view! {
				<p class="auth-error" role="alert">
					{e}
				</p>
			}
			.into_any(),
			Some(Ok(e)) if e.windows_unresolved => view! {
				<p class="hint">
					{t!(
						"SQL Server couldn't look up the Windows account of {0}, so it can't work out its permissions.",
						0 = who,
					)}
				</p>
			}
			.into_any(),
			Some(Ok(e)) if !e.impersonated => view! {
				<p class="hint">
					{t!(
						"SQL Server won't let this connection act as {0}: working out its permissions needs IMPERSONATE on the user.",
						0 = who,
					)}
				</p>
			}
			.into_any(),
			Some(Ok(e)) => {
				let cut = usize::try_from(e.total).unwrap_or(usize::MAX) > e.permissions.len();
				let rows: Vec<_> = e
					.permissions
					.into_iter()
					.filter(|p| needle.is_empty() || p.permission.contains(&needle))
					.collect();
				view! {
					<p class="hint">
						{if on_server {
							t!(
								"What {0} ends up with on the server, through its own permissions, its server roles and ownership, as SQL Server works it out.",
								0 = who,
							)
						} else {
							t!(
								"What {0} ends up with in this database, through its own permissions, its roles and ownership, as SQL Server works it out. Permissions its login has on the server don't show.",
								0 = who,
							)
						}}
					</p>
					{cut.then(|| view! { <p class="warning">{t!("A long list: only the first rows show.")}</p> })}
					{if rows.is_empty() {
						view! { <p class="empty">{t!("No permissions.")}</p> }.into_any()
					} else {
						view! {
							<div class="grant-scroll">
								<table class="details-table grant-table" aria-label=t!("Effective permissions")>
									<thead>
										<tr>
											<th scope="col">{t!("Permission")}</th>
											<th scope="col">{t!("Column")}</th>
										</tr>
									</thead>
									<tbody>
										{rows
											.into_iter()
											.map(|p| {
												view! {
													<tr>
														<th scope="row">{p.permission}</th>
														<td>
															<bdi dir="ltr">{p.column.unwrap_or_default()}</bdi>
														</td>
													</tr>
												}
											})
											.collect_view()}
									</tbody>
								</table>
							</div>
						}
							.into_any()
					}}
				}
				.into_any()
			}
		}
	};

	let loaded = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).cloned());
	let change = move || PermissionsChange {
		database: database.get_value(),
		subject: subject.get_value(),
		changes: edits.get(),
	};
	let problems = move || -> Vec<String> {
		let Some(f) = loaded() else { return Vec::new() };
		change().problems(&f).iter().map(|p| known(p)).collect()
	};
	let script = move || loaded().and_then(|f| permissions_script(&change(), &f).ok());
	let blocked = move || !can_change || busy.get() || edits.with(Vec::is_empty) || !problems().is_empty();

	// The grid's rows for the picked pair: each permission, once per grantor that has an entry (for a column, also per
	// grantor of the whole object's: that is what the column has until it has its own).
	let rows = move || -> Vec<Row> {
		let (Some(f), Some((who, sec))) = (loaded(), pair()) else {
			return Vec::new();
		};
		let needle = filter.with(|t| t.trim().to_uppercase());
		let column = column.get();
		let on = column.as_deref();
		let names = match on {
			Some(_) => f.column_permissions_of(&sec),
			None => f.permissions_of(&sec),
		};
		let place = format!(
			"{who}|{}|{}|{}",
			sec.kind.class(),
			sec.display(),
			on.unwrap_or_default()
		);
		let mut out = Vec::new();
		for permission in names {
			if !needle.is_empty() && !permission.contains(&needle) {
				continue;
			}
			let mut grantors: Vec<&str> = Vec::new();
			for e in &f.entries {
				if e.grantee == who
					&& (e.column.as_deref() == on || e.column.is_none())
					&& e.securable.same(&sec)
					&& e.permission == permission
					&& !grantors.contains(&e.grantor.as_str())
				{
					grantors.push(&e.grantor);
				}
			}
			for grantor in &grantors {
				let state = f.state(&who, &sec, on, &permission, grantor);
				let whole = if on.is_some() {
					f.state(&who, &sec, None, &permission, grantor)
				} else {
					PermissionState::None
				};
				out.push(Row {
					key: format!(
						"{place}|{permission}|{grantor}|{}|{}",
						state_value(state),
						state_value(whole)
					),
					permission: permission.clone(),
					grantor: Some((*grantor).to_owned()),
					state,
					whole,
				});
			}
			if grantors.is_empty() {
				out.push(Row {
					key: format!("{place}|{permission}||"),
					permission,
					grantor: None,
					state: PermissionState::None,
					whole: PermissionState::None,
				});
			}
		}
		// What is set first; staged edits don't move rows under the pointer.
		out.sort_by_key(|r| r.state == PermissionState::None && r.whole == PermissionState::None);
		out
	};
	let set = move |row: &Row, to: PermissionState| {
		let Some((grantee, securable)) = pair_now() else { return };
		let change = PermissionChange {
			grantee,
			securable,
			column: column.get_untracked(),
			permission: row.permission.clone(),
			grantor: row.grantor.clone(),
			whole: row.whole,
			from: row.state,
			to,
		};
		edits.update(|e| {
			e.retain(|c| !c.same_entry(&change));
			if change.from != change.to {
				e.push(change);
			}
		});
		status.set(None);
	};
	let shown = move |row: &Row| {
		let Some((who, sec)) = pair() else { return row.state };
		let column = column.get();
		edits.with(|e| {
			e.iter()
				.find(|c| {
					c.grantee == who
						&& c.securable.same(&sec)
						&& c.column == column
						&& c.permission == row.permission
						&& c.grantor == row.grantor
				})
				.map_or(row.state, |c| c.to)
		})
	};
	// Names the add field can take: the grantee's page by the kind picked, the object's page by who takes permissions.
	let offered = move || -> Vec<Side> {
		let Some(f) = loaded() else { return Vec::new() };
		if by_grantee {
			let class = adding_kind.get().class();
			f.securables
				.into_iter()
				.filter(|s| s.kind.class() == class)
				.map(Side::On)
				.collect()
		} else {
			f.principals
				.into_iter()
				.filter(|p| p.refused.is_none() && !p.owner)
				.map(|p| Side::For(p.name, p.kind))
				.collect()
		}
	};
	let named = |side: &Side| match side {
		Side::On(s) => s.display(),
		Side::For(name, _) => name.clone(),
	};
	let add = move || {
		let typed = adding.get_untracked().trim().to_owned();
		let kind = adding_kind.get_untracked();
		let found = if by_grantee && kind.is_whole() {
			Some(Side::On(if on_server {
				Securable::server()
			} else {
				Securable::database()
			}))
		} else {
			untrack(offered).into_iter().find(|s| named(s) == typed)
		};
		let Some(found) = found else {
			status.set(Some(Err(t!("Pick a name from the list.").to_owned())));
			return;
		};
		listed.update(|l| {
			if !l.iter().any(|s| s.same(&found)) {
				l.push(found.clone());
			}
		});
		selected.set(Some(found));
		adding.set(String::new());
		status.set(None);
	};

	let to_window = move |_| {
		let Some(text) = script() else { return };
		crate::workspace::open_script(open, docs, connection, database.get_value(), text);
	};
	let save = move |_| {
		if blocked() {
			return;
		}
		// Whose permissions change, or on what.
		let what = subject.with_value(|s| match s {
			Subject::Grantee(g) => g.clone(),
			Subject::Securable(s) if s.kind.is_whole() => {
				database.get_value().unwrap_or_else(|| kind_text(s.kind).to_owned())
			}
			Subject::Securable(s) => s.display(),
		});
		let cascades = edits.with(|e| e.iter().any(PermissionChange::cascades));
		let question = match (by_grantee, cascades) {
			(true, true) => t!(
				"Change the permissions of {0}? Taking back a grant option also takes back what {0} granted on to others.",
				0 = what.clone()
			),
			(true, false) => t!("Change the permissions of {0}?", 0 = what.clone()),
			(false, true) => t!(
				"Change the permissions on {0}? Taking back a grant option also takes back what was granted on to others.",
				0 = what.clone()
			),
			(false, false) => t!("Change the permissions on {0}?", 0 = what.clone()),
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Save"), false, move || {
			busy.set(true);
			status.set(None);
			let c = change();
			spawn_local(async move {
				match api.call(SecurityCall::SavePermissions { connection, change: c }).await {
					Ok(_) => {
						let text = if by_grantee {
							t!("Permissions of {0} saved.", 0 = what)
						} else {
							t!("Permissions on {0} saved.", 0 = what)
						};
						crate::notices::tell(crate::notices::Kind::Ok, &text, "");
						let _ = status.try_set(Some(Ok(text)));
						// Busy until the page has the entries again.
						load();
					}
					Err(e) => {
						let _ = busy.try_set(false);
						let _ = status.try_set(Some(Err(e.message)));
					}
				}
				if let Some(line) = status_line.get_untracked() {
					let _ = line.focus();
				}
			});
		});
	};

	let body = move |f: PermissionsForm| {
		// A principal that takes no permissions; an object's page only leaves such principals out of what can be added.
		let refused = by_grantee
			.then(|| f.principals.first().and_then(|p| p.refused))
			.flatten()
			.map(|r| known(r.why()));
		let page_frozen = !can_change || refused.is_some();
		let sees_all = f.sees_all;
		let others = f.others;
		let principals = StoredValue::new(f.principals);
		// The principal picked: who can be acted as, and whether its entries change.
		let picked = Memo::new(move |_| -> Option<Principal> {
			let (who, _) = pair()?;
			principals.with_value(|all| all.iter().find(|p| p.name == who).cloned())
		});
		let frozen = move || page_frozen || picked.with(|p| p.as_ref().is_some_and(|p| p.refused.is_some() || p.owner));
		let impersonable = move || picked.with(|p| p.as_ref().is_some_and(|p| p.impersonable));
		let pick_list = format!("securable-picks-{doc}");
		let pick_id = pick_list.clone();
		let entries = StoredValue::new(f.entries);
		// The columns' own entries of the pair picked.
		let column_entries = move || {
			let Some((who, sec)) = pair() else { return Vec::new() };
			entries.with_value(|all| {
				all
					.iter()
					.filter(|e| e.column.is_some() && e.grantee == who && e.securable.same(&sec))
					.cloned()
					.collect::<Vec<_>>()
			})
		};
		view! {
			{refused.map(|why| view! { <p class="hint">{why}</p> })}
			{(!sees_all)
				.then(|| {
					view! {
						<p class="hint">
							{if on_server {
								t!("Without VIEW ANY DEFINITION on the server, some entries may not show.")
							} else {
								t!("Without VIEW DEFINITION on the database, some entries may not show.")
							}}
						</p>
					}
				})}
			{(others > 0)
				.then(|| {
					view! {
						<p class="hint">
							{t!(
								"{0} more permissions are on kinds this page doesn't show (message types, contracts, routes, …).", 0 = others
							)}
						</p>
					}
				})}
			<div class="securables">
				<fieldset class="card securable-list">
					<legend>{if by_grantee { t!("Securables") } else { t!("Users and roles") }}</legend>
					<Show when=move || listed.with(Vec::is_empty)>
						<p class="empty">{t!("No explicit permissions.")}</p>
					</Show>
					<ul role="list">
						<For each=move || listed.get() key=Side::key let:s>
							{
								let pick = s.clone();
								let same = s.clone();
								let changed = s.clone();
								view! {
									<li>
										<button
											class="flat"
											class:is-active=move || selected.with(|sel| sel.as_ref().is_some_and(|x| x.same(&same)))
											aria-pressed=move || { selected.with(|sel| sel.as_ref().is_some_and(|x| x.same(&s))).to_string() }
											on:click=move |_| selected.set(Some(pick.clone()))
										>
											{changed.label()}
										</button>
									</li>
								}
							}
						</For>
					</ul>
					{(!page_frozen)
						.then(|| {
							view! {
								<div class="member-add">
									{by_grantee
										.then(|| {
											let kinds = if on_server { &ON_SERVER[..] } else { &IN_DATABASE[..] };
											view! {
												<select
													aria-label=t!("Kind of securable")
													on:change=move |ev| {
														let class = event_target_value(&ev);
														if let Some(kind) = kinds.iter().find(|k| k.class().eq_ignore_ascii_case(&class)) {
															adding_kind.set(*kind);
														}
														adding.set(String::new());
													}
												>
													{kinds
														.iter()
														.map(|k| {
															view! { <option value=k.class().to_ascii_lowercase()>{kind_text(*k)}</option> }
														})
														.collect_view()}
												</select>
											}
										})}
									<input
										autocomplete="off"
										spellcheck="false"
										list=pick_list
										aria-label=if by_grantee { t!("Securable to add") } else { t!("User or role to add") }
										placeholder=move || {
											if by_grantee && adding_kind.get().in_schema() { t!("schema.name") } else { t!("Name") }
										}
										disabled=move || by_grantee && adding_kind.get().is_whole()
										prop:value=move || adding.get()
										on:input=move |ev| adding.set(event_target_value(&ev))
										on:keydown=move |ev| {
											if ev.key() == "Enter" && !ev.is_composing() {
												ev.prevent_default();
												add();
											}
										}
									/> <button class="flat" on:click=move |_| add()>
										{icon("plus")}
										{t!("Add")}
									</button>
									<datalist id=pick_id>
										{move || {
											let typed = adding.with(|t| t.trim().to_lowercase());
											offered()
												.iter()
												.map(named)
												.filter(|n| typed.is_empty() || n.to_lowercase().contains(&typed))
												.take(OFFERED)
												.map(|n| view! { <option value=n /> })
												.collect_view()
										}}
									</datalist>
								</div>
							}
						})}
				</fieldset>
				<fieldset class="card securable-grants">
					<legend>
						{move || { selected.get().map_or_else(|| t!("Permissions").into_any(), |s| s.label().into_any()) }}
					</legend>
					<Show
						when=move || selected.with(Option::is_some)
						fallback=move || {
							view! {
								<p class="empty">
									{if by_grantee { t!("Pick or add a securable.") } else { t!("Pick or add a user or role.") }}
								</p>
							}
						}
					>
						{move || {
							impersonable()
								.then(|| {
									view! {
										<div class="segmented-buttons" role="group" aria-label=t!("Which permissions")>
											<button
												class="flat"
												aria-pressed=move || (!effective_view.get()).to_string()
												on:click=move |_| effective_view.set(false)
											>
												{t!("Explicit")}
											</button>
											<button
												class="flat"
												aria-pressed=move || effective_view.get().to_string()
												on:click=move |_| effective_view.set(true)
											>
												{t!("Effective")}
											</button>
										</div>
									}
								})
						}}
						<div class="list-tools">
							<Show when=move || !effective_view.get() && columns.with(|c| !c.is_empty())>
								<select
									class="mapping-filter"
									aria-label=t!("On the whole object or a column")
									on:change=move |ev| {
										let v = event_target_value(&ev);
										column.set(Some(v).filter(|v| !v.is_empty()));
									}
								>
									<option value="" selected=move || column.with(Option::is_none)>
										{t!("The whole object")}
									</option>
									<For each=move || columns.get() key=Clone::clone let:name>
										{
											let (value, same) = (name.clone(), name.clone());
											view! {
												<option value=value selected=move || column.with(|c| c.as_ref() == Some(&same))>
													{t!("Column {0}", 0 = name)}
												</option>
											}
										}
									</For>
								</select>
							</Show>
							<input
								class="mapping-filter"
								type="search"
								autocomplete="off"
								aria-label=t!("Filter permissions")
								placeholder=t!("Filter")
								prop:value=move || filter.get()
								on:input=move |ev| filter.set(event_target_value(&ev))
							/>
						</div>
						<Show when=move || !(effective_view.get() && impersonable()) fallback=effective_panel>
							<div class="grant-scroll">
								<table class="details-table grant-table" aria-label=t!("Permissions")>
									<thead>
										<tr>
											<th scope="col">{t!("Permission")}</th>
											<th scope="col">{t!("Grantor")}</th>
											<th scope="col">{t!("State")}</th>
										</tr>
									</thead>
									<tbody>
										<For each=rows key=|r| r.key.clone() let:r>
											{
												let row = StoredValue::new(r.clone());
												let Row { permission, grantor, state, whole, .. } = r;
												let now = Memo::new(move |_| row.with_value(shown));
												let changed = move || now.get() != state;
												let whole_text = (whole != PermissionState::None)
													.then(|| t!("As the whole object ({0})", 0 = state_text(whole)));
												let on_column = column.with_untracked(Option::is_some);
												let states: Vec<PermissionState> = if on_column {
													let mut states = column_states(whole);
													if !states.contains(&state) {
														states.push(state);
													}
													states
												} else {
													STATES[..4].iter().map(|(s, _)| *s).collect()
												};
												let name = grantor
													.as_ref()
													.map_or_else(
														|| t!("{0}: state", 0 = permission.clone()),
														|g| t!("{0} from {1}: state", 0 = permission.clone(), 1 = g.clone()),
													);
												// A column of its own has what the whole object has until it says otherwise.
												// An entry that is there shows, whatever it is.
												view! {
													<tr class:changed=changed>
														<th scope="row">{permission}</th>
														<td>
															<bdi dir="ltr">{grantor.clone().unwrap_or_default()}</bdi>
														</td>
														<td>
															<select
																aria-label=name
																disabled=frozen
																prop:value=move || state_value(now.get())
																on:change=move |ev| {
																	let to = STATES
																		.iter()
																		.find(|(_, v)| *v == event_target_value(&ev))
																		.map_or(PermissionState::None, |(s, _)| *s);
																	row.with_value(|r| set(r, to));
																}
															>
																{states
																	.into_iter()
																	.map(|s| {
																		let text = match &whole_text {
																			Some(text) if s == PermissionState::None => text.clone(),
																			_ => state_text(s).to_owned(),
																		};
																		view! {
																			<option value=state_value(s) selected=move || now.get() == s>
																				{text}
																			</option>
																		}
																	})
																	.collect_view()}
															</select>
														</td>
													</tr>
												}
											}
										</For>
									</tbody>
								</table>
							</div>
							{move || {
								if column.with(Option::is_some) {
									return None;
								}
								let (who, sec) = pair()?;
								let own = column_entries();
								let mut replaced: Vec<String> = edits
									.with(|e| {
										e.iter()
											.filter(|c| c.grantee == who && c.securable.same(&sec) && c.column.is_none())
											.map(|c| c.permission.clone())
											.filter(|p| own.iter().any(|e| &e.permission == p))
											.collect()
									});
								replaced.sort();
								replaced.dedup();
								(!replaced.is_empty())
									.then(|| {
										view! {
											<p class="warning">
												{t!(
													"Changing {0} on the whole object replaces its column permissions for {0}.",
																		0 = replaced.join(", "),
												)}
											</p>
										}
									})
							}}
							{move || {
								let own = column_entries();
								(!own.is_empty())
									.then(|| {
										view! {
											<p class="hint">{t!("Columns with permissions of their own:")}</p>
											<ul class="column-grants">
												{own
													.into_iter()
													.map(|e| {
														let name = e.column.unwrap_or_default();
														let go = name.clone();
														view! {
															<li>
																<button class="flat" type="button" on:click=move |_| column.set(Some(go.clone()))>
																	<bdi dir="ltr">{name}</bdi>
																</button>
																" "
																{e.permission}
																": "
																{state_text(e.state)}
																" · "
																<bdi dir="ltr">{e.grantor}</bdi>
															</li>
														}
													})
													.collect_view()}
											</ul>
										}
									})
							}}
						</Show>
					</Show>
				</fieldset>
			</div>
		}
		.into_any()
	};

	view! {
		<div
			class="page-form login-page securables-page"
			role="form"
			aria-label=if by_grantee { t!("Securables") } else { t!("Permissions") }
		>
			<header class="page-head">
				<h2>{move || Documents::permissions_title(database.get_value().as_deref(), &subject.get_value())}</h2>
			</header>
			{move || match form.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(f)) => body(f),
			}}
			<footer class="page-actions">
				<button
					class="flat"
					disabled=move || busy.get()
					on:click=move |_| {
						busy.set(true);
						status.set(None);
						load();
					}
				>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none_or(|s| s.is_empty()) on:click=to_window>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite" tabindex="-1" node_ref=status_line>
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing permissions needs an operator.")}</p> }.into_any());
						}
						let problems = problems();
						if problems.is_empty() || edits.with(Vec::is_empty) {
							return status
								.get()
								.map(|s| match s {
									Ok(text) => view! { <p class="success">{text}</p> }.into_any(),
									Err(text) => {
										view! {
											<p class="auth-error" role="alert">
												{text}
											</p>
										}
											.into_any()
									}
								});
						}
						Some(
							view! { <ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul> }
								.into_any(),
						)
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=blocked on:click=save>
						{move || {
							let n = edits.with(Vec::len);
							if n == 0 { t!("Save").to_owned() } else { t!("Save ({0})", 0 = n) }
						}}
					</button>
				</Show>
			</footer>
		</div>
	}
}
