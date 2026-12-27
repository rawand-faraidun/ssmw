//! The table designer's indexes, keys and checks: a list, and below it a form for the chosen one.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::design::{TableDesign, in_brackets};
use ssmw_domain::metadata::{CheckConstraint, ForeignKey, IndexKind, Storage, TableIndex};
use ssmw_domain::objects::{ObjectKind, ObjectRef};
use ssmw_protocol::{ConnectionId, ExplorerCall, Reply};
use ssmw_ui_kit::{icon, row_keys};

use super::table::{Other, Page, choice, field, tick};
use crate::connection::use_link;

/// Its name, and whether it goes down.
type KeyColumn = (String, bool);

fn is_key(i: &TableIndex) -> bool {
	i.primary_key || i.unique_constraint
}

fn kind_key(kind: IndexKind) -> &'static str {
	match kind {
		IndexKind::Clustered => "clustered",
		IndexKind::Nonclustered | IndexKind::Hash => "nonclustered",
		IndexKind::ClusteredColumnstore => "clustered-columnstore",
		IndexKind::NonclusteredColumnstore => "columnstore",
		IndexKind::Other => "other",
	}
}

fn kind_of(key: &str) -> IndexKind {
	match key {
		"clustered" => IndexKind::Clustered,
		"clustered-columnstore" => IndexKind::ClusteredColumnstore,
		"columnstore" => IndexKind::NonclusteredColumnstore,
		_ => IndexKind::Nonclustered,
	}
}

fn kind_text(kind: IndexKind) -> &'static str {
	match kind {
		IndexKind::Clustered => t!("Clustered"),
		IndexKind::Nonclustered => t!("Nonclustered"),
		IndexKind::ClusteredColumnstore => t!("Clustered columnstore"),
		IndexKind::NonclusteredColumnstore => t!("Nonclustered columnstore"),
		IndexKind::Hash => t!("Hash"),
		IndexKind::Other => t!("XML or spatial"),
	}
}

fn columnstore(kind: IndexKind) -> bool {
	matches!(
		kind,
		IndexKind::ClusteredColumnstore | IndexKind::NonclusteredColumnstore
	)
}

fn keys_text(keys: &[KeyColumn]) -> String {
	let names: Vec<String> = keys
		.iter()
		.map(|(name, down)| if *down { format!("{name} DESC") } else { name.clone() })
		.collect();
	names.join(", ")
}

fn action_text(action: &str) -> &'static str {
	match action {
		"CASCADE" => t!("Cascade"),
		"SET_NULL" => t!("Set to null"),
		"SET_DEFAULT" => t!("Set to the default"),
		_ => t!("No action"),
	}
}

fn actions() -> Vec<(String, String)> {
	["NO_ACTION", "CASCADE", "SET_NULL", "SET_DEFAULT"]
		.into_iter()
		.map(|a| (a.to_owned(), action_text(a).to_owned()))
		.collect()
}

fn column_names(d: &TableDesign) -> Vec<String> {
	d.now.columns.iter().map(|c| c.name.clone()).collect()
}

/// A row of a list that chooses its part.
fn part_row(chosen: impl Fn() -> bool + Send + Sync + Copy + 'static, choose: Callback<()>, cells: AnyView) -> AnyView {
	view! {
		<tr
			tabindex="0"
			class:selected=chosen
			aria-selected=move || chosen().to_string()
			on:click=move |_| choose.run(())
			on:focus=move |_| choose.run(())
			on:keydown=move |ev| row_keys(&ev, || choose.run(()))
		>
			{cells}
		</tr>
	}
	.into_any()
}

/// The table's columns to pick one from, the ones in `without` left out.
fn pick(
	page: Page,
	label: &'static str,
	without: impl Fn(&TableDesign) -> Vec<String> + Send + Sync + 'static,
	add: impl Fn(&mut TableDesign, String) + 'static,
) -> impl IntoView {
	view! {
		<select
			aria-label=label
			on:change=move |ev| {
				let name = event_target_value(&ev);
				if !name.is_empty() {
					event_target::<web_sys::HtmlSelectElement>(&ev).set_value("");
					page.design.update(|d| add(d, name));
				}
			}
		>
			<option value="">{label}</option>
			{move || {
				page
					.design
					.with(|d| {
						let without = without(d);
						column_names(d)
							.into_iter()
							.filter(|n| !without.contains(n))
							.map(|n| {
								view! { <option value=n.clone()>{n.clone()}</option> }
							})
							.collect_view()
					})
			}}
		</select>
	}
}

