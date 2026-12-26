//! The Login page's User Mapping (SSMS: Login Properties → User Mapping): every database this connection can open,
//! whether the login has a user there, its name and default schema. Saved with the login, in its transaction.

use leptos::prelude::*;
use ssmw_domain::security::{DbUser, MappingChange, MappingNote, MappingRow};

/// Above this many databases the list gets a filter.
const FILTER_FROM: usize = 8;

/// One database as edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MapRow {
	database: String,
	seen: Option<DbUser>,
	map: bool,
	user: String,
	/// The user's name follows the login's until typed.
	auto: bool,
	schema: String,
	note: Option<MappingNote>,
}

impl MapRow {
	/// The login owns the database: its user is dbo, which comes and goes with the ownership.
	fn owner(&self) -> bool {
		self.seen.as_ref().is_some_and(DbUser::is_owner)
	}

	/// Why the row can't be changed, shown beside the database (`None`: it can).
	fn why_fixed(&self) -> Option<&'static str> {
		Some(match self.note {
			Some(MappingNote::ReadOnly) => t!("read-only"),
			Some(MappingNote::SingleUser) => t!("single user"),
			Some(MappingNote::NoPermission) => t!("no ALTER ANY USER"),
			Some(MappingNote::Unreadable) => t!("can't be read"),
			None if self.owner() => t!("owner"),
			None => return None,
		})
	}

	/// What the User box shows: nothing until mapped, then the login's name until another is typed (as typed).
	fn user_text(&self, login: &str) -> String {
		match (self.map, self.auto) {
			(false, _) => String::new(),
			(true, true) => login.to_owned(),
			(true, false) => self.user.clone(),
		}
	}

	fn want(&self, login: &str) -> Option<DbUser> {
		self.map.then(|| DbUser {
			name: if self.auto { login } else { &self.user }.trim().to_owned(),
			default_schema: Some(self.schema.trim().to_owned()).filter(|s| !s.is_empty()),
		})
	}

	/// What goes to the server, if anything: an untouched (empty) schema keeps what is there.
	fn change(&self, login: &str) -> Option<MappingChange> {
		let want = self.want(login);
		let same = match (&self.seen, &want) {
			(Some(s), Some(w)) => s.name == w.name && (w.default_schema.is_none() || s.default_schema == w.default_schema),
			(None, None) => true,
			_ => false,
		};
		(!same).then(|| MappingChange {
			database: self.database.clone(),
			seen: self.seen.clone(),
			want,
		})
	}

	/// The schema box's hint: what stays when it is left empty.
	fn schema_hint(&self) -> String {
		self
			.seen
			.as_ref()
			.and_then(|u| u.default_schema.clone())
			.unwrap_or_else(|| "dbo".into())
	}
}

/// The rows for what the server has.
pub(crate) fn rows_of(mappings: &[MappingRow]) -> Vec<MapRow> {
	mappings
		.iter()
		.map(|m| MapRow {
			database: m.database.clone(),
			seen: m.user.clone(),
			map: m.user.is_some(),
			user: m.user.as_ref().map(|u| u.name.clone()).unwrap_or_default(),
			auto: m.user.is_none(),
			schema: m
				.user
				.as_ref()
				.and_then(|u| u.default_schema.clone())
				.unwrap_or_default(),
			note: m.note,
		})
		.collect()
}

/// What changes, database by database.
pub(crate) fn changes(rows: &[MapRow], login: &str) -> Vec<MappingChange> {
	rows.iter().filter_map(|r| r.change(login)).collect()
}

/// The databases whose user the change drops.
pub(crate) fn dropped(rows: &[MapRow], login: &str) -> Vec<String> {
	changes(rows, login)
		.into_iter()
		.filter(|c| c.want.is_none())
		.map(|c| c.database)
		.collect()
}

