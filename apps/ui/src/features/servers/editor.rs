//! Add or edit a saved server: a card on the servers page with its address, how to sign in and how to connect. The
//! panel beside it fills the card in from a connection string and tells how the test went.

use leptos::html;
use leptos::portal::Portal;
use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::connection::{
	ApplicationIntent, AuthMethod, ConnectStage, ConnectionOptions, EncryptMode, EnvironmentKind, EnvironmentTag,
	LoginProfile, Offers, Rgb, ServerGroup, ServerRegistration,
};
use ssmw_domain::server::ServerInfo;
use ssmw_domain::{GroupId, Id, LoginProfileId, Name, RegistrationId, Secret, ServerAddress, connection_string};
use ssmw_protocol::{CatalogCall, Reply};
use ssmw_ui_kit::{icon, takes_focus};

use super::entra::{self, AskEntra, EntraAsk};
use super::sign_in;
use crate::connection::{offers, use_link};
use crate::workspace::{environment_badge, environment_class};

/// What the editor needs from the page it is on.
#[derive(Clone, Copy)]
pub(crate) struct EditorPlace {
	/// Where the panel goes.
	pub(crate) panel: NodeRef<html::Aside>,
	/// Closed: nothing, or the saved server and whether to connect to it.
	pub(crate) on_done: Callback<Option<(ServerRegistration, bool)>>,
}

/// Editable login row.
#[derive(Debug, Clone, PartialEq)]
struct LoginDraft {
	id: LoginProfileId,
	label: String,
	method: String,
	user: String,
	directory: String,
	/// A sign-in this form has no fields for (saved by an import): kept as it is while `method` is `other`.
	kept: Option<AuthMethod>,
	password: String,
	remember: bool,
	has_secret: bool,
	database: String,
}

impl LoginDraft {
	fn from_profile(l: &LoginProfile, offers: Offers) -> Self {
		let (method, user, directory) = sign_in::method_of(&l.auth, offers);
		Self {
			id: l.id,
			label: l.label.to_string(),
			method: method.into(),
			user,
			directory,
			kept: (method == sign_in::OTHER).then(|| l.auth.clone()),
			password: String::new(),
			remember: l.remember_secret,
			has_secret: l.has_secret,
			database: l.default_database.clone().unwrap_or_default(),
		}
	}

	fn blank(offers: Offers) -> Self {
		Self {
			id: LoginProfileId(Id::from_u128(0)),
			label: String::new(),
			method: sign_in::usual(offers).into(),
			user: String::new(),
			directory: String::new(),
			kept: None,
			password: String::new(),
			remember: true,
			has_secret: false,
			database: String::new(),
		}
	}

	fn to_profile(&self) -> Result<LoginProfile, String> {
		let auth = match self.method.as_str() {
			sign_in::OTHER => self.kept.clone().ok_or(t!("choose how to sign in"))?,
			method => sign_in::auth_of(method, &self.user, &self.directory),
		};
		if let Some(missing) = sign_in::missing(&self.method, &self.user, &self.directory) {
			return Err(missing.into());
		}
		let label = if self.label.trim().is_empty() {
			auth.display_user()
		} else {
			self.label.clone()
		};
		Ok(LoginProfile {
			id: self.id,
			label: Name::new(&label).map_err(|e| t!("login label: {e}", e = e))?,
			remember_secret: self.remember && auth.can_remember_secret(),
			auth,
			has_secret: self.has_secret,
			default_database: Some(self.database.trim().to_owned()).filter(|d| !d.is_empty()),
		})
	}
}

fn env_kind(text: &str) -> EnvironmentKind {
	match text {
		"production" => EnvironmentKind::Production,
		"staging" => EnvironmentKind::Staging,
		"test" => EnvironmentKind::Test,
		"development" => EnvironmentKind::Development,
		_ => EnvironmentKind::Unspecified,
	}
}

fn env_text(kind: EnvironmentKind) -> &'static str {
	match kind {
		EnvironmentKind::Production => "production",
		EnvironmentKind::Staging => "staging",
		EnvironmentKind::Test => "test",
		EnvironmentKind::Development => "development",
		EnvironmentKind::Unspecified => "",
	}
}

const fn encrypt_text(mode: EncryptMode) -> &'static str {
	match mode {
		EncryptMode::Optional => "optional",
		EncryptMode::Mandatory => "mandatory",
		EncryptMode::Strict => "strict",
	}
}