/// The columns of an index or key in their order, each up or down.
fn key_columns(page: Page, at: Signal<usize>) -> impl IntoView {
	let index = move |d: &TableDesign| d.now.indexes.get(at.get()).cloned();
	let change = move |act: &dyn Fn(&mut Vec<KeyColumn>)| {
		page.design.update(|d| {
			if let Some(i) = d.now.indexes.get_mut(at.get_untracked()) {
				act(&mut i.keys);
			}
		});
	};
	let free = move || page.can_change.get();
	view! {
		<div class="field key-columns">
			<span>{t!("Columns, in order")}</span>
			<ol>
				{move || {
					let keys = page.design.with(index).map(|i| i.keys).unwrap_or_default();
					let last = keys.len().saturating_sub(1);
					keys
						.into_iter()
						.enumerate()
						.map(|(n, (name, down))| {
							let turn = t!("{0}, descending", 0 = name);
							let earlier = t!("Move {0} up", 0 = name);
							let out = t!("Take {0} out", 0 = name);
							view! {
								<li>
									<span class="grow">{name}</span>
									<label class="check">
										<input
											type="checkbox"
											aria-label=turn
											disabled=!free()
											prop:checked=down
											on:change=move |ev| {
												let down = event_target_checked(&ev);
												change(&|k| k[n].1 = down);
											}
										/>
										{t!("Descending")}
									</label>
									<button
										class="icon-only"
										aria-label=earlier.clone()
										title=earlier
										disabled=!free() || n == 0
										on:click=move |_| change(&|k| k.swap(n, n - 1))
									>
										{icon("arrow-up")}
									</button>
									<button
										class="icon-only"
										aria-label=out.clone()
										title=out
										disabled=!free() || last == 0
										on:click=move |_| {
											change(
												&|k| {
													k.remove(n);
												},
											);
										}
									>
										{icon("x")}
									</button>
								</li>
							}
						})
						.collect_view()
				}}
			</ol>
			<Show when=free>
				{pick(
					page,
					t!("Add a column…"),
					move |d| index(d).map(|i| i.keys.into_iter().map(|(n, _)| n).collect()).unwrap_or_default(),
					move |d, name| {
						if let Some(i) = d.now.indexes.get_mut(at.get_untracked()) {
							i.keys.push((name, false));
						}
					},
				)}
			</Show>
		</div>
	}
}

fn with_index(d: &mut TableDesign, at: usize, act: impl FnOnce(&mut TableIndex)) {
	if let Some(i) = d.now.indexes.get_mut(at) {
		act(i);
	}
}

/// What indexes and keys have in common: name, fill factor, compression, on or off.
fn storage_fields(page: Page, at: Signal<usize>) -> impl IntoView {
	let index = move |d: &TableDesign| d.now.indexes.get(at.get()).cloned();
	let rowstore = move || page.design.with(index).is_some_and(|i| !columnstore(i.kind));
	view! {
		<Show when=rowstore>
			{field(
				page,
				t!("Fill factor (%)"),
				|_| t!("The server's").to_owned(),
				move |d| index(d).filter(|i| i.fill_factor > 0).map(|i| i.fill_factor.to_string()).unwrap_or_default(),
				move |d, v| {
					let n = v.trim().trim_end_matches('%').parse::<u8>().unwrap_or(0).min(100);
					with_index(d, at.get_untracked(), |i| i.fill_factor = n);
				},
			)}
			{choice(
				page,
				t!("Compression"),
				vec![
					("NONE".to_owned(), t!("None").to_owned()),
					("ROW".to_owned(), t!("Rows").to_owned()),
					("PAGE".to_owned(), t!("Pages").to_owned()),
				],
				move |d| index(d).and_then(|i| i.compression).unwrap_or_else(|| "NONE".to_owned()),
				move |d, v| with_index(d, at.get_untracked(), |i| i.compression = Some(v)),
			)}
		</Show>
	}
}

/// The box that turns an index or key off.
fn enabled(page: Page, at: Signal<usize>) -> impl IntoView {
	tick(
		page,
		t!("In use"),
		move |d| d.now.indexes.get(at.get()).is_some_and(|i| !i.disabled),
		move |d, on| with_index(d, at.get_untracked(), |i| i.disabled = !on),
	)
}

fn remove_index(page: Page, at: usize) {
	page.design.update(|d| {
		if at < d.now.indexes.len() {
			d.now.indexes.remove(at);
			d.from.indexes.remove(at);
		}
	});
}

