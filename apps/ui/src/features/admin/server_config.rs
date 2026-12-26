//! Server Configuration: every `sp_configure` option with its configured and running value, range and whether it
//! waits for a restart, by topic. Changed values wait in the panel beside the list, with what will run; then Apply or
//! Open as script (`sp_configure` + RECONFIGURE in a query window).

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::server::{Configuration, Configurations};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::configure::configure_script;
use ssmw_ui_kit::{icon, tr};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// A typed value checked against the option's range.
fn parse(text: &str, option: &Configuration) -> Result<i64, String> {
	let value: i64 = text
		.trim()
		.parse()
		.map_err(|_| t!("{0}: a whole number, please", 0 = option.name))?;
	if !option.accepts(value) {
		return Err(t!(
			"{0}: between {1} and {2} (or 0)",
			0 = option.name,
			1 = option.minimum,
			2 = option.maximum
		));
	}
	Ok(value)
}

/// `0 to 32767`; the limits of a 4-byte integer are no news.
fn range(o: &Configuration) -> String {
	let max = i64::from(i32::MAX);
	match (o.minimum <= -max, o.maximum >= max) {
		(true, true) => "any".to_owned(),
		(false, true) => t!("{0} and up", 0 = o.minimum),
		_ => t!("{0} to {1}", 0 = o.minimum, 1 = o.maximum),
	}
}

/// What an option is about, for the list on the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Topic {
	Memory,
	Security,
	Connections,
	Databases,
	Backup,
	Agent,
	Advanced,
	All,
}

impl Topic {
	const LIST: [(Self, &'static str, &'static str); 8] = [
		(Self::Memory, "cpu", n!("Memory and CPU")),
		(Self::Security, "shield-check", n!("Security")),
		(Self::Connections, "plug", n!("Connections")),
		(Self::Databases, "database", n!("Database settings")),
		(Self::Backup, "archive", n!("Backup and recovery")),
		(Self::Agent, "bell", n!("Agent and alerts")),
		(Self::Advanced, "sliders-horizontal", n!("Advanced")),
		(Self::All, "list", n!("All options")),
	];

	fn of(option: &str) -> Self {
		let name = option.to_lowercase();
		let any = |words: &[&str]| words.iter().any(|w| name.contains(w));
		if any(&["agent xps", "mail", "smo and dmo", "blocked process"]) {
			Self::Agent
		} else if any(&["backup", "media retention", "recovery interval"]) {
			Self::Backup
		} else if any(&[
			"memory",
			"parallelism",
			"affinity",
			"worker threads",
			"numa",
			"priority boost",
			"lightweight pooling",
			"query wait",
			"query governor",
			"ad hoc workloads",
			"processor",
		]) {
			Self::Memory
		} else if any(&[
			"ownership",
			"criteria",
			"c2 audit",
			"clr",
			"ole automation",
			"xp_cmdshell",
			"ad hoc distributed",
			"external",
			"contained",
			"access check",
			"ekm",
			"credentials",
			"filesystem",
			"allow updates",
			"triggers",
			"default trace",
		]) {
			Self::Security
		} else if any(&["user connections", "user options", "remote", "packet", "text repl"]) {
			Self::Connections
		} else if any(&[
			"fill factor",
			"full-text",
			"filestream",
			"locks",
			"open objects",
			"adr ",
			"in-doubt",
			"tempdb",
			"cursor",
			"language",
			"two digit",
		]) {
			Self::Databases
		} else {
			Self::Advanced
		}
	}
}

