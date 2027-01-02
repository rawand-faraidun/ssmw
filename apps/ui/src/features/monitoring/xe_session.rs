//! New Session and Session Properties (SSMS: Management → Extended Events → Sessions): the events a session
//! collects (with actions and a filter), where it keeps them, its options. Saving opens or runs `CREATE` / `ALTER
//! EVENT SESSION` in a query window.

use leptos::prelude::*;
use leptos::task::spawn_local;
use ssmw_domain::identity::{Permission, Role};
use ssmw_domain::objects::ObjectKind;
use ssmw_domain::xevents::{
	XeEvent, XePartition, XeRetention, XeSessionDefinition, XeSessionForm, XeTarget, XeTemplate, is_system_session,
};
use ssmw_protocol::{ConnectionId, DiagnosticsCall, Reply};
use ssmw_scripting::xevents::{xe_alter_script, xe_create_script, xe_drop_script};
use ssmw_ui_kit::{Question, icon, known, use_confirm};

use crate::connection::use_link;
use crate::documents::use_documents;
use crate::workspace::use_open_servers;

/// The page's heading (and tab title).
pub(crate) fn xe_title(name: Option<&str>) -> String {
	name.map_or_else(
		|| t!("New Session").to_owned(),
		|n| t!("Session Properties · {0}", 0 = n),
	)
}

fn template_text(t: XeTemplate) -> &'static str {
	match t {
		XeTemplate::Empty => t!("Empty"),
		XeTemplate::Deadlocks => t!("Deadlocks"),
		XeTemplate::SlowQueries => t!("Queries over a second"),
		XeTemplate::Errors => t!("Errors"),
	}
}

const RETENTIONS: [(XeRetention, &str); 3] = [
	(XeRetention::SingleEventLoss, "S"),
	(XeRetention::MultipleEventLoss, "M"),
	(XeRetention::NoEventLoss, "N"),
];

fn retention_text(r: XeRetention) -> &'static str {
	match r {
		XeRetention::SingleEventLoss => t!("May lose single events"),
		XeRetention::MultipleEventLoss => t!("May lose whole buffers"),
		XeRetention::NoEventLoss => t!("Loses none (can slow the server)"),
	}
}

const PARTITIONS: [(XePartition, &str); 3] = [
	(XePartition::None, "G"),
	(XePartition::PerNode, "N"),
	(XePartition::PerCpu, "C"),
];

fn partition_text(p: XePartition) -> &'static str {
	match p {
		XePartition::None => t!("One set of buffers"),
		XePartition::PerNode => t!("Per NUMA node"),
		XePartition::PerCpu => t!("Per CPU"),
	}
}

/// What Delete… asks about a session: SQL Server's own ones say what is lost.
pub(crate) fn delete_question(name: &str) -> String {
	if is_system_session(name) {
		t!(
			"Delete the session {0}? It is SQL Server's own: support relies on what it keeps.",
			0 = name
		)
	} else {
		t!("Delete the session {0}? Its event files stay on disk.", 0 = name)
	}
}

/// The event file and ring buffer targets of a session: where they are, if it has them.
fn file_target(s: &XeSessionDefinition) -> Option<usize> {
	s.targets.iter().position(|t| matches!(t, XeTarget::EventFile { .. }))
}

fn ring_target(s: &XeSessionDefinition) -> Option<usize> {
	s.targets.iter().position(|t| matches!(t, XeTarget::RingBuffer { .. }))
}

