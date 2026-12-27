//! Settings: how the app looks and what new query windows start with. Every change applies at once and is kept with
//! the user's account.

use leptos::prelude::*;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::settings::{Accent, CodeColors, Look, MAX_ROWS_LIMIT, Theme};
use ssmw_ui_kit::{Mark, icon, key_label, rtl, tr};

use crate::platform::{every_key, has_options, menu_of_the_system};
use crate::settings::{ACCENTS, THEMES, use_settings};
use crate::updates::{State, Updates};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
	Appearance,
	Queries,
	Keyboard,
	Limits,
	Account,
	Users,
	Audit,
	About,
}

const PAGES: [(Page, &str, &str); 8] = [
	(Page::Appearance, n!("Appearance"), "palette"),
	(Page::Queries, n!("Queries"), "play"),
	(Page::Keyboard, n!("Keyboard"), "keyboard"),
	(Page::Limits, n!("Limits"), "sliders-horizontal"),
	(Page::Account, n!("Account"), "user"),
	(Page::Users, n!("Users"), "users"),
	(Page::Audit, n!("Audit"), "shield-check"),
	(Page::About, n!("About"), "info"),
];

/// The keys a browser keeps for itself.
const APP_KEYS: [(&str, &str); 5] = [
	(n!("Find object, without a query window in front"), "Ctrl T"),
	(n!("Next or previous window"), "Ctrl Tab, Ctrl Shift Tab"),
	(n!("Close the window in front"), "Ctrl F4"),
	(n!("Run sp_who"), "Ctrl 1"),
	(n!("Run sp_lock"), "Ctrl 2"),
];

/// The keys, by place. The browser keeps a few of SSMS's for itself; those have a stand-in.
const KEYS: [(&str, &[(&str, &str)]); 3] = [
	(
		n!("Everywhere"),
		&[
			(n!("Search everything"), n!("F1 or Ctrl Shift P")),
			(n!("New query"), "Ctrl Alt N"),
			(n!("Find object"), "Ctrl Alt F"),
			(n!("Object Explorer"), "F8"),
			(n!("Properties"), "F4"),
			(n!("Object Explorer Details"), "F7"),
			(n!("Refresh"), "F5"),
			(n!("Menus"), n!("F10, or Alt and F, E, V, Q, T, W or H")),
			(n!("Zoom in, out, normal size"), "Ctrl Alt +, Ctrl Alt -, Ctrl Alt 0"),
			(n!("Servers, then each open server"), "Alt 1 … Alt 9"),
			(n!("Next or previous server"), "Ctrl Alt Page Down / Up"),
		],
	),
	(
		n!("Query window"),
		&[
			(n!("Execute"), n!("F5, Ctrl E or Ctrl Enter")),
			(n!("Stop"), "Alt Break"),
			(n!("Parse"), "Ctrl F5"),
			(n!("Estimated plan"), "Ctrl L"),
			(n!("Include actual plan"), "Ctrl M"),
			(n!("Include client statistics"), "Shift Alt S"),
			(n!("Results to grid, text, file"), "Ctrl D, Ctrl Alt T, Ctrl Shift F"),
			(n!("Show or hide results"), "Ctrl R"),
			(n!("Save as a file, open a file"), "Ctrl S, Ctrl O"),
			(n!("Refresh completion"), "Ctrl Shift R"),
			(n!("Change connection"), "Ctrl Alt C"),
			(n!("Fill in template values"), "Ctrl Shift M"),
			(n!("sp_help on the selected name"), "Alt F1"),
		],
	),
	(
		n!("Editor"),
		&[
			(n!("List members"), n!("Ctrl J or Ctrl Space")),
			(n!("Comment, uncomment"), "Ctrl K Ctrl C, Ctrl K Ctrl U"),
			(n!("Upper case, lower case"), "Ctrl Shift U, Ctrl Shift L"),
			(n!("Toggle bookmark, next bookmark"), "Ctrl K Ctrl K, F2"),
			(n!("Go to line"), "Ctrl G"),
			(n!("Next mistake"), "Ctrl Shift F12"),
			(n!("Find and replace"), "Ctrl F"),
		],
	),
];

