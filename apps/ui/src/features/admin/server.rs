//! Server Properties (SSMS: the server's Properties): facts about the instance, and its settings by topic — memory,
//! processors, security, connections and database defaults. The settings are server configuration options
//! (`sp_configure`) and, on SQL Server for Windows, registry values (authentication, login auditing, default folders);
//! changes become one script, opened or run in a query window. Server Configuration lists every option.

use std::collections::HashMap;

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::server::{Configurations, RegistryChange, ServerProperties};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::configure::{changes_landed_guard, configure_script, registry_script};
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn server_title(server: &str) -> String {
	t!("Server Properties · {0}", 0 = server)
}

/// `user options` bits: what each sets for new sessions.
const USER_OPTIONS: [(i64, &str); 15] = [
	(1, "DISABLE_DEF_CNST_CHK"),
	(2, "IMPLICIT_TRANSACTIONS"),
	(4, "CURSOR_CLOSE_ON_COMMIT"),
	(8, "ANSI_WARNINGS"),
	(16, "ANSI_PADDING"),
	(32, "ANSI_NULLS"),
	(64, "ARITHABORT"),
	(128, "ARITHIGNORE"),
	(256, "QUOTED_IDENTIFIER"),
	(512, "NOCOUNT"),
	(1024, "ANSI_NULL_DFLT_ON"),
	(2048, "ANSI_NULL_DFLT_OFF"),
	(4096, "CONCAT_NULL_YIELDS_NULL"),
	(8192, "NUMERIC_ROUNDABORT"),
	(16384, "XACT_ABORT"),
];

/// An option on the page: its name in `sys.configurations`, its label, and whether it is on / off.
type OptionField = (&'static str, &'static str, bool);