fn remove_button(page: Page, text: &'static str, remove: impl Fn() + Send + Sync + Copy + 'static) -> impl IntoView {
	view! {
		<Show when=move || page.can_change.get()>
			<div class="design-actions">
				<button class="flat" on:click=move |_| remove()>
					{icon("trash-2")}
					{text}
				</button>
			</div>
		</Show>
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one list and its form")]
pub(crate) fn Indexes(page: Page) -> impl IntoView {
	let design = page.design;
	// Its number among all indexes, keys too.
	let chosen = RwSignal::new(design.with_untracked(|d| d.now.indexes.iter().position(|i| !is_key(i)).unwrap_or(0)));
	let at = Signal::derive(move || chosen.get());
	let index = move |d: &TableDesign| d.now.indexes.get(chosen.get()).filter(|i| !is_key(i)).cloned();
	let there = Memo::new(move |_| design.with(index).is_some());
	let rowstore = move || design.with(index).is_some_and(|i| !columnstore(i.kind));
	let other = move || design.with(index).is_some_and(|i| i.kind == IndexKind::Other);
	let add = move || {
		chosen.set(design.with_untracked(|d| d.now.indexes.len()));
		design.update(|d| {
			d.now
				.indexes
				.push(TableIndex::new("", IndexKind::Nonclustered, &[], Storage::default()));
			d.from.indexes.push(None);
		});
	};
	let kinds = [
		IndexKind::Nonclustered,
		IndexKind::Clustered,
		IndexKind::NonclusteredColumnstore,
		IndexKind::ClusteredColumnstore,
	];
	view! {
		<div class="design-list">
			<table class="details-table" aria-label=t!("Indexes")>
				<thead>
					<tr>
						<th scope="col">{t!("Name")}</th>
						<th scope="col">{t!("Type")}</th>
						<th scope="col">{t!("Unique")}</th>
						<th scope="col">{t!("Columns")}</th>
						<th scope="col">{t!("Included columns")}</th>
						<th scope="col">{t!("Filter")}</th>
					</tr>
				</thead>
				<tbody>
					{move || {
						page
							.named
							.with(|d| {
								d.now
									.indexes
									.iter()
									.enumerate()
									.filter(|(_, i)| !is_key(i))
									.map(|(n, i)| {
										let cells = view! {
											<td>{icon("list-ordered")} <strong>{i.name.clone()}</strong></td>
											<td>{kind_text(i.kind)}</td>
											<td>{i.unique.then_some(t!("Yes"))}</td>
											<td>
												<code>{keys_text(&i.keys)}</code>
											</td>
											<td>
												<code>{i.included.join(", ")}</code>
											</td>
											<td>
												<code>{i.filter.clone()}</code>
											</td>
										}
											.into_any();
										part_row(move || chosen.get() == n, Callback::new(move |()| chosen.set(n)), cells)
									})
									.collect_view()
							})
					}}
				</tbody>
			</table>
			<Show when=move || page.can_change.get()>
				<div class="design-add">
					<button on:click=move |_| add()>{icon("plus")} {t!("Add index")}</button>
				</div>
			</Show>
		</div>
		<Show when=move || there.get()>
			<section class="design-form" aria-label=t!("Properties of the index")>
				<header>
					<h2>{move || page.named.with(|d| index(d).map(|i| i.name))}</h2>
					{remove_button(page, t!("Remove index"), move || remove_index(page, chosen.get_untracked()))}
				</header>
				<Show
					when=move || !other()
					fallback=|| {
						view! {
							<p class="hint">{t!("XML and spatial indexes can be removed here, and changed with a script.")}</p>
						}
					}
				>
					<div class="design-fields">
						{field(
							page,
							t!("Name"),
							move |d| d.now.indexes.get(chosen.get()).map(|i| i.name.clone()).unwrap_or_default(),
							move |d| index(d).map(|i| i.name).unwrap_or_default(),
							move |d, v| with_index(d, chosen.get_untracked(), |i| v.trim().clone_into(&mut i.name)),
						)}
						{choice(
							page,
							t!("Type"),
							kinds.into_iter().map(|k| (kind_key(k).to_owned(), kind_text(k).to_owned())).collect(),
							move |d| index(d).map(|i| kind_key(i.kind).to_owned()).unwrap_or_default(),
							move |d, v| {
								let all = column_names(d);
								with_index(
									d,
									chosen.get_untracked(),
									|i| {
										let was = columnstore(i.kind);
										i.kind = kind_of(&v);
										if columnstore(i.kind) {
											i.unique = false;
											let keys = std::mem::take(&mut i.keys).into_iter().map(|(n, _)| n);
											i.included.splice(0..0, keys);
											i.compression = Some("COLUMNSTORE".to_owned());
											i.fill_factor = 0;
											if i.kind == IndexKind::ClusteredColumnstore {
												i.included = all;
												i.filter = None;
											}
										} else if was {
											i.keys = std::mem::take(&mut i.included).into_iter().map(|n| (n, false)).collect();
											i.compression = None;
										}
										if i.kind == IndexKind::Clustered {
											i.included.clear();
											i.filter = None;
										}
									},
								);
							},
						)} <Show when=rowstore>{key_columns(page, at)}</Show>
						<Show when=move || {
							design
								.with(index)
								.is_some_and(|i| matches!(i.kind, IndexKind::Nonclustered | IndexKind::NonclusteredColumnstore))
						}>
							<div class="field key-columns">
								<span>{move || if rowstore() { t!("Included columns") } else { t!("Columns") }}</span>
								<ol>
									{move || {
										design
											.with(index)
											.map(|i| i.included)
											.unwrap_or_default()
											.into_iter()
											.enumerate()
											.map(|(n, name)| {
												let out = t!("Take {0} out", 0 = name);
												view! {
													<li>
														<span class="grow">{name}</span>
														<button
															class="icon-only"
															aria-label=out.clone()
															title=out
															disabled=move || !page.can_change.get()
															on:click=move |_| {
																design
																	.update(|d| {
																		with_index(
																			d,
																			chosen.get_untracked(),
																			|i| {
																				i.included.remove(n);
																			},
																		);
																	});
															}
														>
															{icon("x")}
														</button>
													</li>
												}
											})
											.collect_view()
									}}
								</ol>
								<Show when=move || {
									page.can_change.get()
								}>
									{pick(
										page,
										t!("Add a column…"),
										move |d| {
											index(d)
												.map(|i| i.included.into_iter().chain(i.keys.into_iter().map(|(n, _)| n)).collect())
												.unwrap_or_default()
										},
										move |d, name| with_index(d, chosen.get_untracked(), |i| i.included.push(name)),
									)}
								</Show>
							</div>
							{field(
								page,
								t!("Filter (WHERE)"),
								|_| t!("None").to_owned(),
								move |d| index(d).and_then(|i| i.filter).unwrap_or_default(),
								move |d, v| {
									let filter = Some(v.trim().to_owned()).filter(|v| !v.is_empty()).map(|v| in_brackets(&v));
									with_index(d, chosen.get_untracked(), |i| i.filter = filter);
								},
							)}
						</Show> {storage_fields(page, at)}
					</div>
					<div class="design-ticks">
						<Show when=rowstore>
							{tick(
								page,
								t!("Unique"),
								move |d| index(d).is_some_and(|i| i.unique),
								move |d, on| {
									with_index(
										d,
										chosen.get_untracked(),
										|i| {
											i.unique = on;
											i.ignore_dup_key &= on;
										},
									);
								},
							)}
							<Show when=move || {
								design.with(index).is_some_and(|i| i.unique)
							}>
								{tick(
									page,
									t!("Skip rows that are there already"),
									move |d| index(d).is_some_and(|i| i.ignore_dup_key),
									move |d, on| with_index(d, chosen.get_untracked(), |i| i.ignore_dup_key = on),
								)}
							</Show>
						</Show>
						{enabled(page, at)}
					</div>
				</Show>
			</section>
		</Show>
	}
}

/// A key: an index with its number, or a foreign key with its.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
	Index(usize),
	Foreign(usize),
}

#[component]
#[allow(clippy::too_many_lines, reason = "two lists and a form")]
pub(crate) fn Keys(page: Page, connection: ConnectionId, database: String) -> impl IntoView {
	let design = page.design;
	let first = design.with_untracked(|d| match d.now.indexes.iter().position(is_key) {
		Some(n) => Key::Index(n),
		None => Key::Foreign(0),
	});
	let chosen = RwSignal::new(first);
	let at = Signal::derive(move || match chosen.get() {
		Key::Index(n) | Key::Foreign(n) => n,
	});
	let constraint = Memo::new(move |_| {
		design.with(|d| match chosen.get() {
			Key::Index(n) => d.now.indexes.get(n).filter(|i| is_key(i)).cloned(),
			Key::Foreign(_) => None,
		})
	});
	let foreign = Memo::new(move |_| {
		design.with(|d| match chosen.get() {
			Key::Foreign(n) => d.now.foreign_keys.get(n).cloned(),
			Key::Index(_) => None,
		})
	});
	let is_constraint = Memo::new(move |_| constraint.with(Option::is_some));
	let is_foreign = Memo::new(move |_| foreign.with(Option::is_some));
	let add_key = move |primary: bool| {
		design.update(|d| {
			let clustered = d
				.now
				.indexes
				.iter()
				.any(|i| matches!(i.kind, IndexKind::Clustered | IndexKind::ClusteredColumnstore));
			let kind = if primary && !clustered {
				IndexKind::Clustered
			} else {
				IndexKind::Nonclustered
			};
			let mut key = TableIndex::new("", kind, &[], Storage::default());
			(key.unique, key.primary_key, key.unique_constraint) = (true, primary, !primary);
			d.now.indexes.push(key);
			d.from.indexes.push(None);
		});
		chosen.set(Key::Index(design.with_untracked(|d| d.now.indexes.len() - 1)));
	};
	let add_foreign = move || {
		design.update(|d| {
			d.now.foreign_keys.push(ForeignKey {
				name: String::new(),
				columns: vec![String::new()],
				referenced_schema: String::new(),
				referenced_table: String::new(),
				referenced_columns: vec![String::new()],
				on_delete: "NO_ACTION".to_owned(),
				on_update: "NO_ACTION".to_owned(),
				disabled: false,
				not_trusted: false,
				not_for_replication: false,
			});
			d.from.foreign_keys.push(None);
		});
		chosen.set(Key::Foreign(design.with_untracked(|d| d.now.foreign_keys.len() - 1)));
	};
	view! {
		<div class="design-list">
			<table class="details-table" aria-label=t!("Keys")>
				<thead>
					<tr>
						<th scope="col">{t!("Name")}</th>
						<th scope="col">{t!("Type")}</th>
						<th scope="col">{t!("Columns")}</th>
						<th scope="col">{t!("References")}</th>
						<th scope="col">{t!("On delete")}</th>
					</tr>
				</thead>
				<tbody>
					{move || {
						page
							.named
							.with(|d| {
								let keys = d
									.now
									.indexes
									.iter()
									.enumerate()
									.filter(|(_, i)| is_key(i))
									.map(|(n, i)| {
										let cells = view! {
											<td>{icon("key-round")} <strong>{i.name.clone()}</strong></td>
											<td>{if i.primary_key { t!("Primary key") } else { t!("Unique") }}</td>
											<td>
												<code>{keys_text(&i.keys)}</code>
											</td>
											<td />
											<td />
										}
											.into_any();
										(Key::Index(n), cells)
									});
								let foreign = d
									.now
									.foreign_keys
									.iter()
									.enumerate()
									.map(|(n, f)| {
										let to = if f.referenced_table.is_empty() {
											String::new()
										} else {
											format!("{}.{}", f.referenced_schema, f.referenced_table)
										};
										let cells = view! {
											<td>{icon("link")} <strong>{f.name.clone()}</strong></td>
											<td>{t!("Foreign key")}</td>
											<td>
												<code>{f.columns.join(", ")}</code>
											</td>
											<td>
												<code>{to}</code>
											</td>
											<td>{action_text(&f.on_delete)}</td>
										}
											.into_any();
										(Key::Foreign(n), cells)
									});
								keys
									.chain(foreign)
									.map(|(key, cells)| {
										part_row(move || chosen.get() == key, Callback::new(move |()| chosen.set(key)), cells)
									})
									.collect_view()
							})
					}}
				</tbody>
			</table>
			<Show when=move || page.can_change.get()>
				<div class="design-add">
					<Show when=move || page.is(|d| !d.now.indexes.iter().any(|i| i.primary_key))>
						<button on:click=move |_| add_key(true)>{icon("key-round")} {t!("Add primary key")}</button>
					</Show>
					<button on:click=move |_| add_key(false)>{icon("plus")} {t!("Add unique key")}</button>
					<button on:click=move |_| add_foreign()>{icon("link")} {t!("Add foreign key")}</button>
				</div>
			</Show>
		</div>
		<Show when=move || is_constraint.get()>
			<section class="design-form" aria-label=t!("Properties of the key")>
				<header>
					<h2>{move || page.named.with(|d| d.now.indexes.get(at.get()).map(|i| i.name.clone()))}</h2>
					{remove_button(page, t!("Remove key"), move || remove_index(page, at.get_untracked()))}
				</header>
				<div class="design-fields">
					{field(
						page,
						t!("Name"),
						move |d| d.now.indexes.get(at.get()).map(|i| i.name.clone()).unwrap_or_default(),
						move |d| d.now.indexes.get(at.get()).map(|i| i.name.clone()).unwrap_or_default(),
						move |d, v| with_index(d, at.get_untracked(), |i| v.trim().clone_into(&mut i.name)),
					)}
					{choice(
						page,
						t!("Type"),
						[IndexKind::Clustered, IndexKind::Nonclustered]
							.into_iter()
							.map(|k| (kind_key(k).to_owned(), kind_text(k).to_owned()))
							.collect(),
						move |d| d.now.indexes.get(at.get()).map(|i| kind_key(i.kind).to_owned()).unwrap_or_default(),
						move |d, v| with_index(d, at.get_untracked(), |i| i.kind = kind_of(&v)),
					)} {key_columns(page, at)} {storage_fields(page, at)}
				</div>
				<div class="design-ticks">{enabled(page, at)}</div>
			</section>
		</Show>
		<Show when=move || is_foreign.get()>
			<ForeignForm page=page at=at key=foreign connection=connection database=database.clone() />
		</Show>
		<Show when=move || page.is(|d| !d.references.is_empty())>
			<section class="design-list design-references">
				<h2>
					{move || {
						page
							.design
							.with(|d| d.was.as_ref().map(|t| t!("Tables that reference {0}", 0 = format!("{}.{}", t.schema, t.name))))
					}}
				</h2>
				<table class="details-table" aria-label=t!("Tables that reference this one")>
					<thead>
						<tr>
							<th scope="col">{t!("Name")}</th>
							<th scope="col">{t!("Table")}</th>
							<th scope="col">{t!("Columns")}</th>
							<th scope="col">{t!("On delete")}</th>
						</tr>
					</thead>
					<tbody>
						{move || {
							page
								.design
								.with(|d| {
									d.references
										.iter()
										.map(|r| {
											view! {
												<tr>
													<td>{icon("link")} <strong>{r.key.name.clone()}</strong></td>
													<td>
														<code>{format!("{}.{}", r.schema, r.table)}</code>
													</td>
													<td>
														<code>{r.key.columns.join(", ")}</code>
													</td>
													<td>{action_text(&r.key.on_delete)}</td>
												</tr>
											}
										})
										.collect_view()
								})
						}}
					</tbody>
				</table>
			</section>
		</Show>
	}
}

/// A foreign key: a table, and for each column here one there.
#[component]
#[allow(clippy::too_many_lines, reason = "one form")]
fn ForeignForm(
	page: Page,
	at: Signal<usize>,
	key: Memo<Option<ForeignKey>>,
	connection: ConnectionId,
	database: String,
) -> impl IntoView {
	let api = use_link();
	let design = page.design;
	let database = StoredValue::new(database);
	let change = move |act: &dyn Fn(&mut ForeignKey)| {
		design.update(|d| {
			if let Some(f) = d.now.foreign_keys.get_mut(at.get_untracked()) {
				act(f);
			}
		});
	};
	let target = Memo::new(move |_| {
		key.with(|k| {
			k.as_ref()
				.filter(|f| !f.referenced_table.is_empty())
				.map(|f| (f.referenced_schema.clone(), f.referenced_table.clone()))
		})
	});
	// The columns there, read once for each table.
	Effect::new(move |_| {
		let Some((schema, name)) = target.get() else { return };
		if page
			.others
			.with_untracked(|o| o.iter().any(|t| t.schema == schema && t.name == name))
		{
			return;
		}
		spawn_local(async move {
			let node = ObjectRef {
				database: Some(database.get_value()),
				schema: Some(schema.clone()),
				name: Some(name.clone()),
				..ObjectRef::server().with_kind(ObjectKind::Table)
			};
			if let Ok(Reply::TableDefinition(Some(t))) = api.call(ExplorerCall::TableDefinition { connection, node }).await {
				let keys = t.indexes.iter().find(|i| i.primary_key);
				let other = Other {
					columns: t.columns.iter().map(|c| c.name.clone()).collect(),
					key: keys
						.map(|i| i.keys.iter().map(|(n, _)| n.clone()).collect())
						.unwrap_or_default(),
					schema,
					name,
				};
				let _ = page.others.try_update(|o| o.push(other));
			}
		});
	});
	let itself = move |schema: &str, name: &str| {
		design.with(|d| d.was.as_ref().is_some_and(|t| t.schema == schema && t.name == name))
	};
	let there = Memo::new(move |_| {
		let (schema, name) = target.get()?;
		// Its own columns are the ones on this page.
		if itself(&schema, &name) {
			let key = design.with(|d| {
				let key = d.now.indexes.iter().find(|i| i.primary_key);
				key
					.map(|i| i.keys.iter().map(|(n, _)| n.clone()).collect())
					.unwrap_or_default()
			});
			return Some((design.with(column_names), key));
		}
		page.others.with(|o| {
			o.iter()
				.find(|t| t.schema == schema && t.name == name)
				.map(|t| (t.columns.clone(), t.key.clone()))
		})
	});
	// A table just picked: its key is what is meant, most of the time.
	Effect::new(move |_| {
		let Some((_, keys)) = there.get() else { return };
		let empty = key.with_untracked(|k| {
			k.as_ref()
				.is_some_and(|f| f.referenced_columns.iter().all(String::is_empty))
		});
		if empty && !keys.is_empty() {
			change(&|f| {
				f.columns.resize(keys.len(), String::new());
				f.referenced_columns.clone_from(&keys);
			});
		}
	});
	let free = move || page.can_change.get();
	let pairs = move || {
		key.with(|k| {
			k.as_ref()
				.map(|f| {
					f.columns
						.iter()
						.cloned()
						.zip(f.referenced_columns.iter().cloned())
						.collect::<Vec<_>>()
				})
				.unwrap_or_default()
		})
	};
	let options = |names: Vec<String>, now: String| {
		let missing = !names.contains(&now);
		view! {
			{missing
				.then(|| {
					view! {
						<option value=now.clone() selected=true>
							{now.clone()}
						</option>
					}
				})}
			{names
				.into_iter()
				.map(|n| {
					let me = n == now;
					view! {
						<option value=n.clone() selected=me>
							{n.clone()}
						</option>
					}
				})
				.collect_view()}
		}
	};
	let get = move |d: &TableDesign, read: fn(&ForeignKey) -> String| {
		d.now.foreign_keys.get(at.get()).map(read).unwrap_or_default()
	};
	let set = move |d: &mut TableDesign, act: &dyn Fn(&mut ForeignKey)| {
		if let Some(f) = d.now.foreign_keys.get_mut(at.get_untracked()) {
			act(f);
		}
	};
	view! {
		<section class="design-form" aria-label=t!("Properties of the key")>
			<header>
				<h2>{move || page.named.with(|d| get(d, |f| f.name.clone()))}</h2>
				{remove_button(
					page,
					t!("Remove key"),
					move || {
						design
							.update(|d| {
								let at = at.get_untracked();
								if at < d.now.foreign_keys.len() {
									d.now.foreign_keys.remove(at);
									d.from.foreign_keys.remove(at);
								}
							});
					},
				)}
			</header>
			<div class="design-fields">
				{field(
					page,
					t!("Name"),
					move |d| get(d, |f| f.name.clone()),
					move |d| get(d, |f| f.name.clone()),
					move |d, v| set(d, &|f| v.trim().clone_into(&mut f.name)),
				)}
				<label>
					{t!("Referenced table")}
					<select
						disabled=move || !free()
						on:change=move |ev| {
							let value = event_target_value(&ev);
							let (schema, name) = value.split_once('\u{1f}').unwrap_or_default();
							change(
								&|f| {
									schema.clone_into(&mut f.referenced_schema);
									name.clone_into(&mut f.referenced_table);
									f.referenced_columns.fill(String::new());
								},
							);
						}
					>
						<option value="">{t!("Pick a table…")}</option>
						{move || {
							let now = target.get();
							page
								.form
								.with(|f| f.tables.clone())
								.into_iter()
								.map(|t| {
									let me = now.as_ref() == Some(&t);
									view! {
										<option value=format!("{}\u{1f}{}", t.0, t.1) selected=me>
											{format!("{}.{}", t.0, t.1)}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
				{choice(
					page,
					t!("On delete"),
					actions(),
					move |d| get(d, |f| f.on_delete.clone()),
					move |d, v| set(d, &|f| f.on_delete.clone_from(&v)),
				)}
				{choice(
					page,
					t!("On update"),
					actions(),
					move |d| get(d, |f| f.on_update.clone()),
					move |d, v| set(d, &|f| f.on_update.clone_from(&v)),
				)}
				{move || {
					let mine = design.with(column_names);
					let theirs = there.get().map(|(c, _)| c).unwrap_or_default();
					let all = pairs();
					let only = all.len() == 1;
					all
						.into_iter()
						.enumerate()
						.map(|(n, (here, away))| {
							view! {
								<div class="design-pair" role="group" aria-label=t!("Column {0} of the key", 0 = n + 1)>
									<label>
										{t!("Column in this table")}
										<select
											disabled=!free()
											on:change=move |ev| {
												let v = event_target_value(&ev);
												change(&|f| f.columns[n].clone_from(&v));
											}
										>
											{options(mine.clone(), here)}
										</select>
									</label>
									<label>
										{t!("Referenced column")}
										<select
											disabled=!free()
											on:change=move |ev| {
												let v = event_target_value(&ev);
												change(&|f| f.referenced_columns[n].clone_from(&v));
											}
										>
											{options(theirs.clone(), away)}
										</select>
									</label>
									<button
										class="icon-only"
										aria-label=t!("Take column {0} out", 0 = n + 1)
										disabled=only || !free()
										on:click=move |_| {
											change(
												&|f| {
													f.columns.remove(n);
													f.referenced_columns.remove(n);
												},
											);
										}
									>
										{icon("x")}
									</button>
								</div>
							}
						})
						.collect_view()
				}} <Show when=free>
					<button
						class="flat"
						on:click=move |_| {
							change(
								&|f| {
									f.columns.push(String::new());
									f.referenced_columns.push(String::new());
								},
							);
						}
					>
						{icon("plus")}
						{t!("Another column")}
					</button>
				</Show>
			</div>
			<div class="design-ticks">
				{tick(
					page,
					t!("Enforce this key"),
					move |d| d.now.foreign_keys.get(at.get()).is_some_and(|f| !f.disabled),
					move |d, on| set(d, &|f| (f.disabled, f.not_trusted) = (!on, !on)),
				)}
				{tick(
					page,
					t!("Check the rows that already exist"),
					move |d| d.now.foreign_keys.get(at.get()).is_some_and(|f| !f.not_trusted),
					move |d, on| set(d, &|f| f.not_trusted = !on || f.disabled),
				)}
			</div>
		</section>
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "two lists and a form")]
pub(crate) fn Checks(page: Page) -> impl IntoView {
	let design = page.design;
	let chosen = RwSignal::new(0_usize);
	let there = Memo::new(move |_| design.with(|d| chosen.get() < d.now.checks.len()));
	let get = move |d: &TableDesign, read: fn(&CheckConstraint) -> String| {
		d.now.checks.get(chosen.get()).map(read).unwrap_or_default()
	};
	let set = move |d: &mut TableDesign, act: &dyn Fn(&mut CheckConstraint)| {
		if let Some(c) = d.now.checks.get_mut(chosen.get_untracked()) {
			act(c);
		}
	};
	let add = move || {
		chosen.set(design.with_untracked(|d| d.now.checks.len()));
		design.update(|d| {
			d.now.checks.push(CheckConstraint {
				name: String::new(),
				definition: String::new(),
				disabled: false,
				not_trusted: false,
				not_for_replication: false,
			});
			d.from.checks.push(None);
		});
	};
	view! {
		<div class="design-list">
			<table class="details-table" aria-label=t!("Checks")>
				<thead>
					<tr>
						<th scope="col">{t!("Name")}</th>
						<th scope="col">{t!("Condition")}</th>
						<th scope="col">{t!("State")}</th>
					</tr>
				</thead>
				<tbody>
					{move || {
						page
							.named
							.with(|d| {
								d.now
									.checks
									.iter()
									.enumerate()
									.map(|(n, c)| {
										let cells = view! {
											<td>{icon("shield-check")} <strong>{c.name.clone()}</strong></td>
											<td>
												<code>{c.definition.clone()}</code>
											</td>
											<td>{if c.disabled { t!("Disabled") } else { t!("Enabled") }}</td>
										}
											.into_any();
										part_row(move || chosen.get() == n, Callback::new(move |()| chosen.set(n)), cells)
									})
									.collect_view()
							})
					}}
				</tbody>
			</table>
			<Show when=move || page.can_change.get()>
				<div class="design-add">
					<button on:click=move |_| add()>{icon("plus")} {t!("Add check")}</button>
				</div>
			</Show>
		</div>
		<Show when=move || there.get()>
			<section class="design-form" aria-label=t!("Properties of the check")>
				<header>
					<h2>{move || page.named.with(|d| get(d, |c| c.name.clone()))}</h2>
					{remove_button(
						page,
						t!("Remove check"),
						move || {
							design
								.update(|d| {
									let at = chosen.get_untracked();
									if at < d.now.checks.len() {
										d.now.checks.remove(at);
										d.from.checks.remove(at);
									}
								});
						},
					)}
				</header>
				<div class="design-fields">
					{field(
						page,
						t!("Name"),
						move |d| get(d, |c| c.name.clone()),
						move |d| get(d, |c| c.name.clone()),
						move |d, v| set(d, &|c| v.trim().clone_into(&mut c.name)),
					)}
					{field(
						page,
						t!("Condition"),
						|_| "Quantity > 0".to_owned(),
						move |d| get(d, |c| c.definition.clone()),
						move |d, v| {
							let text = if v.trim().is_empty() { String::new() } else { in_brackets(&v) };
							set(d, &|c| c.definition.clone_from(&text));
						},
					)}
				</div>
				<div class="design-ticks">
					{tick(
						page,
						t!("Enforce this check"),
						move |d| d.now.checks.get(chosen.get()).is_some_and(|c| !c.disabled),
						move |d, on| set(d, &|c| (c.disabled, c.not_trusted) = (!on, !on)),
					)}
					{tick(
						page,
						t!("Check the rows that already exist"),
						move |d| d.now.checks.get(chosen.get()).is_some_and(|c| !c.not_trusted),
						move |d, on| set(d, &|c| c.not_trusted = !on || c.disabled),
					)}
				</div>
			</section>
		</Show>
		<Show when=move || page.is(|d| d.now.columns.iter().any(|c| c.default.is_some()))>
			<section class="design-list design-references">
				<h2>{t!("Defaults")}</h2>
				<p class="hint">{t!("A default is changed at its column.")}</p>
				<table class="details-table" aria-label=t!("Defaults")>
					<thead>
						<tr>
							<th scope="col">{t!("Name")}</th>
							<th scope="col">{t!("Column")}</th>
							<th scope="col">{t!("Value")}</th>
						</tr>
					</thead>
					<tbody>
						{move || {
							page
								.named
								.with(|d| {
									d.now
										.columns
										.iter()
										.filter_map(|c| c.default.as_ref().map(|(name, value)| (c, name, value)))
										.map(|(c, name, value)| {
											view! {
												<tr>
													<td>{name.clone()}</td>
													<td>{c.name.clone()}</td>
													<td>
														<code>{value.clone()}</code>
													</td>
												</tr>
											}
										})
										.collect_view()
								})
						}}
					</tbody>
				</table>
			</section>
		</Show>
	}
}