#[component]
pub(crate) fn SettingsPage() -> impl IntoView {
	let page = RwSignal::new(Page::Appearance);
	let me = crate::features::settings::accounts::use_me();
	// Everyone's accounts: administrators, with SSMW's own sign-in or behind a sign-in proxy.
	let admin = me
		.as_ref()
		.is_some_and(|m| (m.sign_in || m.proxy) && m.user.role == Role::Admin);
	// The audit trail: administrators, whatever the sign-in.
	let auditor = me.as_ref().is_some_and(|m| m.user.role.allows(Permission::Administer));
	if let Some(updates) = use_context::<Updates>() {
		Effect::new(move |_| {
			if updates.asked.get() {
				updates.asked.set(false);
				page.set(Page::About);
			}
		});
	}
	let shown = move |p: Page| match p {
		Page::Limits => has_options(),
		Page::Account => me.is_some(),
		Page::Users => admin,
		Page::Audit => auditor,
		_ => true,
	};
	view! {
		<div class="settings" class:wide=move || wide(page.get()) role="region" aria-label=t!("Settings")>
			<header class="settings-head">
				<h1>{t!("Settings")}</h1>
				<p class="muted">{t!("Kept with your account.")}</p>
			</header>
			<nav class="settings-nav" aria-label=t!("Settings pages")>
				{PAGES
					.into_iter()
					.filter(|&(p, _, _)| shown(p))
					.map(|(p, name, glyph)| {
						view! {
							<button aria-current=move || (page.get() == p).to_string() on:click=move |_| page.set(p)>
								{icon(glyph)}
								{tr(name)}
							</button>
						}
					})
					.collect_view()}
			</nav>
			<div class="settings-page">
				{move || match page.get() {
					Page::Appearance => view! { <Appearance /> }.into_any(),
					Page::Queries => view! { <Queries /> }.into_any(),
					Page::Keyboard => keyboard().into_any(),
					Page::Limits => view! { <crate::features::settings::limits::LimitsPage /> }.into_any(),
					Page::Account => view! { <crate::features::settings::accounts::AccountPage /> }.into_any(),
					Page::Users => view! { <crate::features::settings::accounts::UsersPage /> }.into_any(),
					Page::Audit => view! { <crate::features::settings::audit::AuditPage /> }.into_any(),
					Page::About => about().into_any(),
				}}
			</div>
			{move || (!wide(page.get())).then(|| view! { <Preview /> })}
		</div>
	}
}

/// Pages that have nothing to show in the preview.
fn wide(page: Page) -> bool {
	matches!(page, Page::Limits | Page::Account | Page::Users | Page::Audit)
}

/// One setting: its name (and what it is about) beside its control.
pub(super) fn row(name: &'static str, about: &'static str, control: impl IntoView + 'static) -> impl IntoView {
	view! {
		<div class="setting" role="group" aria-label=name>
			<div>
				<strong>{name}</strong>
				{(!about.is_empty()).then(|| view! { <p class="hint">{about}</p> })}
			</div>
			<div class="setting-control">{control}</div>
		</div>
	}
}