/// What a connection string looks like.
const SAMPLE: &str = "Server=10.0.0.8,1433; Database=Sales; User Id=app; Password=…";

#[component]
pub(crate) fn ServerEditor(
	existing: Option<ServerRegistration>,
	groups: Vec<ServerGroup>,
	place: EditorPlace,
) -> impl IntoView {
	let link = use_link();
	let offers = offers();
	let base_id = existing.as_ref().map_or(RegistrationId(Id::from_u128(0)), |b| b.id);
	let o = existing.as_ref().map(|s| s.options.clone()).unwrap_or_default();
	let name = RwSignal::new(existing.as_ref().map(|s| s.name.to_string()).unwrap_or_default());
	let host = RwSignal::new(existing.as_ref().map(|s| s.address.host_field()).unwrap_or_default());
	let port = RwSignal::new(
		existing
			.as_ref()
			.and_then(|s| s.address.port())
			.map(|p| p.to_string())
			.unwrap_or_default(),
	);
	let instance = RwSignal::new(
		existing
			.as_ref()
			.and_then(|s| s.address.instance())
			.map(str::to_owned)
			.unwrap_or_default(),
	);
	let use_color = RwSignal::new(existing.as_ref().is_some_and(|s| s.environment.color.is_some()));
	let env = RwSignal::new(env_text(existing.as_ref().map(|s| s.environment.kind).unwrap_or_default()).to_owned());
	let color = RwSignal::new(
		existing
			.as_ref()
			.and_then(|s| s.environment.color)
			.map(Rgb::to_hex)
			.unwrap_or_default(),
	);
	let group = RwSignal::new(
		existing
			.as_ref()
			.and_then(|s| s.group)
			.map(|g| g.to_string())
			.unwrap_or_default(),
	);
	let favorite = RwSignal::new(existing.as_ref().is_some_and(|s| s.favorite));
	let notes = RwSignal::new(existing.as_ref().map(|s| s.notes.clone()).unwrap_or_default());
	let encrypt = RwSignal::new(encrypt_text(o.encrypt).to_owned());
	let groups = StoredValue::new(groups);
	let trust = RwSignal::new(o.trust_server_certificate);
	let cert_name = RwSignal::new(o.host_name_in_certificate.clone().unwrap_or_default());
	let timeout = RwSignal::new(o.connect_timeout_secs.to_string());
	let app_name = RwSignal::new(o.application_name.clone());
	let read_only = RwSignal::new(matches!(o.application_intent, ApplicationIntent::ReadOnly));
	let msf = RwSignal::new(o.multi_subnet_failover);
	let logins = RwSignal::new(existing.as_ref().map_or_else(
		|| vec![LoginDraft::blank(offers)],
		|s| s.logins.iter().map(|l| LoginDraft::from_profile(l, offers)).collect(),
	));
	let default_login = RwSignal::new(
		existing
			.as_ref()
			.and_then(|s| s.default_login.and_then(|d| s.logins.iter().position(|l| l.id == d)))
			.unwrap_or(0),
	);
	let error = RwSignal::new(None::<String>);
	let test_run = RwSignal::new(Test::None);
	let busy = Signal::derive(move || test_run.with(|t| *t == Test::Running));
	let saving = RwSignal::new(false);
	// Open when a server has something in there that is worth seeing.
	let more = RwSignal::new(
		existing
			.as_ref()
			.is_some_and(|s| s.logins.len() > 1 || s.address.instance().is_some()),
	);

	let build = move || -> Result<(ServerRegistration, Vec<(u32, Secret)>), String> {
		let port_text = port.get_untracked();
		let port = if port_text.trim().is_empty() {
			None
		} else {
			Some(
				port_text
					.trim()
					.parse::<u16>()
					.map_err(|_| "port must be a number between 1 and 65535")?,
			)
		};
		let instance = instance.get_untracked();
		let host_text = host.get_untracked();
		// A port or instance typed into the host field (`db:1433`, `db,1433`, `db\SQLEXPRESS`) still works.
		let address = if port.is_none() && instance.trim().is_empty() {
			ServerAddress::parse(&host_text)
		} else {
			ServerAddress::from_parts(&host_text, port, Some(instance.as_str()))
		}
		.map_err(|e| t!("server: {e}", e = e))?;
		let name_text = name.get_untracked();
		let name = Name::new(if name_text.trim().is_empty() {
			address.host()
		} else {
			&name_text
		})
		.map_err(|e| e.to_string())?;
		let color = color.get_untracked();
		let color = if !use_color.get_untracked() || color.trim().is_empty() {
			None
		} else {
			Some(Rgb::parse_hex(color.trim()).ok_or(t!("color must look like #c62828"))?)
		};
		let options = ConnectionOptions {
			encrypt: match encrypt.get_untracked().as_str() {
				"optional" => EncryptMode::Optional,
				"strict" => EncryptMode::Strict,
				_ => EncryptMode::Mandatory,
			},
			trust_server_certificate: trust.get_untracked(),
			host_name_in_certificate: Some(cert_name.get_untracked().trim().to_owned()).filter(|s| !s.is_empty()),
			connect_timeout_secs: timeout
				.get_untracked()
				.trim()
				.parse()
				.map_err(|_| t!("timeout must be a number of seconds"))?,
			application_name: app_name.get_untracked(),
			application_intent: if read_only.get_untracked() {
				ApplicationIntent::ReadOnly
			} else {
				ApplicationIntent::ReadWrite
			},
			multi_subnet_failover: msf.get_untracked(),
			..ConnectionOptions::default()
		};
		let drafts = logins.get_untracked();
		let profiles = drafts
			.iter()
			.map(LoginDraft::to_profile)
			.collect::<Result<Vec<_>, _>>()?;
		let secrets = drafts
			.iter()
			.enumerate()
			.filter(|(_, d)| !d.password.is_empty() && sign_in::has_secret(&d.method))
			.map(|(i, d)| (u32::try_from(i).unwrap_or_default(), Secret(d.password.clone())))
			.collect();
		let default = profiles.get(default_login.get_untracked()).map(|l| l.id);
		let group = group.get_untracked().parse::<GroupId>().ok();
		Ok((
			ServerRegistration {
				id: base_id,
				name,
				address,
				group,
				environment: EnvironmentTag {
					kind: env_kind(&env.get_untracked()),
					color,
				},
				favorite: favorite.get_untracked(),
				options,
				logins: profiles,
				default_login: default,
				notes: notes.get_untracked(),
			},
			secrets,
		))
	};

	let save = move |connect: bool| {
		let (server, secrets) = match build() {
			Ok(v) => v,
			Err(e) => return error.set(Some(e)),
		};
		error.set(None);
		saving.set(true);
		spawn_local(async move {
			match link.call(CatalogCall::SaveServer { server, secrets }).await {
				Ok(Reply::ServerSaved(saved)) => place.on_done.run(Some((saved, connect))),
				Ok(_) => {}
				Err(e) => {
					let _ = error.try_set(Some(e.message));
				}
			}
			let _ = saving.try_set(false);
		});
	};
	let ask_entra = use_context::<AskEntra>();
	let again = StoredValue::new(None::<Callback<()>>);
	let test = move || {
		let (server, secrets) = match build() {
			Ok(v) => v,
			Err(e) => return error.set(Some(e)),
		};
		let index = default_login.get_untracked().min(server.logins.len().saturating_sub(1));
		let Some(login) = server.logins.get(index).cloned() else {
			return error.set(Some(t!("add a login first").into()));
		};
		let secret = secrets.into_iter().find(|(i, _)| *i as usize == index).map(|(_, s)| s);
		error.set(None);
		test_run.set(Test::Running);
		spawn_local(async move {
			let (address, auth) = (server.address.clone(), login.auth.clone());
			let call = CatalogCall::TestConnection {
				address: server.address,
				options: server.options,
				login,
				secret,
			};
			let found = match link.call(call).await {
				Err(e) if entra::needed(&e.message) => {
					if let Some(AskEntra(ask)) = ask_entra {
						let then = Callback::new(move |()| {
							if let Some(test) = again.try_get_value().flatten() {
								test.run(());
							}
						});
						ask.run(EntraAsk { address, auth, then });
					}
					Test::None
				}
				Ok(Reply::Tested(info)) => Test::Worked(Box::new(info)),
				Ok(Reply::TestFailed { stage, message }) => Test::Failed(stage, message),
				Ok(_) => Test::None,
				Err(e) => Test::Failed(ConnectStage::Reach, e.message),
			};
			let _ = test_run.try_set(found);
		});
	};
	again.set_value(Some(Callback::new(move |()| test())));
	// A pasted connection string fills in what it says.
	let fill_in = move |text: String| {
		let parsed = connection_string::interpret(&text);
		let Some(address) = parsed.server.as_deref().and_then(|s| ServerAddress::parse(s).ok()) else {
			return Some(t!("No server in it yet: it needs Server=… or Data Source=…"));
		};
		host.set(address.host_field());
		port.set(address.port().map(|p| p.to_string()).unwrap_or_default());
		instance.set(address.instance().map(str::to_owned).unwrap_or_default());
		let o = parsed.options;
		encrypt.set(encrypt_text(o.encrypt).to_owned());
		trust.set(o.trust_server_certificate);
		cert_name.set(o.host_name_in_certificate.unwrap_or_default());
		timeout.set(o.connect_timeout_secs.to_string());
		app_name.set(o.application_name);
		read_only.set(matches!(o.application_intent, ApplicationIntent::ReadOnly));
		msf.set(o.multi_subnet_failover);
		let (method, user, directory) = sign_in::method_of(&parsed.auth, offers);
		test_run.set(Test::None);
		// Its secret belongs to another kind of sign-in: never sent as a SQL Server password.
		if method == sign_in::OTHER {
			return Some(t!(
				"SSMW can't sign in the way this one says yet: choose a login below."
			));
		}
		logins.update(|l| {
			if let Some(d) = l.get_mut(default_login.get_untracked()) {
				d.method = method.into();
				d.user = user;
				d.directory = directory;
				d.password = parsed.password.map(Secret::into_inner).unwrap_or_default();
				d.database = parsed.database.unwrap_or_default();
			}
		});
		None
	};

	// A duplicate arrives filled in but without an id: it is a new server.
	let is_new = base_id == RegistrationId(Id::from_u128(0));
	let title = if is_new { t!("New server") } else { t!("Edit server") };
	let tag = move || EnvironmentTag {
		kind: env_kind(&env.get()),
		color: None,
	};
	let shown_name = move || {
		[name.get(), host.get()]
			.into_iter()
			.find(|t| !t.trim().is_empty())
			.unwrap_or_else(|| title.to_owned())
	};
	let shown_address = move || {
		let host = host.get();
		if host.trim().is_empty() {
			return t!("Not added yet").to_owned();
		}
		match (instance.get(), port.get()) {
			(i, _) if !i.trim().is_empty() => format!("{host}\\{i}"),
			(_, p) if !p.trim().is_empty() => format!("{host},{p}"),
			_ => host,
		}
	};
	let current = move || {
		logins
			.with(|l| l.get(default_login.get()).cloned())
			.unwrap_or_else(|| LoginDraft::blank(offers))
	};
	let shown_login = move || match current() {
		d if d.method == sign_in::ENTRA_TOKEN => t!("Entra token").to_owned(),
		d if d.method == sign_in::OWN_USER => t!("Windows account").to_owned(),
		d if d.user.trim().is_empty() && d.method.starts_with("entra") => t!("Microsoft Entra").to_owned(),
		d if d.user.trim().is_empty() => t!("Login").to_owned(),
		d => d.user,
	};
	let others = move || {
		let default = default_login.get();
		(0..logins.with(Vec::len))
			.filter(|i| *i != default)
			.collect::<Vec<usize>>()
	};
	let panel = Panel {
		test: test_run,
		trust,
		login: Signal::derive(shown_login),
		address: Signal::derive(shown_address),
		encrypt,
		fill_in: Callback::new(fill_in),
		again: Callback::new(move |()| test()),
	};
	// Closing without saving asks first when something was typed.
	let touched = StoredValue::new(false);
	let confirm = ssmw_ui_kit::use_confirm();
	let leave = move || {
		if touched.get_value() {
			let question = ssmw_ui_kit::Question::new(t!("Leave without saving? What you typed here is lost."), t!("Leave"));
			confirm.ask(question, move || place.on_done.run(None));
		} else {
			place.on_done.run(None);
		}
	};
	view! {
		<form
			on:input=move |_| touched.set_value(true)
			class=move || format!("server-editor {}", environment_class(tag()))
			aria-label=title
			on:submit=move |ev| {
				ev.prevent_default();
				save(false);
			}
			on:keydown=move |ev| {
				if ev.key() == "Escape" {
					ev.stop_propagation();
					leave();
				}
			}
		>
			<header class="server-editor-head">
				<div class="server-id">
					<div>
						<strong class="server-name">{shown_name}</strong>
						{move || {
							let badge = environment_badge(tag());
							(!badge.is_empty()).then(|| view! { <span class="env-badge">{badge}</span> })
						}}
					</div>
					<span class="mono">{shown_address}</span>
					{(!is_new).then(|| view! { <span class="hint">{t!("Changes apply the next time you connect")}</span> })}
				</div>
				<div class="server-about">
					<strong>
						{move || match test_run.get() {
							Test::Worked(info) => info.product_name(),
							_ => t!("Version").to_owned(),
						}}
					</strong>
					<span>{icon("user")} {shown_login}</span>
				</div>
				<div class="server-state">
					{move || {
						let (class, text) = match test_run.get() {
							Test::None => ("reach unknown", t!("Not tested")),
							Test::Running => ("reach unknown", t!("Testing…")),
							Test::Worked(_) => ("reach up", t!("Online")),
							Test::Failed(..) => ("reach down", t!("Not connected")),
						};
						view! {
							<strong>
								<i class=class />
								{text}
							</strong>
						}
					}}
				</div>
				<button
					type="button"
					class="icon-only"
					title=t!("Close (Esc)")
					aria-label=t!("Close {title}", title = title)
					on:click=move |_| leave()
				>
					{icon("x")}
				</button>
			</header>

			<div class="server-fields">
				<label class="wide-6">
					{t!("Server address")}
					<input
						class="mono"
						placeholder=t!("Host name or IP address")
						required
						use:takes_focus
						spellcheck="false"
						autocomplete="off"
						bind:value=host
					/>
				</label>
				<label class="wide-2">
					{t!("Port")}
					<input
						class="mono"
						inputmode="numeric"
						placeholder="1433"
						disabled=move || !instance.get().trim().is_empty()
						bind:value=port
					/>
				</label>
				<label class="wide-4">
					{t!("Name in your list")} <input placeholder=t!("Same as the address") bind:value=name />
				</label>
				{move || login_fields(default_login.get(), logins)}
				<fieldset class="wide-6 segments" aria-label=t!("Environment")>
					<legend>{t!("Environment")}</legend>
					{[
						("production", t!("Production")),
						("staging", t!("Staging")),
						("test", t!("Test")),
						("development", t!("Development")),
						("", t!("None")),
					]
						.into_iter()
						.map(|(value, label)| {
							view! {
								<label class=format!("segment env-{}", if value.is_empty() { "none" } else { value })>
									<input
										type="radio"
										class="visually-hidden"
										name="environment"
										prop:checked=move || env.get() == value
										on:change=move |_| env.set(value.to_owned())
									/>
									<span>{label}</span>
								</label>
							}
						})
						.collect_view()}
				</fieldset>
				<label class="wide-2">
					{t!("Encrypt")}
					<select prop:value=move || encrypt.get() on:change=move |ev| encrypt.set(event_target_value(&ev))>
						<option value="mandatory">{t!("Mandatory")}</option>
						<option value="strict">{t!("Strict (TDS 8.0)")}</option>
						<option value="optional">{t!("Optional")}</option>
					</select>
				</label>
				{move || database_field(default_login.get(), logins)}
				<div class="wide-12 server-checks">
					{move || remember_check(default_login.get(), logins)} <label class="check">
						<input type="checkbox" bind:checked=trust />
						{t!("Trust server certificate")}
					</label> <label class="check">
						<input type="checkbox" bind:checked=favorite />
						{t!("Favorite")}
					</label> <span class="grow" />
					<button
						type="button"
						class="link-button"
						aria-expanded=move || more.get().to_string()
						on:click=move |_| more.update(|m| *m = !*m)
					>
						{move || if more.get() { t!("Fewer options") } else { t!("More options") }}
					</button>
				</div>
			</div>

			<Show when=move || more.get()>
				<div class="server-fields more">
					<label class="wide-4">
						{t!("Folder")}
						<select prop:value=move || group.get() on:change=move |ev| group.set(event_target_value(&ev))>
							<option value="">{t!("No folder")}</option>
							{groups
								.with_value(|g| {
									g.iter()
										.map(|g| {
											let id = g.id.to_string();
											view! {
												<option value=id.clone() selected=group.get_untracked() == id>
													{g.name.to_string()}
												</option>
											}
										})
										.collect_view()
								})}
						</select>
					</label>
					<label class="wide-4">{t!("Instance")} <input placeholder=t!("e.g. SQLEXPRESS") bind:value=instance /></label>
					<label class="wide-4">
						{t!("Host name in certificate")} <input placeholder=t!("Same as the address") bind:value=cert_name />
					</label>
					<label class="wide-4">{t!("Application name")} <input bind:value=app_name /></label>
					<label class="wide-2">{t!("Timeout, seconds")} <input inputmode="numeric" bind:value=timeout /></label>
					<div class="wide-6 server-checks">
						<label class="check">
							<input type="checkbox" bind:checked=read_only />
							{t!("Read-only intent")}
						</label>
						<label class="check">
							<input type="checkbox" bind:checked=msf />
							{t!("Multi-subnet failover")}
						</label>
						<label class="check">
							<input type="checkbox" bind:checked=use_color />
							{t!("Own color")}
						</label>
						<Show when=move || use_color.get()>
							<input
								type="color"
								aria-label=t!("Own color")
								prop:value=move || Some(color.get()).filter(|c| !c.is_empty()).unwrap_or_else(|| "#c62828".to_owned())
								on:input=move |ev| color.set(event_target_value(&ev))
							/>
						</Show>
					</div>
					<label class="wide-12">{t!("Notes")} <textarea rows="2" bind:value=notes /></label>
					<div class="wide-12 other-logins">
						<h3>{t!("Other logins")}</h3>
						<p class="hint">
							{t!("Saved for the same server, to connect as someone else. The one above is the default.")}
						</p>
						<For each=others key=|i| *i let:i>
							<LoginRow index=i logins=logins default_login=default_login />
						</For>
						<button type="button" on:click=move |_| logins.update(|l| l.push(LoginDraft::blank(offers)))>
							{icon("user-plus")}
							{t!("Add another login")}
						</button>
					</div>
				</div>
			</Show>

			<footer class="server-editor-foot">
				<button type="button" disabled=move || busy.get() on:click=move |_| test()>
					{icon("plug-zap")}
					{move || if busy.get() { t!("Testing…") } else { t!("Test connection") }}
				</button>
				<div class="grow">
					{move || {
						error
							.get()
							.map(|e| {
								view! {
									<p class="auth-error" role="alert">
										{e}
									</p>
								}
							})
					}}
				</div>
				<button type="button" on:click=move |_| leave()>
					{t!("Cancel")}
				</button>
				<button type="submit" class="plain" disabled=move || saving.get()>
					{if is_new { t!("Add server") } else { t!("Save") }}
				</button>
				<button type="button" class="primary" disabled=move || saving.get() on:click=move |_| save(true)>
					{icon("plug")}
					{if is_new { t!("Add and connect") } else { t!("Save and connect") }}
				</button>
			</footer>
		</form>
		{move || place.panel.get().map(|el| view! { <Portal mount=el>{panel.view()}</Portal> })}
	}
}

