//! Resource Governor (SSMS: Management → Resource Governor Properties): whether it is on, the classifier function,
//! the resource pools and the workload groups that use them. Changes run as a script in a query window (Open as
//! script shows it first); `internal` can't be changed and `default` can't go.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::governor::{DEFAULT, GovernorForm, GovernorSettings, INTERNAL, ResourcePool, WorkloadGroup};
use ssmw_domain::identity::{Permission, Role};
use ssmw_protocol::{ConnectionId, Reply, ServerCall};
use ssmw_scripting::governor::governor_script;
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// A cell left empty: out of every range, so it is a problem until a number is typed.
const BLANK: i32 = i32::MIN;

/// A number field of a pool or group row (`get` / `set` pick the setting; `label` follows the row's name).
fn number_cell<T: Send + Sync + 'static>(
	rows: RwSignal<Vec<T>>,
	at: usize,
	label: impl Fn() -> String + Send + 'static,
	locked: bool,
	get: fn(&T) -> i32,
	set: fn(&mut T, i32),
) -> impl IntoView {
	view! {
		<td>
			<input
				type="number"
				class="number"
				aria-label=label
				disabled=locked
				prop:value=move || {
					match rows.with(|r| r.get(at).map(get).unwrap_or_default()) {
						BLANK => String::new(),
						v => v.to_string(),
					}
				}
				on:input=move |ev| {
					let v = event_target_value(&ev).trim().parse::<i32>().unwrap_or(BLANK);
					rows
						.update(|r| {
							if let Some(row) = r.get_mut(at) {
								set(row, v);
							}
						});
				}
			/>
		</td>
	}
}

fn same(a: &str, b: &str) -> bool {
	a.trim().eq_ignore_ascii_case(b.trim())
}

/// After a run left some of the changes undone: the edits stay, with the ids of what is on the server now.
fn with_ids(mut edits: GovernorSettings, now: &GovernorSettings) -> GovernorSettings {
	for p in &mut edits.pools {
		p.id = now.pools.iter().find(|n| same(&n.name, &p.name)).map_or(0, |n| n.id);
	}
	for g in &mut edits.groups {
		g.id = now.groups.iter().find(|n| same(&n.name, &g.name)).map_or(0, |n| n.id);
	}
	edits
}

