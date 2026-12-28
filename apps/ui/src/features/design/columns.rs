//! The table designer's columns: a grid to type in, and below it everything about the chosen column.

use std::collections::BTreeMap;

use leptos::prelude::*;
use ssmw_domain::design::{TYPES, TableDesign, TypeSize, in_brackets, type_size};
use ssmw_domain::metadata::TableColumn;
use ssmw_ui_kit::{icon, known};
use wasm_bindgen::JsCast as _;

use super::table::{Page, field, tick};

fn column(d: &TableDesign, at: usize) -> Option<&TableColumn> {
	d.now.columns.get(at)
}

fn from_column<T: Default>(d: &TableDesign, at: usize, get: impl Fn(&TableColumn) -> T) -> T {
	column(d, at).map(get).unwrap_or_default()
}

fn change(d: &mut TableDesign, at: usize, set: impl FnOnce(&mut TableColumn)) {
	if let Some(c) = d.now.columns.get_mut(at) {
		set(c);
	}
}

fn some(text: &str) -> Option<String> {
	Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

fn default_text(c: &TableColumn) -> String {
	c.default.as_ref().map(|(_, value)| value.clone()).unwrap_or_default()
}

fn set_default(c: &mut TableColumn, text: &str) {
	c.default = some(text).map(|value| {
		// Its name stays when only the value changes.
		let name = c.default.take().map(|(name, _)| name).unwrap_or_default();
		(name, in_brackets(&value))
	});
}

/// The arrows go to the same field of the row above or below. A field with a list keeps them for its list.
fn grid_keys(ev: &leptos::ev::KeyboardEvent) {
	let down = match ev.key().as_str() {
		"ArrowDown" => true,
		"ArrowUp" => false,
		_ => return,
	};
	let Some(input) = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else {
		return;
	};
	if input.has_attribute("list") {
		return;
	}
	let cell = input.closest("td").ok().flatten();
	let place = cell
		.as_ref()
		.and_then(|c| c.dyn_ref::<web_sys::HtmlTableCellElement>())
		.map(web_sys::HtmlTableCellElement::cell_index);
	let row = cell.and_then(|c| c.parent_element());
	let row = if down {
		row.and_then(|r| r.next_element_sibling())
	} else {
		row.and_then(|r| r.previous_element_sibling())
	};
	if let (Some(row), Some(place)) = (row, place)
		&& let Ok(Some(input)) = row.query_selector(&format!("td:nth-child({}) input", place + 1))
	{
		ev.prevent_default();
		ssmw_ui_kit::refocus(input.dyn_into().ok());
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one grid and its form")]
pub(crate) fn Columns(page: Page) -> impl IntoView {
	let design = page.design;
	let chosen = RwSignal::new(0_usize);
	let wrong = page.wrong;
	let fixed = move || !page.can_change.get();
	let set_type = move |at: usize, text: String| {
		let types = page.form.with_untracked(|f| f.types.clone());
		let result = design.try_update(|d| d.now.columns.get_mut(at).map(|c| c.set_type(&text, &types)));
		wrong.update(|w| match result.flatten() {
			Some(Err(why)) => {
				w.insert(at, (text, why));
			}
			_ => {
				w.remove(&at);
			}
		});
	};
	let grid = NodeRef::<leptos::html::Table>::new();
	let add = move |name: String| {
		let at = design.with_untracked(|d| d.now.columns.len());
		design.update(|d| d.add_column(TableColumn::plain(name.trim(), "nvarchar(50)")));
		chosen.set(at);
		// The type is what comes next.
		request_animation_frame(move || {
			let input = grid.get_untracked().and_then(|g| {
				let row = format!("tbody tr:nth-child({}) td:nth-child(3) input", at + 1);
				g.query_selector(&row).ok().flatten()
			});
			ssmw_ui_kit::refocus(input.and_then(|i| i.dyn_into().ok()));
		});
	};
	let remove = move || {
		let at = chosen.get_untracked();
		let mut went = Vec::new();
		design.update(|d| went = d.remove_column(at));
		wrong.update(BTreeMap::clear);
		chosen.set(at.min(design.with_untracked(|d| d.now.columns.len().saturating_sub(1))));
		if !went.is_empty() {
			crate::notices::tell(
				crate::notices::Kind::Ok,
				t!("These need the column and go with it"),
				&went.join(", "),
			);
		}
	};
	let shift = move |down: bool| {
		let at = chosen.get_untracked();
		let to = if down { at + 1 } else { at.wrapping_sub(1) };
		if design.with_untracked(|d| to < d.now.columns.len()) {
			design.update(|d| d.move_column(at, to));
			wrong.update(BTreeMap::clear);
			chosen.set(to);
		}
	};
	let row = move |at: usize| {
		let is_new = move || page.is(|d| d.was.is_some() && d.from.columns.get(at).is_some_and(Option::is_none));
		let computed = move || page.is(|d| from_column(d, at, |c| c.computed.is_some()));
		let n = at + 1;
		view! {
			<tr class:selected=move || chosen.get() == at on:focusin=move |_| chosen.set(at) on:click=move |_| chosen.set(at)>
				<td class="gutter-mark">
					{move || {
						if page.is(|d| d.in_key(at)) {
							view! { <span title=t!("Primary key")>{icon("key-round")}</span> }.into_any()
						} else if is_new() {
							view! { <span title=t!("New")>{icon("plus")}</span> }.into_any()
						} else {
							().into_any()
						}
					}}
				</td>
				<td class="name">
					<input
						class="cell-input"
						aria-label=t!("Name of column {0}", 0 = n)
						spellcheck="false"
						readonly=fixed
						prop:value=move || page.text(|d| from_column(d, at, |c| c.name.clone()))
						on:change=move |ev| design.update(|d| d.rename_column(at, event_target_value(&ev).trim()))
					/>
				</td>
				<td class="type">
					<input
						class="cell-input"
						class:invalid=move || wrong.with(|w| w.contains_key(&at))
						aria-label=t!("Type of column {0}", 0 = n)
						aria-invalid=move || wrong.with(|w| w.contains_key(&at)).to_string()
						title=move || wrong.with(|w| w.get(&at).map(|(_, why)| known(why)))
						list="design-types"
						spellcheck="false"
						readonly=move || fixed() || computed()
						prop:value=move || {
							wrong
								.with(|w| w.get(&at).map(|(text, _)| text.clone()))
								.unwrap_or_else(|| page.text(|d| from_column(d, at, TableColumn::type_text)))
						}
						on:change=move |ev| set_type(at, event_target_value(&ev))
					/>
				</td>
				<td class="nulls">
					<input
						type="checkbox"
						aria-label=t!("Column {0} allows nulls", 0 = n)
						disabled=move || fixed() || page.is(|d| d.in_key(at) || from_column(d, at, |c| c.identity.is_some()))
						prop:checked=move || page.is(|d| from_column(d, at, |c| c.nullable))
						on:change=move |ev| design.update(|d| change(d, at, |c| c.nullable = event_target_checked(&ev)))
					/>
				</td>
				<td class="default">
					{move || {
						let shown = page
							.design
							.with(|d| {
								let c = column(d, at)?;
								match (&c.computed, &c.identity) {
									(Some(formula), _) => Some(format!("= {formula}")),
									(None, Some((seed, step))) => Some(format!("IDENTITY({seed}, {step})")),
									_ => None,
								}
							});
						match shown {
							Some(text) => view! { <code>{text}</code> }.into_any(),
							None => {
								view! {
									<input
										class="cell-input"
										aria-label=t!("Default of column {0}", 0 = n)
										spellcheck="false"
										readonly=fixed
										prop:value=move || page.text(|d| from_column(d, at, default_text))
										on:change=move |ev| {
											design.update(|d| change(d, at, |c| set_default(c, &event_target_value(&ev))));
										}
									/>
								}
									.into_any()
							}
						}
					}}
				</td>
				<td class="description">
					<input
						class="cell-input"
						aria-label=t!("Description of column {0}", 0 = n)
						readonly=fixed
						prop:value=move || page.text(|d| from_column(d, at, |c| c.description.clone().unwrap_or_default()))
						on:change=move |ev| {
							design.update(|d| change(d, at, |c| c.description = some(&event_target_value(&ev))));
						}
					/>
				</td>
			</tr>
		}
	};
	view! {
		<datalist id="design-types">
			{TYPES
				.iter()
				.map(|(name, size)| {
					let text = match size {
						TypeSize::Length(..) => format!("{name}(50)"),
						TypeSize::Decimal => format!("{name}(18, 2)"),
						_ => (*name).to_owned(),
					};
					view! { <option value=text /> }
				})
				.collect_view()}
			{move || {
				page
					.form
					.with(|f| {
						f.types.iter().map(|t| view! { <option value=format!("{}.{}", t.schema, t.name) /> }).collect_view()
					})
			}}
		</datalist>
		<div class="design-list">
			<table
				class="details-table design-grid"
				node_ref=grid
				aria-label=t!("Columns")
				on:keydown=move |ev| grid_keys(&ev)
			>
				<thead>
					<tr>
						<td />
						<th scope="col">{t!("Column name")}</th>
						<th scope="col">{t!("Data type")}</th>
						<th scope="col">{t!("Allow nulls")}</th>
						<th scope="col">{t!("Default")}</th>
						<th scope="col">{t!("Description")}</th>
					</tr>
				</thead>
				<tbody>
					<For each=move || 0..design.with(|d| d.now.columns.len()) key=|at| *at let(at)>
						{row(at)}
					</For>
				</tbody>
				<Show when=move || page.can_change.get()>
					<tfoot>
						<tr>
							<td class="gutter-mark">{icon("plus")}</td>
							<td colspan="5">
								<input
									class="cell-input"
									aria-label=t!("New column")
									placeholder=t!("Type a name to add a column")
									spellcheck="false"
									on:change=move |ev| {
										let name = event_target_value(&ev);
										if !name.trim().is_empty() {
											event_target::<web_sys::HtmlInputElement>(&ev).set_value("");
											add(name);
										}
									}
								/>
							</td>
						</tr>
					</tfoot>
				</Show>
			</table>
		</div>
		<Show when=move || page.is(|d| !d.now.columns.is_empty())>
			<ColumnForm page=page chosen=chosen set_type=Callback::new(move |(at, text)| set_type(at, text))>
				<Show when=move || page.can_change.get()>
					<div class="design-actions">
						<Show when=move || page.is(|d| d.was.is_none() && d.now.columns.len() > 1)>
							<button class="icon-only" title=t!("Move up") aria-label=t!("Move up") on:click=move |_| shift(false)>
								{icon("arrow-up")}
							</button>
							<button class="icon-only" title=t!("Move down") aria-label=t!("Move down") on:click=move |_| shift(true)>
								{icon("arrow-down")}
							</button>
						</Show>
						<button class="flat" on:click=move |_| remove()>
							{icon("trash-2")}
							{t!("Remove column")}
						</button>
					</div>
				</Show>
			</ColumnForm>
		</Show>
	}
}

/// What is inside the brackets of a type.
fn size_text(c: &TableColumn) -> String {
	let text = c.type_text();
	text
		.split_once('(')
		.map(|(_, size)| size.trim_end_matches(')').to_owned())
		.unwrap_or_default()
}

/// Everything about the chosen column.
#[component]
#[allow(clippy::too_many_lines, reason = "one form")]
fn ColumnForm(
	page: Page,
	chosen: RwSignal<usize>,
	set_type: Callback<(usize, String)>,
	children: ChildrenFn,
) -> impl IntoView {
	let design = page.design;
	// `get` and `set` work on the chosen one, whichever it is.
	let at = move || chosen.get();
	let now = move || chosen.get_untracked();
	let fixed = move || !page.can_change.get();
	let base = move || {
		page.text(|d| {
			from_column(d, at(), |c| {
				if c.user_type {
					c.type_text()
				} else {
					c.type_name.clone()
				}
			})
		})
	};
	let sized = move || {
		page.design.with(|d| {
			column(d, at())
				.filter(|c| !c.user_type)
				.and_then(|c| type_size(&c.type_name))
				.is_some_and(|s| s != TypeSize::None && s != TypeSize::Float)
		})
	};
	let computed = move || page.is(|d| from_column(d, at(), |c| c.computed.is_some()));
	// Identity is there from the start or not at all.
	let is_old = move || page.is(|d| d.from.columns.get(at()).is_some_and(Option::is_some));
	let types = move || {
		let mut list: Vec<(String, String)> = TYPES
			.iter()
			.map(|(name, _)| if *name == "rowversion" { "timestamp" } else { name })
			.map(|key| {
				(
					key.to_owned(),
					if key == "timestamp" {
						"rowversion".to_owned()
					} else {
						key.to_owned()
					},
				)
			})
			.collect();
		page.form.with(|f| {
			list.extend(
				f.types
					.iter()
					.map(|t| format!("{}.{}", t.schema, t.name))
					.map(|t| (t.clone(), t)),
			);
		});
		// One SSMW doesn't offer (a CLR type) still shows.
		let base = base();
		if !list.iter().any(|(key, _)| *key == base) {
			list.push((base.clone(), base));
		}
		list
	};
	view! {
		<section class="design-form" aria-label=t!("Properties of the column")>
			<header>
				<h2>{move || t!("{0} properties", 0 = page.text(|d| from_column(d, at(), |c| c.name.clone())))}</h2>
				{children()}
			</header>
			<div class="design-fields">
				{field(
					page,
					t!("Column name"),
					|_| String::new(),
					move |d| from_column(d, at(), |c| c.name.clone()),
					move |d, v| d.rename_column(now(), v.trim()),
				)}
				<label>
					{t!("Data type")}
					<select
						disabled=move || fixed() || computed()
						on:change=move |ev| set_type.run((now(), event_target_value(&ev)))
					>
						{move || {
							let base = base();
							types()
								.into_iter()
								.map(|(key, text)| {
									let me = key == base;
									view! {
										<option value=key selected=me>
											{text}
										</option>
									}
								})
								.collect_view()
						}}
					</select>
				</label>
				<label>
					{t!("Length")}
					<input
						readonly=fixed
						disabled=move || !sized() || computed()
						spellcheck="false"
						prop:value=move || page.text(|d| if sized() { from_column(d, at(), size_text) } else { String::new() })
						on:change=move |ev| {
							let size = event_target_value(&ev);
							let name = design.with_untracked(|d| from_column(d, now(), |c| c.type_name.clone()));
							let text = if size.trim().is_empty() { name } else { format!("{name}({size})") };
							set_type.run((now(), text));
						}
					/>
				</label>
				{field(
					page,
					t!("Default value"),
					|_| t!("None").to_owned(),
					move |d| from_column(d, at(), default_text),
					move |d, v| change(d, now(), |c| set_default(c, &v)),
				)}
				{field(
					page,
					t!("Computed formula"),
					|_| t!("None").to_owned(),
					move |d| from_column(d, at(), |c| c.computed.clone().unwrap_or_default()),
					move |d, v| {
						change(
							d,
							now(),
							|c| {
								c.computed = some(&v).map(|v| in_brackets(&v));
								if c.computed.is_some() {
									c.default = None;
									c.identity = None;
									(c.sparse, c.rowguidcol, c.mask) = (false, false, None);
								} else {
									c.persisted = false;
								}
							},
						);
					},
				)}
				{field(
					page,
					t!("Collation"),
					|_| t!("Database default").to_owned(),
					move |d| from_column(d, at(), |c| c.collation.clone().unwrap_or_default()),
					move |d, v| {
						let name: String = v.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
						change(d, now(), |c| c.collation = some(&name));
					},
				)}
				{field(
					page,
					t!("Description"),
					|_| t!("None").to_owned(),
					move |d| from_column(d, at(), |c| c.description.clone().unwrap_or_default()),
					move |d, v| change(d, now(), |c| c.description = some(&v)),
				)} <Show when=move || page.is(|d| from_column(d, at(), |c| c.identity.is_some()))>
					<label>
						{t!("Identity: first value and step")}
						<input
							disabled=is_old
							readonly=fixed
							prop:value=move || {
								page
									.text(|d| {
										from_column(d, at(), |c| c.identity.as_ref().map(|(a, b)| format!("{a}, {b}")).unwrap_or_default())
									})
							}
							on:change=move |ev| {
								let text = event_target_value(&ev);
								let (a, b) = text.split_once(',').unwrap_or((&text, "1"));
								let number = |t: &str| t.trim().parse::<i128>().map_or_else(|_| "1".to_owned(), |n| n.to_string());
								let both = (number(a), number(b));
								design.update(|d| change(d, now(), |c| c.identity = Some(both)));
							}
						/>
					</label>
				</Show>
			</div>
			<div class="design-ticks">
				{tick(
					page,
					t!("Allow nulls"),
					move |d| from_column(d, at(), |c| c.nullable),
					move |d, on| {
						if !on || !d.in_key(now()) {
							change(d, now(), |c| c.nullable = on);
						}
					},
				)} {tick(page, t!("Primary key"), move |d| d.in_key(at()), move |d, on| d.set_in_key(now(), on))}
				{tick(page, t!("Unique"), move |d| d.is_unique(at()), move |d, on| d.set_unique(now(), on))}
				<label class="check" title=move || is_old().then(|| t!("Only a new column can become an identity."))>
					<input
						type="checkbox"
						disabled=move || fixed() || is_old() || computed()
						prop:checked=move || page.is(|d| from_column(d, at(), |c| c.identity.is_some()))
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							design
								.update(|d| {
									change(
										d,
										now(),
										|c| {
											c.identity = on.then(|| ("1".to_owned(), "1".to_owned()));
											if on {
												c.nullable = false;
												c.default = None;
											}
										},
									);
								});
						}
					/>
					{t!("Identity")}
				</label>
				<Show
					when=computed
					fallback=move || {
						view! {
							{tick(
								page,
								"SPARSE",
								move |d| from_column(d, at(), |c| c.sparse),
								move |d, on| change(d, now(), |c| c.sparse = on),
							)}
							{tick(
								page,
								"ROWGUIDCOL",
								move |d| from_column(d, at(), |c| c.rowguidcol),
								move |d, on| change(d, now(), |c| c.rowguidcol = on),
							)}
						}
					}
				>
					{tick(
						page,
						t!("Stored (PERSISTED)"),
						move |d| from_column(d, at(), |c| c.persisted),
						move |d, on| change(d, now(), |c| c.persisted = on),
					)}
				</Show>
			</div>
		</section>
	}
}