#[component]
fn Appearance() -> impl IntoView {
	let settings = use_settings();
	let (theme, look, layout) = (settings.theme, settings.look, settings.layout);
	let themes = THEMES
		.into_iter()
		.map(|(t, name)| {
			let picture = match t {
				Theme::System => "theme-picture system",
				Theme::Light => "theme-picture light",
				Theme::Dark => "theme-picture dark",
				Theme::Contrast => "theme-picture contrast",
			};
			view! {
				<button class="theme-choice" aria-pressed=move || (theme.get() == t).to_string() on:click=move |_| theme.set(t)>
					<span class=picture aria-hidden="true">
						<i />
						<i />
						<i />
						<i />
						<i />
					</span>
					{tr(name)}
				</button>
			}
		})
		.collect_view();
	let accents = ACCENTS
		.into_iter()
		.map(|(accent, name)| {
			view! {
				<button
					class=format!("accent-choice accent-{}", name.to_lowercase())
					title=tr(name)
					aria-label=tr(name)
					aria-pressed=move || (look.with(|l| l.accent) == accent).to_string()
					on:click=move |_| look.update(|l| l.accent = accent)
				>
					{move || (look.with(|l| l.accent) == accent).then(|| icon("check"))}
				</button>
			}
		})
		.collect_view();
	let codes = [
		(CodeColors::Violet, t!("Violet"), ""),
		(CodeColors::Classic, t!("SSMS classic"), "classic"),
	]
	.into_iter()
	.map(|(colors, name, class)| {
		view! {
			<button
				class=format!("code-choice {class}")
				aria-pressed=move || (look.with(|l| l.code_colors) == colors).to_string()
				on:click=move |_| look.update(|l| l.code_colors = colors)
			>
				<code>
					<b>"SELECT "</b>
					<i>"SUM"</i>
					"(Qty)"
					<br />
					<s>"'tea'"</s>
					"   "
					<em>"-- tea"</em>
				</code>
				{name}
			</button>
		}
	})
	.collect_view();
	let now = crate::language::current();
	let speak = use_context::<crate::settings::Speak>();
	let languages = crate::language::LANGUAGES
		.into_iter()
		.map(|l| {
			view! {
				<button
					lang=l.tag
					aria-pressed=(l == now).to_string()
					on:click=move |_| {
						if let Some(speak) = speak {
							speak.0.run(l.tag);
						}
					}
				>
					{l.name}
				</button>
			}
		})
		.collect_view();
	let zoom = move |glyph: &'static str, name: &'static str, up: bool| {
		view! {
			<button
				class="icon-only"
				title=name
				aria-label=name
				disabled=move || look.with(|l| l.zoomed(up) == *l)
				on:click=move |_| look.update(|l| *l = l.zoomed(up))
			>
				{icon(glyph)}
			</button>
		}
	};
	let heights = Look::ROW_HEIGHTS
		.into_iter()
		.zip([t!("compact"), t!("standard"), t!("roomy")])
		.map(|(px, name)| {
			view! {
				<button
					aria-pressed=move || (look.with(|l| l.row_height) == px).to_string()
					on:click=move |_| look.update(|l| l.row_height = px)
				>
					{format!("{px} {name}")}
				</button>
			}
		})
		.collect_view();
	// `None`: hidden. Right to left, a page starts at the right.
	let (left, right) = ((t!("On the left"), "panel-left"), (t!("On the right"), "panel-right"));
	let (first, last) = if rtl() { (right, left) } else { (left, right) };
	let sides = [
		(Some(false), first.0, first.1),
		(Some(true), last.0, last.1),
		(None, t!("Hidden"), "x"),
	]
	.into_iter()
	.map(|(side, name, glyph)| {
		let now = move || layout.explorer.get().then(|| look.with(|l| l.explorer_right));
		view! {
			<button
				aria-pressed=move || (now() == side).to_string()
				on:click=move |_| {
					layout.explorer.set(side.is_some());
					if let Some(right) = side {
						look.update(|l| l.explorer_right = right);
					}
				}
			>
				{icon(glyph)}
				{name}
			</button>
		}
	})
	.collect_view();
	view! {
		{row(t!("Language"), t!("The page starts again in it"), view! { <div class="segmented-buttons">{languages}</div> })}
		{row(t!("Theme"), "", view! { <div class="choices">{themes}</div> })}
		{row(t!("Accent"), t!("Buttons and selections"), view! { <div class="choices tight">{accents}</div> })}
		{row(t!("Code colors"), "", view! { <div class="choices">{codes}</div> })}
		{row(
			t!("Zoom"),
			t!("The size of everything"),
			view! {
				{zoom("zoom-out", t!("Zoom out"), false)}
				<select
					aria-label=t!("Zoom")
					prop:value=move || look.with(|l| l.scale).to_string()
					on:change=move |ev| {
						if let Ok(scale) = event_target_value(&ev).parse() {
							look.update(|l| l.scale = scale);
						}
					}
				>
					{Look::SCALES
						.into_iter()
						.map(|s| {
							view! {
								<option value=s selected=look.get_untracked().scale == s>
									{s}
									"%"
								</option>
							}
						})
						.collect_view()}
				</select>
				{zoom("zoom-in", t!("Zoom in"), true)}
			},
		)}
		{row(
			t!("Text size"),
			t!("The editor's, at 100%"),
			view! {
				<input
					type="range"
					aria-label=t!("Text size")
					min=*Look::CODE_SIZES.start()
					max=*Look::CODE_SIZES.end()
					prop:value=move || look.with(|l| l.code_size).to_string()
					on:input=move |ev| {
						if let Ok(size) = event_target_value(&ev).parse() {
							look.update(|l| l.code_size = size);
						}
					}
				/>
				<output>{move || look.with(|l| l.code_size)}</output>
			},
		)}
		{row(t!("Row height"), t!("Results and lists"), view! { <div class="segmented-buttons wide">{heights}</div> })}
		{row(t!("Object Explorer"), "", view! { <div class="segmented-buttons wide">{sides}</div> })}
		{row(
			"",
			"",
			view! {
				<button on:click=move |_| {
					theme.set(Theme::default());
					look.set(Look::default());
				}>{icon("rotate-ccw")} {t!("Back to the defaults")}</button>
			},
		)}
	}
}