/// Each section's title and options.
fn sections() -> [(&'static str, Vec<OptionField>); 5] {
	[
		(
			t!("Memory"),
			vec![
				("min server memory (MB)", t!("Minimum server memory (MB)"), false),
				("max server memory (MB)", t!("Maximum server memory (MB)"), false),
			],
		),
		(
			t!("Processors"),
			vec![("max worker threads", t!("Maximum worker threads (0: automatic)"), false)],
		),
		(
			t!("Security"),
			vec![
				(
					"cross db ownership chaining",
					t!("Cross-database ownership chaining"),
					true,
				),
				("c2 audit mode", t!("C2 audit tracing"), true),
				(
					"common criteria compliance enabled",
					t!("Common Criteria compliance"),
					true,
				),
			],
		),
		(
			t!("Connections"),
			vec![
				("user connections", t!("Maximum connections (0: unlimited)"), false),
				("remote access", t!("Allow remote connections to this server"), true),
				(
					"remote query timeout (s)",
					t!("Remote query timeout (seconds; 0: none)"),
					false,
				),
				(
					"remote proc trans",
					t!("Require distributed transactions for server-to-server calls"),
					true,
				),
				(
					"query governor cost limit",
					t!("Query governor cost limit (0: none)"),
					false,
				),
			],
		),
		(
			t!("Database settings"),
			vec![
				("fill factor (%)", t!("Default index fill factor (%; 0: full)"), false),
				("backup compression default", t!("Compress backups"), true),
				("backup checksum default", t!("Back up with checksum"), true),
				("media retention", t!("Backup media retention (days)"), false),
				(
					"recovery interval (min)",
					t!("Recovery interval (minutes; 0: automatic)"),
					false,
				),
			],
		),
	]
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn ServerPropertiesView(connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	});
	let server = StoredValue::new(server);
	let facts = RwSignal::new(None::<Result<ServerProperties, String>>);
	let options = RwSignal::new(None::<Configurations>);
	// The options' reply: `None` while it comes (or for a reader), `Some(Err)` when it failed.
	let options_error = RwSignal::new(None::<String>);
	let busy = RwSignal::new(false);
	// Option name → value as typed; registry values as edited.
	let edits = RwSignal::new(HashMap::<String, String>::new());
	let login_mode = RwSignal::new(None::<u8>);
	let audit_level = RwSignal::new(None::<u8>);
	let paths = RwSignal::new([String::new(), String::new(), String::new()]);
	let sent = RwSignal::new(false);
	let load = move || {
		if busy.get_untracked() {
			return;
		}
		busy.set(true);
		facts.set(None);
		options.set(None);
		options_error.set(None);
		sent.set(false);
		spawn_local(async move {
			let loaded = match api
				.call(ServerCall::ServerProperties { connection })
				.await
				.map(|r| match r {
					Reply::ServerProperties(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(p)) => Ok(p),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(p) = &loaded {
				let _ = login_mode.try_set(p.login_mode);
				let _ = audit_level.try_set(p.audit_level);
				let _ = paths.try_set([
					p.data_path.clone().unwrap_or_default(),
					p.log_path.clone().unwrap_or_default(),
					p.backup_path.clone().unwrap_or_default(),
				]);
			}
			let _ = facts.try_set(Some(loaded));
			// The options need an operator; without, the page shows the facts only.
			if can_change {
				match api.call(ServerCall::Configurations { connection }).await {
					Ok(Reply::Configurations(c)) => {
						let _ = edits.try_set(
							c.options
								.iter()
								.map(|o| (o.name.clone(), o.value.to_string()))
								.collect(),
						);
						let _ = options.try_set(Some(c));
					}
					Ok(_) => {
						let _ = options_error.try_set(Some(t!("unexpected reply").to_owned()));
					}
					Err(e) => {
						let _ = options_error.try_set(Some(e.message));
					}
				}
			}
			let _ = busy.try_set(false);
		});
	};
	load();
	Effect::new(move |_| {
		edits.track();
		login_mode.track();
		audit_level.track();
		paths.track();
		sent.set(false);
	});

	let changes = move || -> Vec<(String, i64)> {
		options.with(|c| {
			c.as_ref()
				.map(|c| {
					edits.with(|e| {
						c.options
							.iter()
							.filter_map(|o| {
								let typed = e.get(&o.name)?.trim().parse::<i64>().ok()?;
								(typed != o.value).then(|| (o.name.clone(), typed))
							})
							.collect()
					})
				})
				.unwrap_or_default()
		})
	};
	let registry = move || -> RegistryChange {
		facts.with(|f| match f {
			Some(Ok(p)) if p.registry() => {
				let [data, log, backup] = paths.get();
				let changed =
					|now: &Option<String>, typed: String| (now.as_deref().unwrap_or("") != typed.trim()).then_some(typed);
				RegistryChange {
					login_mode: login_mode.get().filter(|m| Some(*m) != p.login_mode),
					audit_level: audit_level.get().filter(|a| Some(*a) != p.audit_level),
					data_path: changed(&p.data_path, data),
					log_path: changed(&p.log_path, log),
					backup_path: changed(&p.backup_path, backup),
				}
			}
			_ => RegistryChange::default(),
		})
	};
	// An option's label on the page (its name for one the page doesn't show).
	let label_of = |name: &str| {
		sections()
			.into_iter()
			.flat_map(|(_, fields)| fields)
			.find(|(n, _, _)| *n == name)
			.map_or_else(|| name.to_owned(), |(_, label, _)| label.to_owned())
	};
	let problems = move || -> Vec<String> {
		let mut out: Vec<String> = registry().problems().iter().map(|p| known(p)).collect();
		options.with(|c| {
			let Some(c) = c else { return };
			edits.with(|e| {
				for o in &c.options {
					let Some(text) = e.get(&o.name) else { continue };
					match text.trim().parse::<i64>() {
						Ok(n) if n == o.value => {}
						Err(_) => out.push(t!("{0}: give a whole number.", 0 = label_of(&o.name))),
						Ok(n) if !o.accepts(n) => out.push(t!(
							"{0}: between {1} and {2}.",
							0 = label_of(&o.name),
							1 = o.minimum,
							2 = o.maximum
						)),
						Ok(_) => {}
					}
				}
				let number = |name: &str| e.get(name).and_then(|t| t.trim().parse::<i64>().ok());
				if let (Some(min), Some(max)) = (number("min server memory (MB)"), number("max server memory (MB)"))
					&& min > max
				{
					out.push(t!("The minimum server memory is above the maximum.").to_owned());
				}
				if number("user options").is_some_and(|u| u & 1024 != 0 && u & 2048 != 0) {
					out.push(t!("ANSI_NULL_DFLT_ON and ANSI_NULL_DFLT_OFF can't both be on.").to_owned());
				}
			});
		});
		out
	};
	let warnings = move || -> Vec<String> {
		let mut out = Vec::new();
		let changes = changes();
		if changes.iter().any(|(n, v)| n == "max server memory (MB)" && *v < 1024) {
			out.push(
				t!("A maximum server memory this low can leave SQL Server too little to start or to let you in.").to_owned(),
			);
		}
		let restart = options.with(|c| {
			c.as_ref().is_some_and(|c| {
				changes
					.iter()
					.any(|(n, _)| c.options.iter().any(|o| o.name == *n && !o.dynamic))
			})
		});
		let reg = registry();
		if restart || reg != RegistryChange::default() {
			out.push(t!("Some of these apply only after SQL Server restarts.").to_owned());
		}
		let set_to = |name: &str| changes.iter().find(|(n, _)| n == name).map(|(_, v)| *v);
		if set_to("query governor cost limit").is_some_and(|v| v > 0 && v < 300) {
			out.push(t!("A query governor limit this low cancels many queries at once, SSMW's own included.").to_owned());
		}
		if set_to("user connections").is_some_and(|v| v > 0 && v < 50) {
			out.push(t!("This few connections can turn SSMW and other applications away after the restart.").to_owned());
		}
		if set_to("user options").is_some_and(|v| v & 2 != 0) {
			out.push(
				t!("IMPLICIT_TRANSACTIONS opens a transaction in every new session, query windows too: work stays uncommitted and holds locks until it is committed.")
					.to_owned(),
			);
		}
		if set_to("c2 audit mode") == Some(1) {
			out.push(t!("With C2 auditing, SQL Server stops when its trace folder is full.").to_owned());
		}
		if reg.login_mode == Some(1) {
			out.push(
				t!("With Windows authentication only, SQL Server logins (and SSMW, if it signs in with one) can't sign in after the restart.")
					.to_owned(),
			);
		}
		out
	};
	let script = move || -> Option<String> {
		if !problems().is_empty() {
			return None;
		}
		let changes = changes();
		let managed = facts.with(|f| matches!(f, Some(Ok(p)) if p.managed_instance));
		let configure = options.with(|c| {
			c.as_ref()
				.filter(|_| !changes.is_empty())
				.map(|c| configure_script(&c.options, &changes, managed))
		});
		let registry = registry_script(&registry());
		let text = match (configure, registry.is_empty()) {
			(None, true) => return None,
			(Some(c), true) => c,
			(None, false) => registry,
			// The registry only once the options changed.
			(Some(c), false) => c + &changes_landed_guard(&changes) + registry.trim_start_matches("USE [master];\nGO\n"),
		};
		Some(text)
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some("master".into()), Some(text));
			return;
		}
		let windows_only = registry().login_mode == Some(1);
		// A change that can lock everyone out is always asked about.
		let risky = windows_only
			|| changes()
				.iter()
				.any(|(n, v)| (n == "max server memory (MB)" && *v < 1024) || (n == "user connections" && *v > 0 && *v < 50));
		let question = if windows_only {
			t!(
				"Change the settings of {0}? After the restart only Windows logins can sign in: SQL Server logins, SSMW's too if it uses one, are locked out.",
				0 = server.get_value()
			)
		} else {
			t!("Change the settings of {0}?", 0 = server.get_value())
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), risky, move || {
			docs.open_query_and_run(connection, server.get_value(), Some("master".into()), text);
			sent.set(true);
		});
	};

	// One option's field; `None` when the server doesn't have it (Managed Instance lacks some).
	let option_field = move |name: &'static str, label: &'static str, switch: bool, locked: bool| {
		let option = options.with_untracked(|c| {
			c.as_ref()
				.and_then(|c| c.options.iter().find(|o| o.name == name).cloned())
		})?;
		let locked = locked || options.with_untracked(|c| c.as_ref().is_some_and(|c| !c.can_alter));
		let note = {
			let mut parts = Vec::new();
			if option.pending() {
				parts.push(t!("running {0}", 0 = option.value_in_use));
			}
			if !option.dynamic {
				parts.push(t!("after a restart").to_owned());
			}
			(!parts.is_empty()).then(|| parts.join(", "))
		};
		let value = move || edits.with(|e| e.get(name).cloned().unwrap_or_default());
		let set = move |v: String| {
			edits.update(|e| {
				e.insert(name.to_owned(), v);
			});
		};
		Some(if switch {
			view! {
				<label class="check" title=option.description.clone()>
					<input
						type="checkbox"
						disabled=locked
						prop:checked=move || value().trim() == "1"
						on:change=move |ev| set(if event_target_checked(&ev) { "1".into() } else { "0".into() })
					/>
					{label}
				</label>
				{note.clone().map(|n| view! { <span class="hint option-note">{n}</span> })}
			}
			.into_any()
		} else {
			view! {
				<label title=option
					.description
					.clone()>
					{label}
					<input
						class="number"
						inputmode="numeric"
						disabled=locked
						prop:value=value
						on:input=move |ev| set(event_target_value(&ev))
					/> {note.map(|n| view! { <span class="hint option-note">{n}</span> })}
				</label>
			}
			.into_any()
		})
	};

	let body = move |p: ServerProperties| {
		let locked = !can_change;
		let registry_open = p.registry() && can_change;
		let fact = |label: &'static str, value: Option<String>| {
			value.map(|v| {
				view! {
					<dt>{label}</dt>
					<dd>{v}</dd>
				}
			})
		};
		let version = [Some(p.version.clone()), p.level.clone(), p.update_level.clone()]
			.into_iter()
			.flatten()
			.collect::<Vec<_>>()
			.join(" ");
		let yes_no = |b: bool| (if b { t!("Yes") } else { t!("No") }).to_owned();
		let has_options = options.with_untracked(Option::is_some);
		let linux = p.linux;
		let security_why = if p.managed_instance {
			Some(t!("Managed Instance keeps these itself.").to_owned())
		} else if linux {
			Some(
				t!("On Linux, SQL Server and Windows authentication is always on, and login auditing isn't set here.")
					.to_owned(),
			)
		} else if !p.sysadmin {
			Some(t!("Changing these needs sysadmin.").to_owned())
		} else if p.login_mode.is_none() {
			Some(t!("The registry couldn't be read.").to_owned())
		} else {
			None
		};
		let registry_why = if p.managed_instance {
			Some(t!("Managed Instance keeps these itself.").to_owned())
		} else if linux {
			Some(t!(
				"On Linux these are set with mssql-conf, e.g. sudo /opt/mssql/bin/mssql-conf set filelocation.defaultdatadir /data, then a restart."
			).to_owned())
		} else if !p.sysadmin {
			Some(t!("Changing these needs sysadmin.").to_owned())
		} else if p.login_mode.is_none() {
			Some(t!("The registry couldn't be read.").to_owned())
		} else {
			None
		};
		let path_field = move |i: usize, label: &'static str| {
			view! {
				<label>
					{label}
					<input
						dir="ltr"
						disabled=!registry_open
						prop:value=move || paths.with(|p| p[i].clone())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							paths.update(|p| p[i] = v);
						}
					/>
				</label>
			}
		};
		view! {
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<dl class="properties-list">
					<dt>{t!("Name")}</dt>
					<dd>{p.name.clone()}</dd>
					<dt>{t!("Edition")}</dt>
					<dd>{p.edition.clone()}</dd>
					<dt>{t!("Version")}</dt>
					<dd>{version}</dd>
					{fact(t!("Operating system"), p.host.clone())}
					{fact(t!("Processors"), p.cpus.map(|n| n.to_string()))}
					{fact(t!("Memory"), p.memory_mb.map(|m| format!("{m} MB")))}
					{fact(t!("Server collation"), p.collation.clone())}
					{fact(t!("Started (UTC)"), p.started.clone())}
					<dt>{t!("Clustered")}</dt>
					<dd>{yes_no(p.clustered)}</dd>
					<dt>{t!("Always On availability groups")}</dt>
					<dd>{yes_no(p.hadr)}</dd>
					<dt>{t!("Full-text search")}</dt>
					<dd>{yes_no(p.full_text)}</dd>
				</dl>
			</fieldset>
			{(!can_change).then(|| view! { <p class="hint">{t!("The server's settings show for operators.")}</p> })}
			{(can_change && !has_options)
				.then(|| match options_error.get_untracked() {
					Some(e) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				})}
			{(has_options && options.with_untracked(|c| c.as_ref().is_some_and(|c| !c.can_alter)))
				.then(|| view! { <p class="hint">{t!("Changing options needs the ALTER SETTINGS permission.")}</p> })}
			{has_options
				.then(|| {
					sections()
						.into_iter()
						.map(|(title, fields)| {
							let security = title == t!("Security");
							let connections = title == t!("Connections");
							let defaults = title == t!("Database settings");
							let registry_why = registry_why.clone();
							let security_why = security_why.clone();
							view! {
								<fieldset class="card">
									<legend>{title}</legend>
									{security
										.then(|| {
											view! {
												<div class="form-grid">
													<label>
														{t!("Server authentication")}
														<select
															disabled=!registry_open
															on:change=move |ev| login_mode.set(event_target_value(&ev).parse().ok())
														>
															<option value="1" prop:selected=move || login_mode.get() == Some(1)>
																{t!("Windows authentication only")}
															</option>
															<option value="2" prop:selected=move || login_mode.get() == Some(2)>
																{t!("SQL Server and Windows authentication")}
															</option>
															{p
																.login_mode
																.is_none()
																.then(|| {
																	let running = if p.windows_only {
																		t!("Windows only (running now)")
																	} else {
																		t!("SQL Server and Windows (running now)")
																	};
																	view! {
																		<option value="" prop:selected=move || login_mode.get().is_none()>
																			{running}
																		</option>
																	}
																})}
														</select>
													</label>
													<label>
														{t!("Login auditing")}
														<select
															disabled=!registry_open
															on:change=move |ev| audit_level.set(event_target_value(&ev).parse().ok())
														>
															{[
																(0_u8, t!("None")),
																(2, t!("Failed logins only")),
																(1, t!("Successful logins only")),
																(3, t!("Failed and successful logins")),
															]
																.into_iter()
																.map(|(v, label)| {
																	view! {
																		<option value=v.to_string() prop:selected=move || audit_level.get() == Some(v)>
																			{label}
																		</option>
																	}
																})
																.collect_view()}
															{p
																.audit_level
																.is_none()
																.then(|| {
																	view! {
																		<option value="" prop:selected=move || audit_level.get().is_none()>
																			{t!("Not read")}
																		</option>
																	}
																})}
														</select>
													</label>
												</div>
												{security_why.clone().map(|w| view! { <p class="hint">{w}</p> })}
											}
										})}
									<div class="form-grid">
										{fields
											.into_iter()
											.filter_map(|(name, label, switch)| option_field(name, label, switch, locked))
											.collect_view()}
									</div>
									{connections
										.then(|| {
											options
												.with_untracked(|c| {
													c.as_ref().is_some_and(|c| c.options.iter().any(|o| o.name == "user options"))
												})
												.then(|| {
													view! {
														<fieldset class="checks role-checks">
															<legend>{t!("Default connection options (user options)")}</legend>
															{USER_OPTIONS
																.into_iter()
																.map(|(bit, name)| {
																	let on = move || {
																		edits
																			.with(|e| {
																				e.get("user options")
																					.and_then(|t| t.trim().parse::<i64>().ok())
																					.is_some_and(|u| u & bit != 0)
																			})
																	};
																	view! {
																		<label class="check">
																			<input
																				type="checkbox"
																				disabled=locked
																				prop:checked=on
																				on:change=move |ev| {
																					let checked = event_target_checked(&ev);
																					edits
																						.update(|e| {
																							let now = e
																								.get("user options")
																								.and_then(|t| t.trim().parse::<i64>().ok())
																								.unwrap_or(0);
																							let next = if checked { now | bit } else { now & !bit };
																							e.insert("user options".into(), next.to_string());
																						});
																				}
																			/>
																			{name}
																		</label>
																	}
																})
																.collect_view()}
														</fieldset>
													}
												})
										})}
									{defaults
										.then(|| {
											view! {
												<div class="form-grid">
													{path_field(0, t!("Default data folder"))} {path_field(1, t!("Default log folder"))}
													{path_field(2, t!("Default backup folder"))}
												</div>
												{registry_why.clone().map(|w| view! { <p class="hint">{w}</p> })}
											}
										})}
								</fieldset>
							}
						})
						.collect_view()
				})}
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page server-page" role="form" aria-label=move || server.with_value(|s| server_title(s))>
			<header class="page-head">
				<h2>{move || server.with_value(|s| server_title(s))}</h2>
			</header>
			{move || match facts.get() {
				None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
				Some(Err(e)) => {
					view! {
						<p class="auth-error" role="alert">
							{e}
						</p>
					}
						.into_any()
				}
				Some(Ok(p)) => {
					let _ = options.get();
					let _ = options_error.get();
					body(p)
				}
			}}
			<footer class="page-actions">
				<button class="flat" aria-busy=move || busy.get().then_some("true") on:click=move |_| load()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if !can_change {
							return Some(view! { <p class="hint">{t!("Changing the server needs an operator.")}</p> }.into_any());
						}
						if sent.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						let problems = problems();
						if !problems.is_empty() {
							return Some(
								view! {
									<ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul>
								}
									.into_any(),
							);
						}
						let warnings = warnings();
						(!warnings.is_empty())
							.then(|| warnings.into_iter().map(|w| view! { <p class="warning">{w}</p> }).collect_view().into_any())
					}}
				</div>
				<Show when=move || can_change>
					<button class="primary" disabled=move || script().is_none() || sent.get() on:click=move |_| to_window(true)>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