/// How testing the connection went.
#[derive(Debug, Clone, PartialEq)]
enum Test {
	None,
	Running,
	Worked(Box<ServerInfo>),
	Failed(ConnectStage, String),
}

/// The panel beside the card.
#[derive(Clone, Copy)]
struct Panel {
	test: RwSignal<Test>,
	trust: RwSignal<bool>,
	login: Signal<String>,
	address: Signal<String>,
	encrypt: RwSignal<String>,
	/// Takes a connection string and says what is wrong with it.
	fill_in: Callback<String, Option<&'static str>>,
	again: Callback<()>,
}

impl Panel {
	fn view(self) -> impl IntoView {
		move || match self.test.get() {
			Test::None => self.filler().into_any(),
			Test::Running => view! {
				<h2>{t!("Testing")}</h2>
				<ol class="steps" role="status">
					{step("loader-circle", "busy", t!("Connecting"), self.address.get())}
				</ol>
			}
			.into_any(),
			Test::Worked(info) => self.worked(&info).into_any(),
			Test::Failed(at, message) => self.failed(at, message).into_any(),
		}
	}

	fn filler(self) -> impl IntoView {
		let odd = RwSignal::new(None::<&'static str>);
		view! {
			<h2>{t!("Fill it in for me")}</h2>
			<label>
				{t!("Paste a connection string")}
				<textarea
					class="mono"
					rows="4"
					spellcheck="false"
					autocomplete="off"
					placeholder=SAMPLE
					on:input=move |ev| {
						let text = event_target_value(&ev);
						odd.set(if text.trim().is_empty() { None } else { self.fill_in.run(text) });
					}
				/>
			</label>
			{move || odd.get().map(|text| view! { <p class="warning">{text}</p> })}
			<p class="panel-tip">
				{icon("file-input")}
				<span>{t!("Coming from SSMS? Import a .regsrvr file, above the list, to add all your servers at once.")}</span>
			</p>
		}
	}

	fn worked(self, info: &ServerInfo) -> impl IntoView {
		let encrypted = match (self.encrypt.get().as_str(), self.trust.get()) {
			("optional", _) => t!("Only signing in, unless the server asks for more"),
			(_, true) => t!("Certificate trusted by you, not checked"),
			_ => t!("Certificate checked"),
		};
		view! {
			<h2>{t!("Connection works")}</h2>
			<ol class="steps" role="status">
				{step("circle-check", "ok", t!("Server found"), self.address.get())}
				{step("circle-check", "ok", t!("Connection encrypted"), encrypted.to_owned())}
				{step("circle-check", "ok", t!("Signed in"), info.login.clone())}
				{step(
					"circle-check",
					"ok",
					t!("Version read"),
					format!("{} {} ({})", info.product_name(), info.product_level, info.edition),
				)}
			</ol>
		}
	}

	fn failed(self, at: ConnectStage, message: String) -> impl IntoView {
		// Encrypting and trusting are one line.
		let shown = if at == ConnectStage::Certificate {
			ConnectStage::Encrypt
		} else {
			at
		};
		let row = |stage: ConnectStage, done: &'static str, not: &'static str, about: String| match stage.cmp(&shown) {
			std::cmp::Ordering::Less => step("circle-check", "ok", done, about),
			std::cmp::Ordering::Equal => step("circle-x", "bad", not, message.clone()),
			std::cmp::Ordering::Greater => step("circle-dashed", "wait", done, t!("Not tried").to_owned()),
		};
		let can_trust = at == ConnectStage::Certificate && !self.trust.get();
		view! {
			<h2>{t!("Could not connect")}</h2>
			<ol class="steps" role="alert">
				{row(ConnectStage::Reach, t!("Server found"), t!("Server not found"), self.address.get())}
				{row(
					ConnectStage::Encrypt,
					t!("Connection encrypted"),
					if at == ConnectStage::Certificate {
						t!("Certificate not trusted")
					} else {
						t!("Could not encrypt the connection")
					},
					String::new(),
				)}
				{row(ConnectStage::SignIn, t!("Sign in"), t!("Could not sign in"), self.login.get())}
			</ol>
			{can_trust
				.then(|| {
					view! {
						<p>{t!("This is normal for a new SQL Server: it makes its own certificate when it is installed.")}</p>
						<button
							type="button"
							class="primary open-button"
							on:click=move |_| {
								self.trust.set(true);
								self.again.run(());
							}
						>
							{icon("shield-check")}
							{t!("Trust it and test again")}
						</button>
						<p class="muted">{t!("Only do this if you know the server is yours.")}</p>
					}
				})}
		}
	}
}

fn step(glyph: &'static str, class: &'static str, title: &'static str, about: String) -> AnyView {
	view! {
		<li class=class>
			{icon(glyph)} <div>
				<strong>{title}</strong>
				<p>{about}</p>
			</div>
		</li>
	}
	.into_any()
}

/// Reads one field of a login.
fn field(
	logins: RwSignal<Vec<LoginDraft>>,
	index: usize,
	get: fn(&LoginDraft) -> &String,
) -> impl Fn() -> String + Copy + Send + Sync + 'static {
	move || logins.with(|l| l.get(index).map(|d| get(d).clone()).unwrap_or_default())
}