#[component]
fn Queries() -> impl IntoView {
	let settings = use_settings();
	let (query, hold) = (settings.query, settings.hold_writes);
	let flag = move |label: &'static str,
	                 get: fn(&ssmw_domain::query::QueryOptions) -> bool,
	                 set: fn(&mut ssmw_domain::query::QueryOptions, bool)| {
		view! {
			<label class="inline">
				<input
					type="checkbox"
					prop:checked=move || query.with(|q| get(&q.set))
					on:change=move |ev| {
						let on = event_target_checked(&ev);
						query.update(|q| set(&mut q.set, on));
					}
				/>
				{label}
			</label>
		}
	};
	view! {
		{row(
			t!("Hold writes on production"),
			t!("Changes wait in a transaction until you commit (SET IMPLICIT_TRANSACTIONS ON)"),
			view! {
				<label class="inline">
					<input type="checkbox" role="switch" class="switch" bind:checked=hold />
					{t!("New query windows on servers marked Production start with Hold writes on")}
				</label>
			},
		)}
		{row(
			t!("Rows kept"),
			t!("Per result set, in new query windows"),
			view! {
				<input
					type="number"
					aria-label=t!("Rows kept")
					min="1"
					max=MAX_ROWS_LIMIT
					prop:value=move || query.with(|q| q.max_rows).to_string()
					on:change=move |ev| {
						if let Ok(rows) = event_target_value(&ev).parse::<u64>() {
							query.update(|q| q.max_rows = rows.clamp(1, MAX_ROWS_LIMIT));
						}
					}
				/>
			},
		)}
		{row(
			t!("New windows run with"),
			t!("Every option is under Query › Query options, with Make default"),
			view! {
				<div class="stack">
					{flag(t!("SET NOCOUNT ON: no row counts in Messages"), |o| o.nocount, |o, v| o.nocount = v)}
					{flag(
						t!("SET XACT_ABORT ON: an error rolls the whole transaction back"),
						|o| o.xact_abort,
						|o, v| o.xact_abort = v,
					)} {flag("SET STATISTICS TIME ON", |o| o.statistics_time, |o, v| o.statistics_time = v)}
					{flag("SET STATISTICS IO ON", |o| o.statistics_io, |o, v| o.statistics_io = v)}
				</div>
			},
		)}
	}
}

fn keyboard() -> impl IntoView {
	KEYS
		.into_iter()
		.map(|(place, keys)| {
			view! {
				<h2>{tr(place)}</h2>
				<table class="details-table keys">
					<tbody>
						{keys
							.iter()
							.chain(if place == "Everywhere" && every_key() { &APP_KEYS[..] } else { &[] })
							.filter(|(what, _)| *what != "Menus" || !menu_of_the_system())
							.map(|(what, key)| {
								view! {
									<tr>
										<td>{tr(what)}</td>
										<td>
											<kbd>{key_label(tr(key))}</kbd>
										</td>
									</tr>
								}
							})
							.collect_view()}
					</tbody>
				</table>
			}
		})
		.collect_view()
}

fn about() -> impl IntoView {
	view! {
		<div class="about">
			<span class="about-mark">
				<Mark />
			</span>
			<div>
				<h2>"SSMW " {env!("CARGO_PKG_VERSION")}</h2>
				<p class="muted">{t!("Build {0}", 0 = crate::BUILD)}</p>
				<p>
					{t!(
						"SQL Server Management Workbench: Microsoft SQL Server and Azure SQL, on any system. Not affiliated with Microsoft."
					)}
				</p>
				<p>
					<a href=env!("CARGO_PKG_REPOSITORY") target="_blank" rel="noopener noreferrer">
						{t!("Source, user guide and issues")}
					</a>
				</p>
				<UpdatesCard />
				<p class="hint">
					{t!("Icons: Lucide (ISC). Fonts: IBM Plex Sans Arabic and IBM Plex Mono (SIL Open Font License 1.1).")}
				</p>
			</div>
		</div>
	}
}