#[component]
#[allow(clippy::too_many_lines, reason = "one page, its sections in order")]
pub(crate) fn XeSessionView(doc: u32, connection: ConnectionId, name: Option<String>) -> impl IntoView {
	let api = use_link();
	let docs = use_documents();
	let open = use_open_servers();
	let confirm = use_confirm();
	let can_change = use_context::<Role>().is_some_and(|r| r.allows(Permission::Operate));
	let server = StoredValue::new(open.with_untracked(|o| {
		o.iter()
			.find(|s| s.connection == connection)
			.map(|s| s.name.clone())
			.unwrap_or_default()
	}));
	let wanted = StoredValue::new(name);
	let form = RwSignal::new(None::<Result<XeSessionForm, String>>);
	let session = RwSignal::new(XeSessionDefinition::default());
	let loaded = RwSignal::new(XeSessionDefinition::default());
	let template = RwSignal::new(XeTemplate::Empty);
	let start_now = RwSignal::new(true);
	let sent = RwSignal::new(false);
	let note = RwSignal::new(None::<String>);
	let adding = RwSignal::new(String::new());
	let load = move || {
		let was_sent = sent.get_untracked();
		let had = form.with_untracked(|f| f.as_ref().is_some_and(Result::is_ok));
		let read_before = form.with_untracked(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.session.clone()));
		if !had {
			form.set(None);
		}
		note.set(None);
		let name = wanted.get_value();
		spawn_local(async move {
			let read = match api
				.call(DiagnosticsCall::XeSessionForm { connection, name })
				.await
				.map(|r| match r {
					Reply::XeSessionForm(p) => p.open().map_err(|_| ()),
					_ => Err(()),
				}) {
				Ok(Ok(f)) => Ok(f),
				Ok(Err(())) => Err(t!("unexpected reply").to_owned()),
				Err(e) => Err(e.message),
			};
			let _ = sent.try_set(false);
			match read {
				Ok(f) => {
					let start = f.session.clone().unwrap_or_else(|| XeTemplate::Empty.session(""));
					// The run changed nothing (it failed, or a new one isn't there): the edits stay.
					let kept = was_sent && f.session == read_before;
					if kept {
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = session.try_set(start.clone());
						if f.session.is_none() {
							let _ = template.try_set(XeTemplate::Empty);
						}
					}
					let _ = loaded.try_set(start);
					if let Some(s) = &f.session {
						wanted.set_value(Some(s.name.clone()));
						docs.show_xe_session(doc, &s.name);
					}
					let _ = form.try_set(Some(Ok(f)));
				}
				// A page already showing keeps it (and its edits): a new one that isn't there, a lost connection.
				Err(e) if had => {
					if was_sent {
						wanted.set_value(read_before.as_ref().map(|b| b.name.clone()));
						let _ = note.try_set(Some(
							t!("Nothing changed on the server: the query window says why.").to_owned(),
						));
					} else {
						let _ = note.try_set(Some(e));
					}
				}
				Err(e) => {
					let _ = form.try_set(Some(Err(e)));
				}
			}
		});
	};
	load();
	let before = move || form.with(|f| f.as_ref().and_then(|f| f.as_ref().ok()).and_then(|f| f.session.clone()));
	let running = move || form.with(|f| matches!(f, Some(Ok(f)) if f.running));
	let editable = move || can_change && !sent.get();
	let dirty = move || session.with(|s| loaded.with(|l| s != l));
	let system = move || before().is_some_and(|b| is_system_session(&b.name));
	let problems = move || {
		let mut out = session.with(XeSessionDefinition::problems);
		if before().is_none() {
			let name = session.with(|s| s.name.trim().to_lowercase());
			if form.with(|f| matches!(f, Some(Ok(f)) if f.names.iter().any(|n| n.to_lowercase() == name))) {
				out.push(t!("Another session has this name.").to_owned());
			}
		}
		out
	};
	let script = move || {
		if !problems().is_empty() {
			return None;
		}
		let after = session.get();
		Some(match before() {
			None => xe_create_script(&after, start_now.get()),
			Some(b) => xe_alter_script(&b, &after, running()),
		})
		.filter(|s| !s.is_empty())
	};
	let to_window = move |run: bool| {
		// Nothing changed: Open as script shows the session as it is (Script as CREATE).
		let text = if run {
			script()
		} else {
			script().or_else(|| before().map(|b| xe_create_script(&b, false)))
		};
		let Some(text) = text else { return };
		if !run {
			docs.open_query(connection, server.get_value(), None, Some(text));
			return;
		}
		let name = session.with_untracked(|s| s.name.trim().to_owned());
		let question = if before().is_none() {
			t!("Create the session {0}?", 0 = name)
		} else if system() {
			t!(
				"Change the session {0}? It is SQL Server's own: what support relies on changes too.",
				0 = name
			)
		} else {
			t!("Change the session {0}?", 0 = name)
		};
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Apply"), false, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				None,
				text,
				ObjectKind::ExtendedEventsFolder,
			);
			sent.set(true);
			wanted.set_value(Some(name.clone()));
		});
	};
	let refresh = move || {
		if dirty() && !sent.get_untracked() {
			confirm.ask(
				Question::new(t!("Discard the changes that were not saved?"), t!("Discard changes")).danger(),
				load,
			);
		} else {
			load();
		}
	};
	let drop = move || {
		let Some(b) = before() else { return };
		let question = delete_question(&b.name);
		crate::workspace::confirm_change(confirm, open, connection, &question, t!("Delete"), true, move || {
			docs.open_query_and_run_then(
				connection,
				server.get_value(),
				None,
				xe_drop_script(&b.name),
				ObjectKind::ExtendedEventsFolder,
			);
			docs.close(doc);
		});
	};
	let number =
		move |label: &'static str, get: fn(&XeSessionDefinition) -> i64, set: fn(&mut XeSessionDefinition, i64)| {
			view! {
				<label>
					{label}
					<input
						type="number"
						min="0"
						disabled=move || !editable()
						prop:value=move || session.with(get).to_string()
						on:change=move |ev| {
							if let Ok(v) = event_target_value(&ev).trim().parse::<i64>() {
								session.update(|s| set(s, v));
							} else {
								session.update(|_| {});
							}
						}
					/>
				</label>
			}
		};
	// A field of the event file or the ring buffer (`which` finds it).
	let target_number = move |label: &'static str,
	                          which: fn(&XeSessionDefinition) -> Option<usize>,
	                          get: fn(&XeTarget) -> i64,
	                          set: fn(&mut XeTarget, i64)| {
		view! {
			<label>
				{label}
				<input
					type="number"
					min="0"
					disabled=move || !editable()
					prop:value=move || session.with(|s| which(s).map(|i| get(&s.targets[i])).unwrap_or_default().to_string())
					on:change=move |ev| {
						let v = event_target_value(&ev).trim().parse::<i64>().ok();
						session
							.update(|s| {
								if let (Some(v), Some(i)) = (v, which(s)) {
									set(&mut s.targets[i], v);
								}
							});
					}
				/>
			</label>
		}
	};

	let body = move |f: XeSessionForm| {
		let new = f.session.is_none();
		let events = StoredValue::new(f.events.clone());
		let actions = StoredValue::new(f.actions.clone());
		let log_folder = f.log_folder.clone();
		let add_event = move || {
			let wanted = adding.get_untracked().trim().to_lowercase();
			// `package.event`, or the bare event name when one package has it.
			let Some(info) = events.with_value(|all| {
				all
					.iter()
					.find(|e| e.full_name().to_lowercase() == wanted)
					.cloned()
					.or_else(|| {
						let mut bare = all.iter().filter(|e| e.name.to_lowercase() == wanted);
						match (bare.next(), bare.next()) {
							(Some(one), None) => Some(one.clone()),
							_ => None,
						}
					})
			}) else {
				return;
			};
			session.update(|s| {
				if !s
					.events
					.iter()
					.any(|e| e.full_name().eq_ignore_ascii_case(&info.full_name()))
				{
					s.events.push(XeEvent::new(&info.package, &info.name));
				}
			});
			adding.set(String::new());
		};
		view! {
			{move || {
				system()
					.then(|| {
						view! { <p class="warning">{t!("SQL Server's own session: support relies on what it keeps.")}</p> }
					})
			}}
			<fieldset class="card">
				<legend>{t!("General")}</legend>
				<div class="form-grid">
					<label>
						{t!("Name")}
						<input
							disabled=move || !editable() || !new
							prop:value=move || session.with(|s| s.name.clone())
							on:input=move |ev| {
								let v = event_target_value(&ev);
								session
									.update(|s| {
										let was = ssmw_domain::xevents::default_file(&s.name);
										for t in &mut s.targets {
											if let XeTarget::EventFile { file, .. } = t && *file == was {
												*file = ssmw_domain::xevents::default_file(&v);
											}
										}
										s.name = v;
									});
							}
						/>
					</label>
					{new
						.then(|| {
							view! {
								<label>
									{t!("Start from")}
									<select
										disabled=move || !editable()
										on:change=move |ev| {
											let v = event_target_value(&ev);
											if let Some(t) = XeTemplate::ALL.iter().find(|t| format!("{t:?}") == v).copied() {
												let switch = move || {
													template.set(t);
													let name = session.with_untracked(|s| s.name.clone());
													let fresh = t.session(&name);
													loaded.set(fresh.clone());
													session.set(fresh);
												};
												let changed = session.with_untracked(|s| *s != template.get_untracked().session(&s.name));
												if changed {
													confirm
														.ask(
															Question::new(t!("Start again from this template? Your changes go."), t!("Start again"))
																.danger(),
															switch,
														);
													template.update(|_| {});
												} else {
													switch();
												}
											}
										}
									>
										{XeTemplate::ALL
											.iter()
											.map(|t| {
												let me = *t;
												view! {
													<option value=format!("{t:?}") prop:selected=move || template.get() == me>
														{template_text(*t)}
													</option>
												}
											})
											.collect_view()}
									</select>
								</label>
								<label class="check">
									<input
										type="checkbox"
										disabled=move || !editable()
										prop:checked=move || start_now.get()
										on:change=move |ev| start_now.set(event_target_checked(&ev))
									/>
									{t!("Start it once it is created")}
								</label>
							}
						})}
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || session.with(|s| s.options.startup)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								session.update(|s| s.options.startup = on);
							}
						/>
						{t!("Start with the server")}
					</label>
					<label class="check">
						<input
							type="checkbox"
							disabled=move || !editable()
							prop:checked=move || session.with(|s| s.options.track_causality)
							on:change=move |ev| {
								let on = event_target_checked(&ev);
								session.update(|s| s.options.track_causality = on);
							}
						/>
						{t!("Track causality")}
					</label>
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Events")}</legend>
				{move || {
					session
						.with(|s| s.events.is_empty())
						.then(|| view! { <p class="empty">{t!("No events yet: add one below.")}</p> })
				}}
				<For
					each=move || session.with(|s| s.events.iter().map(XeEvent::full_name).collect::<Vec<_>>())
					key=String::clone
					let(full)
				>
					{
						let me = StoredValue::new(full.clone());
						let find = move |s: &XeSessionDefinition| {
							me.with_value(|f| s.events.iter().position(|e| e.full_name() == *f))
						};
						let description = events
							.with_value(|all| {
								all.iter().find(|e| e.full_name() == full).map(|e| e.description.clone()).unwrap_or_default()
							});
						let action_pick = RwSignal::new(String::new());
						let filter_label = t!("Filter of {0}", 0 = full.clone());
						// Events are looked up by name: positions move when one is removed.
						view! {
							<details class="xe-event">
								<summary>
									<span class="xe-event-name">{full.clone()}</span>
									<span class="hint">
										{move || {
											session
												.with(|s| {
													find(s)
														.and_then(|i| s.events.get(i))
														.map(|e| {
															let mut parts = Vec::new();
															if !e.actions.is_empty() {
																parts.push(t!("{0} actions", 0 = e.actions.len()));
															}
															if !e.predicate.trim().is_empty() {
																parts.push(t!("filtered").to_owned());
															}
															parts.join(" · ")
														})
														.unwrap_or_default()
												})
										}}
									</span>
								</summary>
								<p class="hint">{description}</p>
								<label>
									{t!("Filter (WHERE)")}
									<input
										aria-label=filter_label
										disabled=move || !editable()
										prop:value=move || {
											session
												.with(|s| {
													find(s).and_then(|i| s.events.get(i)).map(|e| e.predicate.clone()).unwrap_or_default()
												})
										}
										on:input=move |ev| {
											let v = event_target_value(&ev);
											session
												.update(|s| {
													if let Some(e) = find(s).and_then(|i| s.events.get_mut(i)) {
														e.predicate = v;
													}
												});
										}
									/>
								</label>
								<div class="tags">
									{move || {
										session
											.with(|s| find(s).and_then(|i| s.events.get(i)).map(|e| e.actions.clone()).unwrap_or_default())
											.into_iter()
											.map(|a| {
												let gone = a.clone();
												let aria = t!("Remove {0}", 0 = a.clone());
												view! {
													<span class="tag">
														{a}
														<button
															class="ghost"
															aria-label=aria
															disabled=move || !editable()
															on:click=move |_| {
																let gone = gone.clone();
																session
																	.update(|s| {
																		if let Some(e) = find(s).and_then(|i| s.events.get_mut(i)) {
																			e.actions.retain(|x| *x != gone);
																		}
																	});
															}
														>
															{icon("x")}
														</button>
													</span>
												}
											})
											.collect_view()
									}}
								</div>
								<div class="inline-fields">
									<label>
										{t!("Add an action")}
										<select disabled=move || !editable() on:change=move |ev| action_pick.set(event_target_value(&ev))>
											<option value="" prop:selected=move || action_pick.with(String::is_empty)>
												{t!("(pick one)")}
											</option>
											{actions
												.with_value(|all| {
													all
														.iter()
														.map(|a| {
															let full = a.full_name();
															let me = full.clone();
															let value = full.clone();
															view! {
																<option
																	value=value
																	title=a.description.clone()
																	prop:selected=move || action_pick.with(|p| *p == me)
																>
																	{full}
																</option>
															}
														})
														.collect_view()
												})}
										</select>
									</label>
									<button
										class="ghost"
										disabled=move || !editable() || action_pick.with(String::is_empty)
										on:click=move |_| {
											let a = action_pick.get_untracked();
											session
												.update(|s| {
													if let Some(e) = find(s).and_then(|i| s.events.get_mut(i)) && !e.actions.contains(&a) {
														e.actions.push(a);
														e.actions.sort();
													}
												});
											action_pick.set(String::new());
										}
									>
										{icon("plus")}
										{t!("Add")}
									</button>
									<button
										class="ghost"
										disabled=move || !editable()
										on:click=move |_| {
											session
												.update(|s| {
													if let Some(i) = find(s) {
														s.events.remove(i);
													}
												});
											crate::features::admin::job::focus_id(format!("xe-add-event-{doc}"));
										}
									>
										{icon("trash-2")}
										{t!("Remove the event")}
									</button>
								</div>
							</details>
						}
					}
				</For>
				<div class="inline-fields">
					<label>
						{t!("Add an event")}
						<input
							id=format!("xe-add-event-{doc}")
							list=format!("xe-events-{doc}")
							disabled=move || !editable()
							prop:value=move || adding.get()
							on:input=move |ev| adding.set(event_target_value(&ev))
							on:keydown=move |ev| {
								if ev.key() == "Enter" {
									add_event();
								}
							}
						/>
					</label>
					<datalist id=format!(
						"xe-events-{doc}",
					)>
						{events.with_value(|all| all.iter().map(|e| view! { <option value=e.full_name() /> }).collect_view())}
					</datalist>
					<button
						class="ghost"
						disabled=move || {
							!editable()
								|| {
									let wanted = adding.get().trim().to_lowercase();
									!events.with_value(|all| all.iter().any(|e| e.full_name().to_lowercase() == wanted))
								}
						}
						on:click=move |_| add_event()
					>
						{icon("plus")}
						{t!("Add")}
					</button>
				</div>
			</fieldset>
			<fieldset class="card">
				<legend>{t!("Where it keeps them")}</legend>
				<label class="check">
					<input
						type="checkbox"
						disabled=move || !editable()
						prop:checked=move || session.with(|s| file_target(s).is_some())
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							session
								.update(|s| {
									match (on, file_target(s)) {
										(true, None) => {
											s.targets
												.push(XeTarget::EventFile {
													file: ssmw_domain::xevents::default_file(&s.name),
													max_file_size_mb: 0,
													max_rollover_files: 0,
												});
										}
										(false, Some(i)) => {
											s.targets.remove(i);
										}
										_ => {}
									}
								});
						}
					/>
					{t!("In event files")}
				</label>
				<Show when=move || session.with(|s| file_target(s).is_some())>
					<div class="form-grid">
						<label>
							{t!("File name")}
							<input
								disabled=move || !editable()
								prop:value=move || {
									session
										.with(|s| match file_target(s).map(|i| &s.targets[i]) {
											Some(XeTarget::EventFile { file, .. }) => file.clone(),
											_ => String::new(),
										})
								}
								on:input=move |ev| {
									let v = event_target_value(&ev);
									session
										.update(|s| {
											if let Some(i) = file_target(s) && let XeTarget::EventFile { file, .. } = &mut s.targets[i] {
												*file = v;
											}
										});
								}
							/>
						</label>
						{target_number(
							t!("Largest file (MB, 0: 1 GB)"),
							file_target,
							|t| match t {
								XeTarget::EventFile { max_file_size_mb, .. } => *max_file_size_mb,
								_ => 0,
							},
							|t, v| {
								if let XeTarget::EventFile { max_file_size_mb, .. } = t {
									*max_file_size_mb = v;
								}
							},
						)}
						{target_number(
							t!("Files kept (0: 5)"),
							file_target,
							|t| match t {
								XeTarget::EventFile { max_rollover_files, .. } => *max_rollover_files,
								_ => 0,
							},
							|t, v| {
								if let XeTarget::EventFile { max_rollover_files, .. } = t {
									*max_rollover_files = v;
								}
							},
						)}
					</div>
					<p class="hint">{t!("A name without a folder goes to {0}", 0 = log_folder.clone())}</p>
				</Show>
				<label class="check">
					<input
						type="checkbox"
						disabled=move || !editable()
						prop:checked=move || session.with(|s| ring_target(s).is_some())
						on:change=move |ev| {
							let on = event_target_checked(&ev);
							session
								.update(|s| {
									match (on, ring_target(s)) {
										(true, None) => {
											s.targets
												.push(XeTarget::RingBuffer {
													max_memory_kb: 0,
													max_events: 0,
												});
										}
										(false, Some(i)) => {
											s.targets.remove(i);
										}
										_ => {}
									}
								});
						}
					/>
					{t!("In memory (ring buffer: the latest ones)")}
				</label>
				<Show when=move || session.with(|s| ring_target(s).is_some())>
					<div class="form-grid">
						{target_number(
							t!("Memory (KB, 0: the session's)"),
							ring_target,
							|t| match t {
								XeTarget::RingBuffer { max_memory_kb, .. } => *max_memory_kb,
								_ => 0,
							},
							|t, v| {
								if let XeTarget::RingBuffer { max_memory_kb, .. } = t {
									*max_memory_kb = v;
								}
							},
						)}
						{target_number(
							t!("Events kept (0: 1000)"),
							ring_target,
							|t| match t {
								XeTarget::RingBuffer { max_events, .. } => *max_events,
								_ => 0,
							},
							|t, v| {
								if let XeTarget::RingBuffer { max_events, .. } = t {
									*max_events = v;
								}
							},
						)}
					</div>
				</Show>
				{move || {
					session
						.with(|s| {
							s.targets
								.iter()
								.filter(|t| matches!(t, XeTarget::Other { .. }))
								.map(|t| view! { <p class="hint">{t!("{0} (kept as it is)", 0 = t.full_name())}</p> })
								.collect_view()
						})
				}}
			</fieldset>
			<details class="card">
				<summary>{t!("Advanced")}</summary>
				<div class="form-grid">
					{number(t!("Memory (KB)"), |s| s.options.max_memory_kb, |s, v| s.options.max_memory_kb = v)}
					{number(
						t!("Dispatch latency (seconds, 0: none)"),
						|s| s.options.max_dispatch_latency_s,
						|s, v| s.options.max_dispatch_latency_s = v,
					)} {number(t!("Largest event (KB)"), |s| s.options.max_event_size_kb, |s, v| s.options.max_event_size_kb = v)}
					<label>
						{t!("When it can't keep up")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								if let Some((r, _)) = RETENTIONS.iter().find(|(_, k)| *k == v) {
									session.update(|s| s.options.retention = *r);
								}
							}
						>
							{RETENTIONS
								.iter()
								.map(|(r, k)| {
									let me = *r;
									view! {
										<option value=*k prop:selected=move || session.with(|s| s.options.retention == me)>
											{retention_text(*r)}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
					<label>
						{t!("Buffers")}
						<select
							disabled=move || !editable()
							on:change=move |ev| {
								let v = event_target_value(&ev);
								if let Some((p, _)) = PARTITIONS.iter().find(|(_, k)| *k == v) {
									session.update(|s| s.options.partition = *p);
								}
							}
						>
							{PARTITIONS
								.iter()
								.map(|(p, k)| {
									let me = *p;
									view! {
										<option value=*k prop:selected=move || session.with(|s| s.options.partition == me)>
											{partition_text(*p)}
										</option>
									}
								})
								.collect_view()}
						</select>
					</label>
				</div>
				{move || {
					running()
						.then(|| {
							view! {
								<p class="hint">
									{t!("These options change only while it is stopped: Apply stops it and starts it again.")}
								</p>
							}
						})
				}}
			</details>
		}
		.into_any()
	};

	view! {
		<div class="page-form login-page" role="form" aria-label=move || xe_title(before().map(|s| s.name).as_deref())>
			<header class="page-head">
				<h2>{move || xe_title(before().map(|s| s.name).as_deref())}</h2>
				{move || running().then(|| view! { <span class="hint">{t!("Running")}</span> })}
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
				<Show when=move || before().is_some()>
					<button
						class="flat"
						on:click=move |_| {
							if let Some(b) = before() {
								docs.open_xe_data(connection, b.name);
							}
						}
					>
						{icon("activity")}
						{t!("Watch Live Data")}
					</button>
				</Show>
				<Show when=move || can_change && !sent.get() && before().is_some()>
					<button class="flat" on:click=move |_| drop()>
						{icon("trash-2")}
						{t!("Delete…")}
					</button>
				</Show>
				<div class="page-status" aria-live="polite">
					{move || {
						if sent.get() {
							return Some(
								view! { <p class="hint">{t!("Running in a query window: Refresh to see the result.")}</p> }.into_any(),
							);
						}
						if form.with(|f| !matches!(f, Some(Ok(_)))) {
							return None;
						}
						if let Some(n) = note.get() {
							return Some(
								view! {
									<p class="warning" role="status">
										{n}
									</p>
								}
									.into_any(),
							);
						}
						let problems = problems();
						(!problems.is_empty())
							.then(|| {
								view! {
									<ul class="problems">
										{problems.into_iter().map(|p| view! { <li>{known(&p)}</li> }).collect_view()}
									</ul>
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