/// Writes one field of a login.
fn set(
	logins: RwSignal<Vec<LoginDraft>>,
	index: usize,
	put: fn(&mut LoginDraft, String),
) -> impl Fn(leptos::ev::Event) + Copy + 'static {
	move |ev| {
		let value = event_target_value(&ev);
		logins.update(|l| {
			if let Some(d) = l.get_mut(index) {
				put(d, value);
			}
		});
	}
}

/// How a login signs in, as whom and with what.
fn login_fields(index: usize, logins: RwSignal<Vec<LoginDraft>>) -> impl IntoView {
	let offers = offers();
	let method = field(logins, index, |d| &d.method);
	let has_secret = move || logins.with(|l| l.get(index).is_some_and(|d| d.has_secret));
	let visible = RwSignal::new(false);
	view! {
		<label class="wide-4">
			{t!("Sign in with")}
			<select
				prop:value=method
				on:change=set(
					logins,
					index,
					|d, v| {
						d.method = v;
						d.password.clear();
					},
				)
			>
				{sign_in::options(offers)}
				<Show when=move || method() == sign_in::OTHER>
					<option value=sign_in::OTHER>{t!("As saved (not available here)")}</option>
				</Show>
			</select>
		</label>
		<label class="wide-4">
			{move || sign_in::name_label(&method())}
			<input
				placeholder=move || sign_in::name_hint(&method())
				autocomplete="off"
				spellcheck="false"
				disabled=move || !sign_in::has_name(&method())
				prop:value=field(logins, index, |d| &d.user)
				on:input=set(logins, index, |d, v| d.user = v)
			/>
		</label>
		<label class="wide-4" hidden=move || !sign_in::has_directory(&method())>
			{t!("Directory (tenant)")}
			<input
				placeholder=move || sign_in::directory_hint(&method())
				autocomplete="off"
				spellcheck="false"
				prop:value=field(logins, index, |d| &d.directory)
				on:input=set(logins, index, |d, v| d.directory = v)
			/>
		</label>
		<div class="wide-4 secret-field" hidden=move || method() == sign_in::ENTRA_USER>
			<label>
				{move || sign_in::secret_label(&method())}
				<input
					type=move || if visible.get() { "text" } else { "password" }
					autocomplete="new-password"
					disabled=move || !sign_in::has_secret(&method())
					placeholder=move || if has_secret() { t!("Saved. Type to replace it") } else { "" }
					prop:value=field(logins, index, |d| &d.password)
					on:input=set(logins, index, |d, v| d.password = v)
				/>
			</label>
			<button
				type="button"
				class="icon-only"
				title=t!("Show what is typed")
				aria-label=t!("Show what is typed")
				aria-pressed=move || visible.get().to_string()
				on:click=move |_| visible.update(|v| *v = !*v)
			>
				{icon("eye")}
			</button>
		</div>
	}
}

