//! Data Masking (a database's Security → Data Masking…): the masked columns and their functions, masks to add,
//! change or take off, and who sees through them (`UNMASK`). Changes run as one script in a query window in the
//! database. SSMS has no page for this; SSMW keeps it next to the other security pages.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::data_security::{
	ColumnKind, MaskChange, MaskFunction, MaskableColumn, MaskingChange, MaskingForm, UnmaskChange, UnmaskGrant,
	UnmaskScope,
};
use ssmw_domain::identity::{Permission, Role};
use ssmw_protocol::{ConnectionId, Reply, SecurityCall};
use ssmw_scripting::data_security::masking_script;
use ssmw_ui_kit::{icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn masking_title(database: &str) -> String {
	t!("Data Masking · {0}", 0 = database)
}

/// A masked column as edited: which function, and its arguments as typed.
#[derive(Debug, Clone, PartialEq)]
struct MaskRow {
	column: MaskableColumn,
	/// SQL Server's function now (`None`: not masked yet).
	original: Option<String>,
	/// `none` (no mask), `default`, `email`, `partial`, `random`, `datetime`.
	function: String,
	prefix: String,
	padding: String,
	suffix: String,
	low: String,
	high: String,
	part: String,
}

impl MaskRow {
	fn new(column: MaskableColumn, original: Option<String>) -> Self {
		let mut row = Self {
			column,
			original: original.clone(),
			function: "default".into(),
			prefix: "0".into(),
			padding: "xxxx".into(),
			suffix: "0".into(),
			low: "0".into(),
			high: "100".into(),
			part: "Y".into(),
		};
		match original.as_deref().map(MaskFunction::parse) {
			// One SSMW doesn't know: kept as it is unless another is picked.
			Some(None) => "unknown".clone_into(&mut row.function),
			Some(Some(MaskFunction::Default)) | None => {}
			Some(Some(MaskFunction::Email)) => "email".clone_into(&mut row.function),
			Some(Some(MaskFunction::Partial {
				prefix,
				padding,
				suffix,
			})) => {
				row.function = "partial".into();
				row.prefix = prefix.to_string();
				row.padding = padding;
				row.suffix = suffix.to_string();
			}
			Some(Some(MaskFunction::Random { low, high })) => {
				row.function = "random".into();
				row.low = low;
				row.high = high;
			}
			Some(Some(MaskFunction::Datetime(part))) => {
				row.function = "datetime".into();
				row.part = part.to_string();
			}
		}
		row
	}

	/// The function as edited (`None`: no mask); `Err`: a number that isn't one.
	fn function(&self) -> Result<Option<MaskFunction>, String> {
		let number = |text: &str| {
			text
				.trim()
				.parse::<u32>()
				.map_err(|_| t!("partial() takes whole numbers.").to_owned())
		};
		Ok(Some(match self.function.as_str() {
			"none" => return Ok(None),
			"email" => MaskFunction::Email,
			"partial" => MaskFunction::Partial {
				prefix: number(&self.prefix)?,
				padding: self.padding.clone(),
				suffix: number(&self.suffix)?,
			},
			"random" => MaskFunction::Random {
				low: self.low.clone(),
				high: self.high.clone(),
			},
			"datetime" => MaskFunction::Datetime(self.part.chars().next().unwrap_or('Y')),
			_ => MaskFunction::Default,
		}))
	}

	/// What it changes (`None`: nothing).
	fn change(&self) -> Option<MaskChange> {
		if self.function == "unknown" {
			return None;
		}
		let function = self.function().ok()?;
		let same = match (&function, self.original.as_deref()) {
			(None, None) => true,
			(Some(f), Some(now)) => MaskFunction::parse(now).as_ref() == Some(f),
			_ => false,
		};
		(!same).then(|| MaskChange {
			schema: self.column.schema.clone(),
			table: self.column.table.clone(),
			column: self.column.column.clone(),
			function,
			masked: self.original.is_some(),
		})
	}

	fn label(&self) -> String {
		format!("{}.{}.{}", self.column.schema, self.column.table, self.column.column)
	}
}

/// An `UNMASK` grant as edited.
#[derive(Debug, Clone, PartialEq)]
struct GrantRow {
	grant: UnmaskGrant,
	/// Already granted (else one to add).
	existing: bool,
	revoke: bool,
}

fn scope_text(scope: &UnmaskScope) -> String {
	match scope {
		UnmaskScope::Database => t!("the whole database").to_owned(),
		UnmaskScope::Schema(s) => t!("schema {0}", 0 = s),
		UnmaskScope::Table { schema, table } => format!("{schema}.{table}"),
		UnmaskScope::Column { schema, table, column } => format!("{schema}.{table}.{column}"),
	}
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn MaskingView(connection: ConnectionId, database: String) -> impl IntoView {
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
	let database = StoredValue::new(database);
	let form = RwSignal::new(None::<Result<MaskingForm, String>>);
	let rows = RwSignal::new(Vec::<MaskRow>::new());
	let grants = RwSignal::new(Vec::<GrantRow>::new());
	let sent = RwSignal::new(false);
	// The column picked to mask next, and the grant being added.
	let pick = RwSignal::new(String::new());
	let grantee = RwSignal::new(String::new());
	let grant_scope = RwSignal::new(String::new());
	let load = move || {
		form.set(None);
		pick.set(String::new());
		grantee.set(String::new());
		grant_scope.set(String::new());
		spawn_local(async move {
			let call = SecurityCall::MaskingForm {
				connection,
				database: database.get_value(),
			};
			let loaded = match api.call(call).await.map(|r| match r {
				Reply::MaskingForm(p) => p.open().map_err(|_| ()),
				_ => Err(()),
			}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			if let Ok(f) = &loaded {
				let masked = f
					.masked
					.iter()
					.map(|m| {
						let column = f
							.columns
							.iter()
							.find(|c| c.schema == m.schema && c.table == m.table && c.column == m.column)
							.cloned()
							.unwrap_or_else(|| MaskableColumn {
								schema: m.schema.clone(),
								table: m.table.clone(),
								column: m.column.clone(),
								type_name: m.type_name.clone(),
								kind: m.kind,
							});
						MaskRow::new(column, Some(m.function.clone()))
					})
					.collect();
				let _ = rows.try_set(masked);
				let _ = grants.try_set(
					f.grants
						.iter()
						.map(|g| GrantRow {
							grant: g.clone(),
							existing: true,
							revoke: false,
						})
						.collect(),
				);
				let _ = sent.try_set(false);
			}
			let _ = form.try_set(Some(loaded));
		});
	};
	load();
	let granular = move || form.with(|f| matches!(f, Some(Ok(f)) if f.granular));
	let change = move || MaskingChange {
		database: database.get_value(),
		masks: rows.with(|r| r.iter().filter_map(MaskRow::change).collect()),
		unmask: grants.with(|g| {
			g.iter()
				.filter(|g| g.existing == g.revoke)
				.map(|g| UnmaskChange {
					principal: g.grant.principal.clone(),
					scope: g.grant.scope.clone(),
					grant: !g.existing,
					cascade: g.grant.grantable,
				})
				.collect()
		}),
	};
	Effect::new(move |_| {
		rows.track();
		grants.track();
		sent.set(false);
	});
	let problems = move || {
		let datetime = granular();
		// Only what changes is checked: a mask left as it is stays as SQL Server has it.
		rows.with(|r| {
			r.iter()
				.filter(|row| row.function != "unknown" && row.change().is_some() || row.function().is_err())
				.flat_map(|row| match row.function() {
					Err(e) => vec![format!("{}: {e}", row.label())],
					Ok(None) => Vec::new(),
					Ok(Some(f)) => f
						.problems(row.column.kind, datetime)
						.iter()
						.map(|p| format!("{}: {}", row.label(), known(p)))
						.collect(),
				})
				.collect::<Vec<_>>()
		})
	};
	let script = move || {
		if !problems().is_empty() {
			return None;
		}
		masking_script(&change()).ok().filter(|s| !s.is_empty())
	};
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), Some(database.get_value()), Some(text));
			return;
		}
		let question = t!("Change the masks and UNMASK grants in {0}?", 0 = database.get_value());
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run(connection, server.get_value(), Some(database.get_value()), text);
			sent.set(true);
		});
	};
	let update = move |i: usize, f: &dyn Fn(&mut MaskRow)| {
		rows.update(|r| {
			if let Some(row) = r.get_mut(i) {
				f(row);
			}
		});
	};
	let field =
		move |i: usize, label: &'static str, numeric: bool, get: fn(&MaskRow) -> String, set: fn(&mut MaskRow, String)| {
			view! {
				<label class="inline-label">
					{label}
					<input
						class=if numeric { "cell-input number" } else { "cell-input" }
						inputmode=numeric.then_some("decimal")
						disabled=!can_change
						prop:value=move || rows.with(|r| r.get(i).map(get).unwrap_or_default())
						on:input=move |ev| {
							let v = event_target_value(&ev);
							update(i, &|r| set(r, v.clone()));
						}
					/>
				</label>
			}
		};

	let body = move |f: MaskingForm| {
		let columns = StoredValue::new(f.columns.clone());
		let principals = f.principals.clone();
		let schemas: Vec<String> = {
			let mut s: Vec<String> = f.columns.iter().map(|c| c.schema.clone()).collect();
			s.dedup();
			s
		};
		let tables: Vec<(String, String)> = {
			let mut t: Vec<(String, String)> = f.columns.iter().map(|c| (c.schema.clone(), c.table.clone())).collect();
			t.dedup();
			t
		};
		let granular = f.granular;
		view! {
			<fieldset class="card">
				<legend>{t!("Masked columns")}</legend>
				<p class="hint">
					{t!(
						"A mask changes what readers without UNMASK see, not the data: they can still filter on it and work values out, and still change it."
					)}
				</p>
				<Show when=move || rows.with(Vec::is_empty)>
					<p class="empty">{t!("No column is masked.")}</p>
				</Show>
				<div class="table-scroll" hidden=move || rows.with(Vec::is_empty)>
					<table class="details-table" aria-label=t!("Masked columns")>
						<thead>
							<tr>
								<th>{t!("Column")}</th>
								<th>{t!("Type")}</th>
								<th>{t!("Function")}</th>
								<th>{t!("Arguments")}</th>
							</tr>
						</thead>
						<tbody>
							<For each=move || 0..rows.with(Vec::len) key=|i| *i let(i)>
								{
									let Some(row) = rows.with_untracked(|r| r.get(i).cloned()) else { return ().into_any() };
									let label = row.label();
									let kind = row.column.kind;
									let function = Memo::new(move |_| {
										rows.with(|r| r.get(i).map(|r| r.function.clone()).unwrap_or_default())
									});
									let options: Vec<(&str, &'static str)> = [
										("none", t!("No mask")),
										("default", "default()"),
										("email", "email()"),
										("partial", "partial()"),
										("random", "random()"),
										("datetime", "datetime()"),
									]
										.into_iter()
										.filter(|(k, _)| match *k {
											"email" | "partial" => kind == ColumnKind::String,
											"random" => matches!(kind, ColumnKind::Number | ColumnKind::Integer { .. }),
											"datetime" => {
												granular && matches!(kind, ColumnKind::Date | ColumnKind::Time | ColumnKind::DateTime)
											}
											_ => true,
										})
										.chain((row.function == "unknown").then(|| ("unknown", t!("as it is (kept)"))))
										.collect();
									let parts: &[&str] = match kind {
										ColumnKind::Date => &["Y", "M", "D"],
										ColumnKind::Time => &["h", "m", "s"],
										_ => &["Y", "M", "D", "h", "m", "s"],
									};
									let group = label.clone();
									// What doesn't change while the row is edited, read once; the function as a memo, so typing in an argument
									// doesn't rebuild the row.
									view! {
										<tr class:removed=move || function.get() == "none">
											<td class="mono">{label.clone()}</td>
											<td>{row.column.type_name.clone()}</td>
											<td>
												<select
													aria-label=t!("{0}: function", 0 = label)
													disabled=!can_change
													on:change=move |ev| {
														let v = event_target_value(&ev);
														let fresh = rows.with_untracked(|r| r.get(i).is_some_and(|r| r.original.is_none()));
														if v == "none" && fresh {
															rows
																.update(|r| {
																	r.remove(i);
																});
														} else {
															update(i, &|r| r.function.clone_from(&v));
														}
													}
												>
													{options
														.into_iter()
														.map(|(k, name)| {
															view! {
																<option value=k prop:selected=move || function.get() == k>
																	{name}
																</option>
															}
														})
														.collect_view()}
												</select>
											</td>
											<td>
												<div class="inline-fields" role="group" aria-label=group>
													{move || match function.get().as_str() {
														"partial" => {
															view! {
																{field(i, t!("Show first"), true, |r| r.prefix.clone(), |r, v| r.prefix = v)}
																{field(i, t!("Padding"), false, |r| r.padding.clone(), |r, v| r.padding = v)}
																{field(i, t!("Show last"), true, |r| r.suffix.clone(), |r, v| r.suffix = v)}
															}
																.into_any()
														}
														"random" => {
															view! {
																{field(i, t!("From"), true, |r| r.low.clone(), |r, v| r.low = v)}
																{field(i, t!("To"), true, |r| r.high.clone(), |r, v| r.high = v)}
															}
																.into_any()
														}
														"datetime" => {
															view! {
																<label class="inline-label">
																	{t!("Part shown")}
																	<select
																		disabled=!can_change
																		on:change=move |ev| {
																			let v = event_target_value(&ev);
																			update(i, &|r| r.part.clone_from(&v));
																		}
																	>
																		{parts
																			.iter()
																			.map(|k| {
																				let k = *k;
																				view! {
																					<option
																						value=k
																						prop:selected=move || rows.with(|r| r.get(i).is_some_and(|r| r.part == k))
																					>
																						{k}
																					</option>
																				}
																			})
																			.collect_view()}
																	</select>
																</label>
															}
																.into_any()
														}
														_ => ().into_any(),
													}}
												</div>
											</td>
										</tr>
									}
										.into_any()
								}
							</For>
						</tbody>
					</table>
				</div>
				<Show when=move || can_change>
					<div class="inline-fields">
						<label>
							{t!("Mask a column")} <select on:change=move |ev| pick.set(event_target_value(&ev))>
								<option value="" prop:selected=move || pick.with(String::is_empty)>
									{t!("Pick a column…")}
								</option>
								{move || {
									columns
										.with_value(|c| {
											c.iter()
												.filter(|c| {
													rows
														.with(|r| {
															!r
																.iter()
																.any(|r| {
																	r.column.schema == c.schema && r.column.table == c.table
																		&& r.column.column == c.column
																})
														})
												})
												.map(|c| {
													let key = format!("{}\u{1f}{}\u{1f}{}", c.schema, c.table, c.column);
													let label = format!("{}.{}.{} ({})", c.schema, c.table, c.column, c.type_name);
													let selected = key.clone();
													// default() masks any type, so every column can be picked.
													view! {
														<option value=key prop:selected=move || pick.with(|p| *p == selected)>
															{label}
														</option>
													}
												})
												.collect_view()
										})
								}}
							</select>
						</label>
						<button
							class="ghost"
							disabled=move || pick.with(String::is_empty)
							on:click=move |_| {
								let key = pick.get_untracked();
								let mut parts = key.split('\u{1f}');
								let (Some(s), Some(t), Some(c)) = (parts.next(), parts.next(), parts.next()) else { return };
								let found = columns
									.with_value(|cols| cols.iter().find(|x| x.schema == s && x.table == t && x.column == c).cloned());
								if let Some(column) = found {
									rows.update(|r| r.push(MaskRow::new(column, None)));
								}
								pick.set(String::new());
							}
						>
							{icon("plus")}
							{t!("Add mask")}
						</button>
					</div>
				</Show>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Who sees through masks (UNMASK)")}</legend>
				<p class="hint">
					{t!("db_owner and anyone with CONTROL on the database always see the data. UNMASK needs SELECT too.")}
				</p>
				<Show when=move || grants.with(Vec::is_empty)>
					<p class="empty">{t!("Nobody else has UNMASK.")}</p>
				</Show>
				<ul class="paths">
					<For each=move || 0..grants.with(Vec::len) key=|i| *i let(i)>
						{move || {
							let Some(g) = grants.with(|g| g.get(i).cloned()) else { return ().into_any() };
							let text = if g.grant.denied {
								t!("{0} — denied on {1}", 0 = g.grant.principal.clone(), 1 = scope_text(&g.grant.scope))
							} else {
								format!("{} — {}", g.grant.principal, scope_text(&g.grant.scope))
							};
							view! {
								<li class:removed=g.revoke>
									<span>{text.clone()}</span>
									<label class="check">
										<input
											type="checkbox"
											aria-label=if g.existing { t!("Revoke: {0}", 0 = text) } else { t!("Leave out: {0}", 0 = text) }
											disabled=!can_change
											prop:checked=g.revoke
											on:change=move |ev| {
												let on = event_target_checked(&ev);
												grants
													.update(|g| {
														if let Some(row) = g.get_mut(i) {
															row.revoke = on;
														}
													});
											}
										/>
										{if g.existing { t!("Revoke") } else { t!("Leave out") }}
									</label>
								</li>
							}
								.into_any()
						}}
					</For>
				</ul>
				<Show when=move || can_change>
					<div class="inline-fields">
						<label>
							{t!("Grant UNMASK to")} <select on:change=move |ev| grantee.set(event_target_value(&ev))>
								<option value="" prop:selected=move || grantee.with(String::is_empty)>
									{t!("Pick a user or role…")}
								</option>
								{principals
									.iter()
									.map(|p| {
										let me = p.clone();
										view! {
											<option value=p.clone() prop:selected=move || grantee.with(|g| *g == me)>
												{p.clone()}
											</option>
										}
									})
									.collect_view()}
							</select>
						</label>
						<label>
							{t!("On")} <select on:change=move |ev| grant_scope.set(event_target_value(&ev))>
								<option value="" prop:selected=move || grant_scope.with(String::is_empty)>
									{t!("the whole database")}
								</option>
								{granular
									.then(|| {
										view! {
											{schemas
												.iter()
												.map(|s| {
													view! { <option value=format!("s\u{1f}{s}")>{t!("schema {0}", 0 = s.clone())}</option> }
												})
												.collect_view()}
											{tables
												.iter()
												.map(|(s, t)| {
													view! { <option value=format!("t\u{1f}{s}\u{1f}{t}")>{format!("{s}.{t}")}</option> }
												})
												.collect_view()}
										}
									})}
							</select>
						</label>
						<button
							class="ghost"
							disabled=move || grantee.with(String::is_empty)
							on:click=move |_| {
								let scope = grant_scope.get_untracked();
								let mut parts = scope.split('\u{1f}');
								let scope = match (parts.next(), parts.next(), parts.next()) {
									(Some("s"), Some(s), _) => UnmaskScope::Schema(s.to_owned()),
									(Some("t"), Some(s), Some(t)) => {
										UnmaskScope::Table {
											schema: s.to_owned(),
											table: t.to_owned(),
										}
									}
									_ => UnmaskScope::Database,
								};
								let principal = grantee.get_untracked();
								grants
									.update(|g| {
										if !g.iter().any(|r| r.grant.principal == principal && r.grant.scope == scope) {
											g.push(GrantRow {
												grant: UnmaskGrant {
													principal,
													scope,
													denied: false,
													grantable: false,
												},
												existing: false,
												revoke: false,
											});
										}
									});
								grantee.set(String::new());
							}
						>
							{icon("plus")}
							{t!("Grant")}
						</button>
					</div>
					{(!granular)
						.then(|| {
							view! {
								<p class="hint">
									{t!(
										"UNMASK on one schema, table or column needs SQL Server 2022 or later: here it is the whole database."
									)}
								</p>
							}
						})}
				</Show>
			</fieldset>
		}
			.into_any()
	};

	view! {
		<div
			class="page-form login-page masking-page"
			role="form"
			aria-label=move || database.with_value(|d| masking_title(d))
		>
			<header class="page-head">
				<h2>{move || database.with_value(|d| masking_title(d))}</h2>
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
				<button class="flat" on:click=move |_| load()>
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
							return Some(view! { <p class="hint">{t!("Changing masks needs an operator.")}</p> }.into_any());
						}
						if sent.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						let problems = problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">{problems.into_iter().map(|p| view! { <li>{p}</li> }).collect_view()}</ul>
								}
									.into_any()
							})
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