#[component]
pub(crate) fn UserMapping(
	rows: RwSignal<Vec<MapRow>>,
	login: Signal<String>,
	frozen: bool,
	edited: Callback<()>,
) -> impl IntoView {
	let filter = RwSignal::new(String::new());
	let update = move |i: usize, f: &dyn Fn(&mut MapRow)| {
		rows.update(|r| {
			if let Some(row) = r.get_mut(i) {
				f(row);
			}
		});
		edited.run(());
	};
	// Rows keep their place (the list only changes on a reload); changed ones stay in sight whatever the filter.
	let shown = Memo::new(move |_| {
		let q = filter.get().trim().to_lowercase();
		let name = login.get();
		rows.with(|r| {
			r.iter()
				.enumerate()
				.filter(|(_, row)| q.is_empty() || row.database.to_lowercase().contains(&q) || row.change(&name).is_some())
				.map(|(i, row)| (i, row.database.clone()))
				.collect::<Vec<_>>()
		})
	});
	view! {
		<fieldset class="card">
			<legend>{t!("User Mapping")}</legend>
			<Show when=move || rows.with(|r| r.len() > FILTER_FROM)>
				<input
					class="mapping-filter"
					type="search"
					aria-label=t!("Filter databases")
					placeholder=t!("Filter databases")
					prop:value=move || filter.get()
					on:input=move |ev| filter.set(event_target_value(&ev))
				/>
			</Show>
			<div class="table-scroll mapping-scroll">
				<table class="details-table mapping-table" aria-label=t!("User Mapping")>
					<thead>
						<tr>
							<th scope="col">{t!("Map")}</th>
							<th scope="col">{t!("Database")}</th>
							<th scope="col">{t!("User")}</th>
							<th scope="col">{t!("Default schema")}</th>
						</tr>
					</thead>
					<tbody>
						<Show when=move || shown.with(Vec::is_empty)>
							<tr>
								<td colspan="4" class="empty">
									{t!("No database matches the filter.")}
								</td>
							</tr>
						</Show>
						<For each=move || shown.get() key=|row| row.clone() let:((i, database))>
							{
								// One row's own view of the list: unchanged rows don't redraw when another changes.
								let row = Memo::new(move |_| rows.with(|r| r.get(i).cloned()));
								let why = Memo::new(move |_| row.with(|r| r.as_ref().and_then(MapRow::why_fixed)));
								let fixed = move || why.with(Option::is_some);
								let mapped = move || row.with(|r| r.as_ref().is_some_and(|r| r.map));
								let changed = move || row.with(|r| r.as_ref().is_some_and(|r| r.change(&login.get()).is_some()));
								let off = move || frozen || fixed() || !mapped();
								view! {
									<tr class:changed=changed>
										<td>
											<input
												type="checkbox"
												aria-label=t!("Map to {0}", 0 = database.clone())
												disabled=move || frozen || fixed()
												prop:checked=mapped
												on:change=move |ev| {
													let on = event_target_checked(&ev);
													update(i, &|r| r.map = on);
												}
											/>
										</td>
										<th scope="row">
											{database.clone()}
											{move || why.get().map(|w| view! { <span class="muted">" · "{w}</span> })}
										</th>
										<td>
											<input
												class="cell-input"
												aria-label=t!("User in {0}", 0 = database.clone())
												disabled=off
												prop:value=move || {
													row.with(|r| r.as_ref().map(|r| r.user_text(&login.get())).unwrap_or_default())
												}
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(
														i,
														&|r| {
															r.user.clone_from(&v);
															r.auto = false;
														},
													);
												}
											/>
										</td>
										<td>
											<input
												class="cell-input"
												aria-label=t!("Default schema in {0}", 0 = database.clone())
												placeholder=move || row.with(|r| r.as_ref().map(MapRow::schema_hint).unwrap_or_default())
												disabled=off
												prop:value=move || row.with(|r| r.as_ref().map(|r| r.schema.clone()).unwrap_or_default())
												on:input=move |ev| {
													let v = event_target_value(&ev);
													update(i, &|r| r.schema.clone_from(&v));
												}
											/>
										</td>
									</tr>
								}
							}
						</For>
					</tbody>
				</table>
			</div>
			<p class="hint">
				{t!(
					"A ticked database gets a user for this login (its name unless you type another); unticking drops it, with its permissions. Marked rows can't be changed here."
				)}
			</p>
		</fieldset>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_changed_databases_go_to_the_server() {
		let user = |name: &str, schema: Option<&str>| {
			Some(DbUser {
				name: name.into(),
				default_schema: schema.map(Into::into),
			})
		};
		let mut rows = rows_of(&[
			MappingRow {
				database: "Shop".into(),
				user: None,
				note: None,
			},
			MappingRow {
				database: "Hr".into(),
				user: user("app", Some("hr")),
				note: None,
			},
			MappingRow {
				database: "master".into(),
				user: user("dbo", Some("dbo")),
				note: None,
			},
		]);
		assert_eq!(changes(&rows, "app"), Vec::new());
		rows[0].map = true;
		rows[1].map = false;
		let c = changes(&rows, "app2");
		assert_eq!(c.len(), 2);
		assert_eq!(c[0].want, user("app2", None));
		assert_eq!(c[1].want, None);
		assert!(rows[2].owner());
		assert_eq!(dropped(&rows, "app2"), vec!["Hr".to_owned()]);
		// Typed as it goes (spaces too), trimmed only for the server.
		rows[0].auto = false;
		rows[0].user = "John ".into();
		assert_eq!(rows[0].user_text("app2"), "John ");
		assert_eq!(changes(&rows, "app2")[0].want, user("John", None));
		assert_eq!(rows[1].user_text("app2"), "");
		assert_eq!(rows[1].schema_hint(), "hr");
	}
}