#[component]
pub(crate) fn ServerConfig(connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = ssmw_ui_kit::use_confirm();
	let managed_instance = open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.is_some_and(|s| s.info.engine == ssmw_domain::server::Engine::AzureSqlManagedInstance)
	});
	let loaded = RwSignal::new(None::<Result<Configurations, String>>);
	let edits = RwSignal::new(Vec::<(String, String)>::new());
	let filter = RwSignal::new(String::new());
	let topic = RwSignal::new(Topic::Memory);
	let advanced = RwSignal::new(true);
	let message = RwSignal::new(None::<String>);

	let load = move || {
		loaded.set(None);
		edits.set(Vec::new());
		spawn_local(async move {
			let result = match api.call(ServerCall::Configurations { connection }).await {
				Ok(Reply::Configurations(c)) => Ok(c),
				Ok(_) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = loaded.try_set(Some(result));
		});
	};
	load();

	// The pending changes, checked; the first problem otherwise.
	let changes = move || -> Result<Vec<(String, i64)>, String> {
		let Some(Ok(c)) = loaded.get() else {
			return Ok(Vec::new());
		};
		let list: Vec<(String, i64)> = edits.with(|e| {
			e.iter()
				.filter_map(|(name, text)| {
					let option = c.options.iter().find(|o| o.name == *name)?;
					Some(parse(text, option).map(|v| (name.clone(), v)))
				})
				.filter(|r| {
					r.as_ref().map_or(true, |(name, v)| {
						c.options.iter().any(|o| o.name == *name && o.value != *v)
					})
				})
				.collect::<Result<_, _>>()
		})?;
		// RECONFIGURE refuses a minimum memory above the maximum, even with OVERRIDE.
		let value = |name: &str| {
			list
				.iter()
				.find(|(n, _)| n == name)
				.map(|(_, v)| *v)
				.or_else(|| c.options.iter().find(|o| o.name == name).map(|o| o.value))
		};
		if let (Some(min), Some(max)) = (value("min server memory (MB)"), value("max server memory (MB)"))
			&& min > max
		{
			return Err(t!("min server memory can't be above max server memory").to_owned());
		}
		Ok(list)
	};
	let to_window = move |run: bool| {
		let Some(Ok(c)) = loaded.get_untracked() else {
			return;
		};
		match changes() {
			Ok(list) if list.is_empty() => {}
			Ok(list) => {
				let text = configure_script(&c.options, &list, managed_instance);
				let Some(server) =
					open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()))
				else {
					return;
				};
				if run {
					let what = tn!(list.len(), "Change {n} server option?", "Change {n} server options?");
					crate::workspace::confirm_change(confirm, open, connection, &what, t!("Apply"), false, move || {
						docs.open_query_and_run(connection, server, Some("master".into()), text);
						message.set(Some(
							t!("Applying in a query window. Refresh here to see the new values.").into(),
						));
					});
				} else {
					docs.open_query(connection, server, Some("master".into()), Some(text));
				}
			}
			Err(e) => message.set(Some(e)),
		}
	};

	let name = open.with_untracked(|o| o.iter().find(|s| s.connection == connection).map(|s| s.name.clone()));
	// Options with a typed value that differs, whether it is valid or not.
	let touched = Memo::new(move |_| {
		let Some(Ok(c)) = loaded.get() else {
			return Vec::new();
		};
		edits.with(|e| {
			e.iter()
				.filter_map(|(name, text)| {
					let o = c.options.iter().find(|o| o.name == *name)?;
					(text.trim() != o.value.to_string()).then(|| (o.clone(), text.trim().to_owned()))
				})
				.collect::<Vec<_>>()
		})
	});
	let edit = move |name: String, text: Option<String>| {
		edits.update(|e| {
			e.retain(|(n, _)| *n != name);
			if let Some(text) = text {
				e.push((name, text));
			}
		});
	};
	let count = move || loaded.with(|l| l.as_ref().and_then(|l| l.as_ref().ok()).map_or(0, |c| c.options.len()));

	let row = move |o: Configuration, can_alter: bool| {
		let key = StoredValue::new(o.name.clone());
		let current = o.value.to_string();
		let edited = move || edits.with(|e| key.with_value(|k| e.iter().find(|(n, _)| n == k).map(|(_, t)| t.clone())));
		let shown = {
			let current = current.clone();
			move || edited().unwrap_or_else(|| current.clone())
		};
		let changed = Memo::new(move |_| edited().is_some_and(|t| t.trim() != current));
		let invalid = {
			let o = o.clone();
			move || edited().is_some_and(|t| parse(&t, &o).is_err())
		};
		view! {
			<tr class:changed=move || changed.get() class:pending-row=o.pending()>
				<td title=o.description.clone()>
					<strong>{o.name.clone()}</strong>
					<span>{(!o.description.eq_ignore_ascii_case(&o.name)).then(|| o.description.clone())}</span>
				</td>
				<td class="num">{o.value_in_use}</td>
				<td class="num">
					<input
						class="cell-input"
						inputmode="numeric"
						aria-label=t!("Value of {0}", 0 = o.name)
						disabled=!can_alter || o.locked()
						class:invalid=invalid
						prop:value=shown
						on:input=move |ev| edit(key.get_value(), Some(event_target_value(&ev)))
					/>
				</td>
				<td class="num range">{range(&o)}</td>
				<td>
					{match (o.pending(), o.dynamic) {
						(true, _) => t!("Waiting"),
						(_, true) => t!("At once"),
						_ => t!("On restart"),
					}}
				</td>
			</tr>
		}
	};
	let list = move || match loaded.get() {
		None => view! { <p class="empty">{t!("Loading…")}</p> }.into_any(),
		Some(Err(e)) => view! {
			<p class="auth-error" role="alert">
				{e}
			</p>
		}
		.into_any(),
		Some(Ok(c)) => {
			let q = filter.get().trim().to_lowercase();
			let (show_advanced, topic) = (advanced.get(), topic.get());
			let rows: Vec<_> = c
				.options
				.into_iter()
				.filter(|o| {
					if q.is_empty() {
						(show_advanced || !o.advanced) && (topic == Topic::All || Topic::of(&o.name) == topic)
					} else {
						o.name.to_lowercase().contains(&q) || o.description.to_lowercase().contains(&q)
					}
				})
				.map(|o| row(o, c.can_alter))
				.collect();
			if rows.is_empty() {
				let why = if q.is_empty() {
					t!("Only advanced options here.")
				} else {
					t!("No option has that in its name.")
				};
				return view! { <p class="empty">{why}</p> }.into_any();
			}
			view! {
				{(!c.can_alter)
					.then(|| view! { <p class="hint">{t!("Changing options needs the ALTER SETTINGS permission.")}</p> })}
				<table class="details-table config-table" aria-label=t!("Configuration options")>
					<thead>
						<tr>
							<th>{t!("Option")}</th>
							<th class="num">{t!("Running")}</th>
							<th class="num">{t!("Configured")}</th>
							<th class="num">{t!("Range")}</th>
							<th>{t!("Applies")}</th>
						</tr>
					</thead>
					<tbody>{rows}</tbody>
				</table>
			}
			.into_any()
		}
	};
	let script = move || match (loaded.get(), changes()) {
		(Some(Ok(c)), Ok(list)) if !list.is_empty() => Some(configure_script(&c.options, &list, managed_instance)),
		_ => None,
	};
	let can_alter = move || loaded.with(|l| matches!(l, Some(Ok(c)) if c.can_alter));
	let waiting = move || {
		let touched = touched.get();
		if touched.is_empty() {
			return view! {
				<h2>{t!("No changes yet")}</h2>
				<p class="hint">{t!("A value you change waits here, with what will run, until you apply it.")}</p>
			}
			.into_any();
		}
		let plans = touched
			.iter()
			.any(|(o, _)| ssmw_scripting::configure::clears_plans(&o.name));
		let restart: Vec<String> = touched
			.iter()
			.filter(|(o, _)| !o.dynamic)
			.map(|(o, _)| o.name.clone())
			.collect();
		view! {
			<h2>{tn!(touched.len(), "{n} change waiting", "{n} changes waiting")}</h2>
			<ul class="waiting">
				{touched
					.into_iter()
					.map(|(o, to)| {
						let key = o.name.clone();
						view! {
							<li>
								<strong>{o.name.clone()}</strong>
								<span>{o.value} {icon("arrow-right")} <b>{to}</b></span>
								<button
									class="link-button"
									aria-label=t!("Undo the change of {0}", 0 = o.name)
									on:click=move |_| edit(key.clone(), None)
								>
									{t!("Undo")}
								</button>
							</li>
						}
					})
					.collect_view()}
			</ul>
			{move || {
				match (changes(), script()) {
					(Err(e), _) => {
						view! {
							<p class="auth-error" role="alert">
								{e}
							</p>
						}
							.into_any()
					}
					(_, Some(text)) => {
						view! {
							<h3>{t!("What will run")}</h3>
							<pre class="will-run" tabindex="0">
								{text}
							</pre>
						}
							.into_any()
					}
					_ => ().into_any(),
				}
			}}
			{plans
				.then(|| {
					view! {
						<p class="callout warn">
							{icon("triangle-alert")} {t!("Applying clears the plan cache. Expect slower queries for a few minutes.")}
						</p>
					}
				})}
			{(!restart.is_empty())
				.then(|| {
					view! {
						<p class="callout">
							{icon("power-off")} {t!("Needs a restart of SQL Server: {0}.", 0 = restart.join(", "))}
						</p>
					}
				})}
		}
		.into_any()
	};

	view! {
		<div class="settings server-config" role="region" aria-label=t!("Server Configuration")>
			<header class="settings-head">
				<div>
					<h1>{t!("Server settings")}</h1>
					<p class="hint">{name.map(|n| t!("Everyone connected to {n} is affected", n = n))}</p>
				</div>
				<label class="search-field">
					{icon("search")}
					<input
						type="search"
						placeholder=move || t!("Search {0} options", 0 = count())
						aria-label=t!("Filter options")
						prop:value=move || filter.get()
						on:input=move |ev| filter.set(event_target_value(&ev))
					/>
				</label>
				<label class="check">
					<input
						type="checkbox"
						prop:checked=move || advanced.get()
						on:change=move |ev| advanced.set(event_target_checked(&ev))
					/>
					{t!("Show advanced")}
				</label>
				<button
					class="icon-only"
					aria-label=t!("Read the values again")
					title=t!("Read the values again")
					on:click=move |_| load()
				>
					{icon("refresh-cw")}
				</button>
			</header>
			<nav class="settings-nav" aria-label=t!("Topics")>
				{Topic::LIST
					.into_iter()
					.map(|(t, glyph, text)| {
						let changed = move || {
							let n = touched.with(|c| c.iter().filter(|(o, _)| t != Topic::All && Topic::of(&o.name) == t).count());
							(n > 0).then_some(n)
						};
						view! {
							<button
								aria-current=move || (topic.get() == t && filter.with(|f| f.trim().is_empty())).to_string()
								on:click=move |_| {
									filter.set(String::new());
									topic.set(t);
								}
							>
								{icon(glyph)}
								<span class="grow">{tr(text)}</span>
								<span class="count">{changed}</span>
							</button>
						}
					})
					.collect_view()}
			</nav>
			<div class="settings-page">{list}</div>
			<aside class="waiting-panel" aria-label=t!("Changes")>
				<div>{waiting}</div>
				<footer>
					<p class="hint" role="status">
						{move || message.get()}
					</p>
					<button class="primary" disabled=move || script().is_none() || !can_alter() on:click=move |_| to_window(true)>
						{icon("check")}
						{move || match touched.with(Vec::len) {
							0 => t!("Apply changes").to_owned(),
							n => tn!(n, "Apply {n} change", "Apply {n} changes"),
						}}
					</button>
					<button disabled=move || script().is_none() on:click=move |_| to_window(false)>
						{icon("file-code")}
						{t!("Open as script")}
					</button>
				</footer>
			</aside>
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn values_are_checked_against_the_range() {
		let option = Configuration {
			id: 1,
			name: "max degree of parallelism".into(),
			value: 0,
			value_in_use: 0,
			minimum: 0,
			maximum: 32_767,
			description: String::new(),
			dynamic: true,
			advanced: true,
		};
		assert_eq!(parse(" 8 ", &option), Ok(8));
		assert!(parse("-1", &option).is_err());
		assert!(parse("eight", &option).is_err());
	}

	#[test]
	fn options_have_their_topic() {
		for (name, topic) in [
			("max server memory (MB)", Topic::Memory),
			("xp_cmdshell", Topic::Security),
			("Agent XPs", Topic::Agent),
			("backup compression default", Topic::Backup),
			("remote query timeout (s)", Topic::Connections),
			("fill factor (%)", Topic::Databases),
			("scan for startup procs", Topic::Advanced),
		] {
			assert_eq!(Topic::of(name), topic, "{name}");
		}
	}
}