fn database_field(index: usize, logins: RwSignal<Vec<LoginDraft>>) -> impl IntoView {
	view! {
		<label class="wide-4">
			{t!("Open database")}
			<input
				placeholder=t!("Let the server choose")
				prop:value=field(logins, index, |d| &d.database)
				on:input=set(logins, index, |d, v| d.database = v)
			/>
		</label>
	}
}

fn remember_check(index: usize, logins: RwSignal<Vec<LoginDraft>>) -> impl IntoView {
	let label = move || logins.with(|l| l.get(index).and_then(|d| sign_in::remember_label(&d.method)));
	view! {
		<label class="check" title=t!("Kept encrypted on the SSMW server") hidden=move || label().is_none()>
			<input
				type="checkbox"
				prop:checked=move || logins.with(|l| l.get(index).is_some_and(|d| d.remember))
				on:change=move |ev| {
					let on = event_target_checked(&ev);
					logins
						.update(|l| {
							if let Some(d) = l.get_mut(index) {
								d.remember = on;
							}
						});
				}
			/>
			{label}
		</label>
	}
}

/// A login beside the default one.
#[component]
fn LoginRow(index: usize, logins: RwSignal<Vec<LoginDraft>>, default_login: RwSignal<usize>) -> impl IntoView {
	view! {
		<fieldset class="login-row server-fields" aria-label=t!("Login")>
			{login_fields(index, logins)}
			{database_field(index, logins)}
			<label class="wide-4">
				{t!("Label")}
				<input
					placeholder=t!("Same as the login")
					prop:value=field(logins, index, |d| &d.label)
					on:input=set(logins, index, |d, v| d.label = v)
				/>
			</label>
			<div class="wide-4 login-actions">
				<button type="button" on:click=move |_| default_login.set(index)>
					{t!("Make default")}
				</button>
				<button
					type="button"
					class="icon-only"
					title=t!("Remove this login")
					aria-label=t!("Remove login")
					on:click=move |_| {
						let default = default_login.get_untracked();
						logins
							.update(|l| {
								if index < l.len() {
									l.remove(index);
								}
							});
						if index < default {
							default_login.set(default - 1);
						}
					}
				>
					{icon("trash-2")}
				</button>
			</div>
			<div class="wide-12">{remember_check(index, logins)}</div>
		</fieldset>
	}
}
