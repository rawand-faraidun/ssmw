//! Settings · Limits: what SSMW allows and records on this computer. The app keeps them and reads them at its start.

use js_sys::{Array, Object, Reflect};
use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_ui_kit::icon;
use wasm_bindgen::{JsCast as _, JsValue};

use super::page::row;
use crate::platform;

fn part(of: &JsValue, name: &str) -> JsValue {
	Reflect::get(of, &name.into()).unwrap_or(JsValue::UNDEFINED)
}

fn words(of: &JsValue, name: &str) -> String {
	part(of, name).as_string().unwrap_or_default()
}

/// What the page shows and changes: the app's object as it is, one field at a time.
#[derive(Clone, Copy)]
struct Limits {
	options: RwSignal<JsValue, LocalStorage>,
	restart: RwSignal<bool>,
	wrong: RwSignal<String>,
}

impl Limits {
	fn text(self, name: &'static str) -> String {
		self.options.with(|o| words(o, name))
	}

	fn number(self, name: &'static str) -> String {
		self
			.options
			.with(|o| part(o, name).as_f64().unwrap_or_default().to_string())
	}

	fn on(self, name: &'static str) -> bool {
		self.options.with(|o| part(o, name).is_truthy())
	}

	/// A refused value goes back to what it was.
	fn set(self, name: &'static str, value: JsValue) {
		let old = self.options.get_untracked();
		let new = Object::assign(&Object::new(), old.unchecked_ref());
		let _ = Reflect::set(&new, &name.into(), &value);
		let new = JsValue::from(new);
		self.options.set(new.clone());
		spawn_local(async move {
			match platform::set_options(&new).await {
				Ok(restart) => {
					self.restart.set(restart);
					self.wrong.set(String::new());
				}
				Err(why) => {
					self.options.set(old);
					self.wrong.set(why);
				}
			}
		});
	}

	fn folders(self) -> Array {
		self.options.with(|o| Array::from(&part(o, "shares")))
	}
}

#[component]
pub(crate) fn LimitsPage() -> impl IntoView {
	let limits = Limits {
		options: RwSignal::new_local(JsValue::UNDEFINED),
		restart: RwSignal::new(false),
		wrong: RwSignal::new(String::new()),
	};
	let data_folder = RwSignal::new(String::new());
	spawn_local(async move {
		match platform::options().await {
			Ok(shown) => {
				data_folder.set(words(&shown, "dataFolder"));
				limits.restart.set(part(&shown, "restart").is_truthy());
				limits.options.set(part(&shown, "options"));
			}
			Err(why) => limits.wrong.set(why),
		}
	});
	let known = Memo::new(move |_| limits.options.with(|o| !o.is_undefined()));
	view! {
		<div role="status">
			{move || {
				let why = limits.wrong.get();
				(!why.is_empty()).then(|| view! { <p class="warning">{why}</p> })
			}}
			{move || {
				limits
					.restart
					.get()
					.then(|| {
						view! {
							<p class="warning">
								{t!("Changes here take effect when SSMW starts again.")} " "
								<button on:click=|_| platform::restart()>{icon("refresh-cw")} {t!("Start again now")}</button>
							</p>
						}
					})
			}}
		</div>
		{move || known.get().then(|| fields(limits))}
		{row(t!("Data folder"), t!("SSMW's own data and its log"), view! { <code dir="ltr">{data_folder}</code> })}
	}
}