/// The version that runs and the one that is out, where SSMW updates itself.
#[component]
fn UpdatesCard() -> impl IntoView {
	let updates = use_context::<Updates>().expect("provided by the shell");
	let at_start = RwSignal::new(crate::updates::at_start());
	let look = move || {
		view! { <button on:click=move |_| updates.look()>{icon("refresh-cw")} {t!("Look for a newer version")}</button> }
	};
	let state = move || match updates.state.get() {
		State::Off => ().into_any(),
		State::Quiet => look().into_any(),
		State::Looking => view! { <p>{t!("Looking for a newer version…")}</p> }.into_any(),
		State::Newest => view! { <p>{t!("This is the newest version.")} " " {look()}</p> }.into_any(),
		State::Newer(version) => {
			let news = format!("{}/releases/tag/v{version}", env!("CARGO_PKG_REPOSITORY"));
			view! {
				<p>
					<strong>{t!("SSMW {0} is out", 0 = version)}</strong>
					" "
					<a href=news target="_blank" rel="noopener noreferrer">
						{t!("What is new")}
					</a>
				</p>
				<button class="primary" on:click=move |_| updates.install()>
					{icon("download")}
					{t!("Install and start again")}
				</button>
			}
			.into_any()
		}
		State::Fetching(percent) => view! {
			<label>{t!("Fetching the update… {0}%", 0 = percent)} <progress max="100" value=percent.to_string() /></label>
		}
		.into_any(),
		State::Ready => view! {
			<p>{t!("The update is ready. It is installed when SSMW starts again.")}</p>
			<button class="primary" on:click=move |_| updates.install()>
				{icon("refresh-cw")}
				{t!("Start again now")}
			</button>
		}
		.into_any(),
		State::Failed(why) => view! {
			<p class="warning">{t!("The update didn't work: {0}", 0 = why)}</p>
			{look()}
		}
		.into_any(),
	};
	view! {
		<Show when=move || updates.state.get() != State::Off>
			<section class="updates" aria-label=t!("Updates")>
				<div role="status">{state}</div>
				<label class="inline">
					<input
						type="checkbox"
						role="switch"
						class="switch"
						prop:checked=move || at_start.get()
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							at_start.set(on);
							crate::updates::set_at_start(on);
						}
					/>
					{t!("Look for newer versions when SSMW starts")}
				</label>
			</section>
		</Show>
	}
}

/// A small copy of the app that follows the settings.
#[component]
fn Preview() -> impl IntoView {
	const TREE: [(&str, &str, u8); 6] = [
		("server", "suli-prod", 0),
		("database", "Bazaar", 1),
		("folder-open", n!("Tables"), 2),
		("table-2", "Order", 3),
		("table-2", "Product", 3),
		("table-2", "Supplier", 3),
	];
	const ROWS: [(&str, &str); 6] = [
		("هەنگوینی چیا", "18.50"),
		("Olive oil 1 L", "9.80"),
		("دۆشاوی هەنار", "5.60"),
		("Black tea 500 g", "5.20"),
		("Dried figs 1 kg", "8.40"),
		("Red lentils 5 kg", "7.75"),
	];
	view! {
		<aside class="settings-preview" aria-hidden="true">
			<strong>{t!("Preview")}</strong>
			<div class="preview-app">
				<span class="preview-rail">
					<Mark />
				</span>
				<div class="preview-tree">
					{TREE
						.into_iter()
						.map(|(glyph, name, depth)| {
							view! {
								<span class="tree-row" class:is-selected=name == "Product" style=("--depth", depth.to_string())>
									{icon(glyph)}
									<span class="tree-text">{tr(name)}</span>
								</span>
							}
						})
						.collect_view()}
				</div>
				<div class="preview-main">
					<div class="preview-bar">
						<span class="preview-run">{icon("play")} {t!("Execute")}</span>
						<span>{icon("check")} " " {t!("Parse")}</span>
					</div>
					<code class="preview-code">
						<b>"SELECT"</b>
						" Name, "
						<i>"MAX"</i>
						"(UnitPrice)"
						<br />
						<b>"FROM"</b>
						"   sales.Product"
						<br />
						<b>"WHERE"</b>
						"  Category = "
						<s>"N'Pantry'"</s>
						";"
					</code>
					<div class="preview-grid">
						<span class="head">{t!("Name")}</span>
						<span class="head num">"UnitPrice"</span>
						{ROWS
							.into_iter()
							.enumerate()
							.map(|(i, (name, price))| {
								view! {
									<span class:selected=i == 1>{name}</span>
									<span class="num" class:selected=i == 1>
										{price}
									</span>
								}
							})
							.collect_view()}
					</div>
				</div>
			</div>
		</aside>
	}
}

const _: () = assert!(ACCENTS.len() == Accent::Slate as usize + 1, "every accent has a name");