fn builtin(name: &str) -> bool {
	name.eq_ignore_ascii_case(INTERNAL) || name.eq_ignore_ascii_case(DEFAULT)
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn GovernorView(doc: u32, connection: ConnectionId) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let operator = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = StoredValue::new(open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	}));
	let form = RwSignal::new(None::<Result<GovernorForm, String>>);
	let enabled = RwSignal::new(false);
	let classifier = RwSignal::new(String::new());
	let pools = RwSignal::new(Vec::<ResourcePool>::new());
	let groups = RwSignal::new(Vec::<WorkloadGroup>::new());
	let sent = RwSignal::new(false);
	// Its script was opened in a window, where it may have run: coming back reads the page again.
	let stale = StoredValue::new(false);
	let note = RwSignal::new(None::<String>);
	// The groups using the pool whose name is being typed: they follow it.
	let following = StoredValue::new(Vec::<usize>::new());
	// Rows are drawn again only when one comes or goes (an edit keeps the focus where it is).
	let pool_count = Memo::new(move |_| pools.with(Vec::len));
	let group_count = Memo::new(move |_| groups.with(Vec::len));
	let pool_names = Memo::new(move |_| pools.with(|p| p.iter().map(|p| p.name.clone()).collect::<Vec<_>>()));
	let before = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).map(|f| f.settings.clone()));
	let after = move || GovernorSettings {
		enabled: enabled.get(),
		classifier: classifier.with(|c| (!c.is_empty()).then(|| c.clone())),
		pools: pools.get(),
		groups: groups.get(),
	};
	let dirty = move || before().is_some_and(|b| b != after());
	// `keep`: what the server doesn't have yet stays in the page (a refused run); without it, the page starts over.
	let load = move |keep: bool| {
		let was_sent = sent.get_untracked();
		let edits = untrack(|| (keep && dirty()).then(after));
		let read_before = untrack(before);
		stale.set_value(false);
		note.set(None);
		spawn_local(async move {
			let read = match api
				.call(ServerCall::GovernorForm { connection })
				.await
				.map(|r| match r {
					Reply::GovernorForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			let read = match read {
				// A page already showing keeps its edits when the server doesn't answer.
				Err(e) if read_before.is_some() => {
					let _ = note.try_set(Some(e));
					return;
				}
				read => read,
			};
			if let Ok(f) = &read {
				let left = edits.filter(|e| !governor_script(&f.settings, e, false).is_empty());
				let s = match left {
					Some(e) => {
						if was_sent {
							let text = if read_before.as_ref() == Some(&f.settings) {
								t!("Nothing changed on the server: the query window says why.")
							} else {
								t!("Only some of the changes are on the server: the query window says why. The others are still here.")
							};
							let _ = note.try_set(Some(text.to_owned()));
						}
						with_ids(e, &f.settings)
					}
					None => f.settings.clone(),
				};
				let _ = enabled.try_set(s.enabled);
				let _ = classifier.try_set(s.classifier.unwrap_or_default());
				let _ = pools.try_set(s.pools);
				let _ = groups.try_set(s.groups);
			}
			let _ = form.try_set(Some(read));
		});
	};
	load(false);
	let can_change = move || operator && !sent.get() && form.with(|f| matches!(f, Some(Ok(f)) if f.can_change));
	let pending = move || form.with(|f| matches!(f, Some(Ok(f)) if f.pending));
	let problems = move || after().problems(before().as_ref());
	let script = move || {
		let b = before()?;
		problems()
			.is_empty()
			.then(|| governor_script(&b, &after(), pending()))
			.filter(|s| !s.is_empty())
	};
	let refresh = move || {
		if dirty() && !sent.get_untracked() {
			confirm.ask(
				Question::new(t!("Discard the changes that were not saved?"), t!("Discard changes")).danger(),
				move || load(false),
			);
		} else {
			load(false);
		}
	};
	// F5 is Refresh; coming back after the script ran (or was opened) reads it again.
	Effect::new(move |seen: Option<(u32, bool)>| {
		let now = (docs.refresh.get(), docs.active.get() == doc);
		if let Some((n, was_active)) = seen
			&& now.1
		{
			if !was_active && (sent.get_untracked() || stale.get_value()) {
				load(true);
			} else if now.0 != n {
				untrack(refresh);
			}
		}
		now
	});
	let to_window = move |run: bool| {
		let Some(text) = script() else { return };
		if !run {
			docs.open_query(connection, server.get_value(), None, Some(text));
			stale.set_value(true);
			return;
		}
		crate::workspace::confirm_change(
			confirm,
			open,
			connection,
			t!("Change Resource Governor? Sessions are classified the new way from their next sign-in."),
			t!("Apply"),
			true,
			move || {
				docs.open_query_and_run(connection, server.get_value(), None, text);
				sent.set(true);
			},
		);
	};

	let add_pool = StoredValue::new(format!("governor-{doc}-new-pool"));
	let add_group = StoredValue::new(format!("governor-{doc}-new-group"));
	let body = move |f: GovernorForm| {
		let functions = f.functions.clone();
		let current = f.settings.classifier.clone();
		view! {
			{f
				.pending
				.then(|| {
					view! {
						<p class="warning">
							{t!("Changes wait for RECONFIGURE: Apply with Resource Governor on puts them to work.")}
						</p>
					}
				})}
			{(!f.can_change)
				.then(|| {
					view! { <p class="hint">{t!("Changing it needs the CONTROL SERVER permission on this server.")}</p> }
				})}
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !can_change()
							prop:checked=move || enabled.get()
							on:change=move |ev| enabled.set(event_target_checked(&ev))
						/>
						{t!("Resource Governor is on")}
					</label>
					<label>
						{t!("Classifier function (in master)")}
						<select disabled=move || !can_change() on:change=move |ev| classifier.set(event_target_value(&ev))>
							<option value="" prop:selected=move || classifier.with(String::is_empty)>
								{t!("(none: every session goes to default)")}
							</option>
							{functions
								.into_iter()
								.chain(current.into_iter())
								.fold(
									Vec::<String>::new(),
									|mut all, f| {
										if !all.contains(&f) {
											all.push(f);
										}
										all
									},
								)
								.into_iter()
								.map(|f| {
									let me = f.clone();
									let value = f.clone();
									view! {
										<option value=value prop:selected=move || classifier.with(|c| *c == me)>
											{f}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Resource pools")}</legend>
				<div class="table-scroll">
					<table class="details-table governor-table">
						<thead>
							<tr>
								<th>{t!("Name")}</th>
								<th>{t!("Min CPU %")}</th>
								<th>{t!("Max CPU %")}</th>
								<th>{t!("Cap CPU %")}</th>
								<th>{t!("Min memory %")}</th>
								<th>{t!("Max memory %")}</th>
								<th>{t!("Min IOPS")}</th>
								<th>{t!("Max IOPS")}</th>
								<th>
									<span class="visually-hidden">{t!("Actions")}</span>
								</th>
							</tr>
						</thead>
						<tbody>
							{move || {
								let len = pool_count.get();
								(0..len)
									.map(|i| {
										let (name, id) = pools.with_untracked(|p| (p[i].name.clone(), p[i].id));
										let named = move || pools.with(|p| p.get(i).map(|p| p.name.clone()).unwrap_or_default());
										let own = id != 0 && builtin(&name);
										let locked = !can_change() || (own && name.eq_ignore_ascii_case(INTERNAL));
										let cell = |label: &'static str, get: fn(&ResourcePool) -> i32, set: fn(&mut ResourcePool, i32)| {
											number_cell(pools, i, move || format!("{} · {label}", named()), locked, get, set)
										};
										view! {
											<tr>
												<td>
													<input
														id=format!("governor-{doc}-pool-{i}")
														aria-label=t!("Pool name")
														disabled=locked || id != 0
														prop:value=named
														on:focus=move |_| {
															let name = pools.with_untracked(|p| p.get(i).map(|p| p.name.clone()).unwrap_or_default());
															following
																.set_value(
																	groups
																		.with_untracked(|g| {
																			g.iter()
																				.enumerate()
																				.filter(|(_, g)| same(&g.pool, &name))
																				.map(|(at, _)| at)
																				.collect()
																		}),
																);
														}
														on:input=move |ev| {
															let v = event_target_value(&ev);
															let follow = following.get_value();
															if !follow.is_empty() {
																groups
																	.update(|g| {
																		for at in follow {
																			if let Some(g) = g.get_mut(at) {
																				g.pool.clone_from(&v);
																			}
																		}
																	});
															}
															pools
																.update(|p| {
																	if let Some(p) = p.get_mut(i) {
																		p.name = v;
																	}
																});
														}
													/>
												</td>
												{cell(t!("Min CPU %"), |p| p.min_cpu, |p, v| p.min_cpu = v)}
												{cell(t!("Max CPU %"), |p| p.max_cpu, |p, v| p.max_cpu = v)}
												{cell(t!("Cap CPU %"), |p| p.cap_cpu, |p, v| p.cap_cpu = v)}
												{cell(t!("Min memory %"), |p| p.min_memory, |p, v| p.min_memory = v)}
												{cell(t!("Max memory %"), |p| p.max_memory, |p, v| p.max_memory = v)}
												{cell(t!("Min IOPS"), |p| p.min_iops, |p, v| p.min_iops = v)}
												{cell(t!("Max IOPS"), |p| p.max_iops, |p, v| p.max_iops = v)}
												<td>
													{(!own)
														.then(|| {
															view! {
																<button
																	class="ghost"
																	aria-label=move || t!("Remove {0}", 0 = named())
																	disabled=move || !can_change()
																	on:click=move |_| {
																		let gone = pools
																			.with_untracked(|p| p.get(i).map(|p| p.name.clone()).unwrap_or_default());
																		pools
																			.update(|p| {
																				if i < p.len() {
																					p.remove(i);
																				}
																			});
																		if !pools.with_untracked(|p| p.iter().any(|p| same(&p.name, &gone))) {
																			groups
																				.update(|g| {
																					for g in g.iter_mut().filter(|g| same(&g.pool, &gone)) {
																						DEFAULT.clone_into(&mut g.pool);
																					}
																				});
																		}
																		crate::features::admin::job::focus_id(add_pool.get_value());
																	}
																>
																	{icon("trash-2")}
																</button>
															}
														})}
												</td>
											</tr>
										}
									})
									.collect_view()
							}}
						</tbody>
					</table>
				</div>
				<div class="inline-fields">
					<button
						class="flat"
						id=add_pool.get_value()
						disabled=move || !can_change()
						on:click=move |_| {
							pools.update(|p| p.push(ResourcePool::new("")));
							let last = pools.with_untracked(Vec::len).saturating_sub(1);
							crate::features::admin::job::focus_id(format!("governor-{doc}-pool-{last}"));
						}
					>
						{icon("plus")}
						{t!("New pool")}
					</button>
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Workload groups")}</legend>
				<div class="table-scroll">
					<table class="details-table governor-table">
						<thead>
							<tr>
								<th>{t!("Name")}</th>
								<th>{t!("Pool")}</th>
								<th>{t!("Importance")}</th>
								<th>{t!("Memory grant %")}</th>
								<th>{t!("CPU time (s)")}</th>
								<th>{t!("Grant timeout (s)")}</th>
								<th>{t!("MAXDOP")}</th>
								<th>{t!("Max requests")}</th>
								<th>
									<span class="visually-hidden">{t!("Actions")}</span>
								</th>
							</tr>
						</thead>
						<tbody>
							{move || {
								let len = group_count.get();
								(0..len)
									.map(|i| {
										let (name, id) = groups.with_untracked(|g| (g[i].name.clone(), g[i].id));
										let named = move || groups.with(|g| g.get(i).map(|g| g.name.clone()).unwrap_or_default());
										let own = id != 0 && builtin(&name);
										let locked = !can_change() || (own && name.eq_ignore_ascii_case(INTERNAL));
										let cell = |label: &'static str, get: fn(&WorkloadGroup) -> i32, set: fn(&mut WorkloadGroup, i32)| {
											number_cell(groups, i, move || format!("{} · {label}", named()), locked, get, set)
										};
										let set_text = move |f: fn(&mut WorkloadGroup, String)| {
											move |ev: leptos::ev::Event| {
												let v = event_target_value(&ev);
												groups
													.update(|g| {
														if let Some(g) = g.get_mut(i) {
															f(g, v);
														}
													});
											}
										};
										view! {
											<tr>
												<td>
													<input
														id=format!("governor-{doc}-group-{i}")
														aria-label=t!("Group name")
														disabled=locked || id != 0
														prop:value=named
														on:input=set_text(|g, v| g.name = v)
													/>
												</td>
												<td>
													<select
														aria-label=move || t!("Pool of {0}", 0 = named())
														disabled=locked || own
														on:change=set_text(|g, v| g.pool = v)
													>
														{move || {
															pool_names
																.get()
																.into_iter()
																.filter(|p| own || !same(p, INTERNAL))
																.map(|name| {
																	let me = name.clone();
																	let value = name.clone();
																	// `internal` is only for its own group.
																	view! {
																		<option
																			value=value
																			prop:selected=move || {
																				groups.with(|g| g.get(i).is_some_and(|g| same(&g.pool, &me)))
																			}
																		>
																			{name}
																		</option>
																	}
																})
																.collect_view()
														}}
													</select>
												</td>
												<td>
													<select
														aria-label=move || t!("Importance of {0}", 0 = named())
														disabled=locked
														on:change=set_text(|g, v| g.importance = v)
													>
														{[("LOW", t!("Low")), ("MEDIUM", t!("Medium")), ("HIGH", t!("High"))]
															.into_iter()
															.map(|(key, text)| {
																view! {
																	<option
																		value=key
																		prop:selected=move || groups.with(|g| g.get(i).is_some_and(|g| g.importance == key))
																	>
																		{text}
																	</option>
																}
															})
															.collect_view()}
													</select>
												</td>
												{cell(t!("Memory grant %"), |g| g.max_memory_grant, |g, v| g.max_memory_grant = v)}
												{cell(t!("CPU time (s)"), |g| g.max_cpu_time_s, |g, v| g.max_cpu_time_s = v)}
												{cell(t!("Grant timeout (s)"), |g| g.grant_timeout_s, |g, v| g.grant_timeout_s = v)}
												{cell(t!("MAXDOP"), |g| g.max_dop, |g, v| g.max_dop = v)}
												{cell(t!("Max requests"), |g| g.max_requests, |g, v| g.max_requests = v)}
												<td>
													{(!own)
														.then(|| {
															view! {
																<button
																	class="ghost"
																	aria-label=move || t!("Remove {0}", 0 = named())
																	disabled=move || !can_change()
																	on:click=move |_| {
																		groups
																			.update(|g| {
																				if i < g.len() {
																					g.remove(i);
																				}
																			});
																		crate::features::admin::job::focus_id(add_group.get_value());
																	}
																>
																	{icon("trash-2")}
																</button>
															}
														})}
												</td>
											</tr>
										}
									})
									.collect_view()
							}}
						</tbody>
					</table>
				</div>
				<div class="inline-fields">
					<button
						class="flat"
						id=add_group.get_value()
						disabled=move || !can_change()
						on:click=move |_| {
							groups.update(|g| g.push(WorkloadGroup::new("", DEFAULT)));
							let last = groups.with_untracked(Vec::len).saturating_sub(1);
							crate::features::admin::job::focus_id(format!("governor-{doc}-group-{last}"));
						}
					>
						{icon("plus")}
						{t!("New workload group")}
					</button>
				</div>
			</fieldset>
		}
		.into_any()
	};

	view! {
		<div class="page-form governor-page" role="form" aria-label=t!("Resource Governor")>
			<header class="page-head">
				<h2>{t!("Resource Governor")}</h2>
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
				<button class="flat" on:click=move |_| refresh()>
					{icon("refresh-cw")}
					{t!("Refresh")}
				</button>
				<button class="flat" disabled=move || script().is_none() on:click=move |_| to_window(false)>
					{icon("file-code")}
					{t!("Open as script")}
				</button>
				<div class="page-status" aria-live="polite">
					{move || {
						if sent.get() {
							return Some(
								view! {
									<p class="hint">{t!("Running in a query window: this page reads it again when you come back.")}</p>
								}
									.into_any(),
							);
						}
						let note = note.get().map(|n| view! { <p class="warning">{n}</p> });
						let problems = problems();
						let problems = (!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
								}
							});
						Some(
							view! {
								{note}
								{problems}
							}
								.into_any(),
						)
					}}
				</div>
				<Show when=can_change>
					<button class="primary" disabled=move || script().is_none() on:click=move |_| to_window(true)>
						{t!("Apply")}
					</button>
				</Show>
			</footer>
		</div>
	}
}