fn fields(limits: Limits) -> impl IntoView {
	let switch = move |name: &'static str, label: &'static str| {
		view! {
			<label class="inline">
				<input
					type="checkbox"
					role="switch"
					class="switch"
					prop:checked=move || limits.on(name)
					on:change=move |ev| limits.set(name, event_target_checked(&ev).into())
				/>
				{label}
			</label>
		}
	};
	let number = move |name: &'static str, label: &'static str, least: u32, most: u32| {
		view! {
			<input
				type="number"
				aria-label=label
				min=least
				max=most
				prop:value=move || limits.number(name)
				on:change=move |ev| {
					match event_target_value(&ev).parse::<u32>() {
						Ok(value) => limits.set(name, value.clamp(least, most).into()),
						Err(_) => limits.options.notify(),
					}
				}
			/>
		}
	};
	let audit = [
		("off", t!("Nothing")),
		("admin", t!("Administration")),
		("all", t!("Administration and every script")),
	]
	.map(|(code, name)| {
		view! {
			<option value=code prop:selected=move || limits.text("audit") == code>
				{name}
			</option>
		}
	})
	.collect_view();
	view! {
		{row(
			t!("Read-only"),
			t!("Limits SSMW, not the logins you use"),
			switch("readOnly", t!("Run only statements that read, and change nothing on any server")),
		)}
		{row(
			t!("Time limit"),
			t!("Seconds a script may run; 0 is no limit"),
			number("queryTimeout", t!("Time limit"), 0, 604_800),
		)}
		{row(
			t!("Most rows kept"),
			t!("Per result set, whatever a query window asks for"),
			number("maxRows", t!("Most rows kept"), 1, 100_000_000),
		)}
		{row(
			t!("Allowed servers"),
			t!("Names, *.suffix, addresses or ranges with commas between; * is every server"),
			view! {
				<input
					type="text"
					class="grow"
					dir="ltr"
					spellcheck="false"
					aria-label=t!("Allowed servers")
					prop:value=move || limits.text("allowedTargets")
					on:change=move |ev| limits.set("allowedTargets", event_target_value(&ev).into())
				/>
			},
		)}
		{row(
			t!("Microsoft Entra application"),
			t!("The client ID of your own; empty: Microsoft's for tools like this"),
			view! {
				<input
					type="text"
					class="grow"
					dir="ltr"
					spellcheck="false"
					aria-label=t!("Microsoft Entra application")
					prop:value=move || limits.text("entraClientId")
					on:change=move |ev| limits.set("entraClientId", event_target_value(&ev).into())
				/>
			},
		)}
		{row(
			t!("Query history"),
			t!("Encrypted, on this computer"),
			switch("queryHistory", t!("Keep every script that ran; off deletes what was kept")),
		)}
		{row(
			t!("Audit"),
			t!("What the audit trail records; 0 days keeps it for good"),
			view! {
				<select aria-label=t!("Audit") on:change=move |ev| limits.set("audit", event_target_value(&ev).into())>
					{audit}
				</select>
				{number("auditKeepDays", t!("Days kept"), 0, 36_500)}
				{t!("days")}
			},
		)}
		{row(
			t!("Backup folders"),
			t!("Folders that SQL Server and this computer both reach: backup files can be saved from and put into them"),
			folders(limits),
		)}
	}
}

/// Where SQL Server on Linux puts its backups.
const EXAMPLE: &str = "/var/opt/mssql/backup";

fn folders(limits: Limits) -> impl IntoView {
	let server = RwSignal::new(String::new());
	let add = move |_| {
		let name = server.get_untracked().trim().to_owned();
		spawn_local(async move {
			match platform::choose_folder().await {
				Ok(Some(local)) => {
					let folder = Object::new();
					let _ = Reflect::set(&folder, &"server".into(), &name.into());
					let _ = Reflect::set(&folder, &"local".into(), &local.into());
					limits.set("shares", limits.folders().concat(&Array::of1(&folder)).into());
					server.set(String::new());
				}
				Ok(None) => {}
				Err(why) => limits.wrong.set(why),
			}
		});
	};
	let list = move || {
		limits
			.folders()
			.iter()
			.enumerate()
			.map(|(at, folder)| {
				let name = words(&folder, "server");
				view! {
					<li>
						<code dir="ltr">{name.clone()}</code>
						" = "
						<code dir="ltr">{words(&folder, "local")}</code>
						<button
							class="icon-only"
							title=t!("Remove")
							aria-label=t!("Remove {name}", name = name)
							on:click=move |_| {
								let left = limits.folders().filter(&mut |_, i, _| i as usize != at);
								limits.set("shares", left.into());
							}
						>
							{icon("x")}
						</button>
					</li>
				}
			})
			.collect_view()
	};
	view! {
		<div class="stack">
			<ul class="folder-list">{list}</ul>
			<div class="setting-control">
				<input
					type="text"
					class="grow"
					dir="ltr"
					spellcheck="false"
					aria-label=t!("The folder as SQL Server names it")
					placeholder=EXAMPLE
					bind:value=server
				/>
				<button disabled=move || server.with(|s| s.trim().is_empty()) on:click=add>
					{icon("folder-open")}
					{t!("Choose the same folder here…")}
				</button>
			</div>
		</div>
	}
}
