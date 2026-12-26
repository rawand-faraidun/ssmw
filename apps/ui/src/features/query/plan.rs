//! Execution plan tab: each statement's operator tree drawn like SSMS (the statement on the left, data flowing in
//! from the right), with cost share, rows and warnings per operator, missing index suggestions (Script), and a card
//! with the clicked operator's properties.

#![allow(clippy::cast_precision_loss, reason = "row counts and positions are only drawn")]

use leptos::html;
use leptos::prelude::*;
use ssmw_domain::plan::{Operator, Plan, PropertyPair, Statement, compare, operator_counts, operator_key};
use ssmw_ui_kit::{icon, known};

use crate::settings::rem;

/// A node: a square icon with its texts under it, centered in the column.
const NODE_W: f64 = 168.0;
const NODE_H: f64 = 140.0;
const BOX: f64 = 44.0;
const GAP_X: f64 = 6.0;
const GAP_Y: f64 = 8.0;
/// Around the drawing.
const EDGE: f64 = 20.0;
/// The card with an operator's properties.
const CARD_W: f64 = 372.0;

/// An operator placed on the drawing.
#[derive(Debug, Clone)]
struct Placed {
	x: f64,
	y: f64,
	op: Operator,
}

/// Lays out the tree: depth → column, leaves → rows, a parent on the row of its first child (as SSMS does).
fn layout(root: &Operator) -> (Vec<Placed>, Vec<(usize, usize)>, f64, f64) {
	fn place(
		op: &Operator,
		depth: usize,
		next_row: &mut usize,
		nodes: &mut Vec<Placed>,
		edges: &mut Vec<(usize, usize)>,
	) -> usize {
		let me = nodes.len();
		nodes.push(Placed {
			x: 0.0,
			y: 0.0,
			op: Operator {
				children: Vec::new(),
				..op.clone()
			},
		});
		let mut first_row = None;
		for child in &op.children {
			let c = place(child, depth + 1, next_row, nodes, edges);
			edges.push((me, c));
			first_row.get_or_insert(c);
		}
		let row = first_row.map_or_else(
			|| {
				let r = *next_row as f64;
				*next_row += 1;
				r
			},
			|c| (nodes[c].y - EDGE) / (NODE_H + GAP_Y),
		);
		let x = EDGE + depth as f64 * (NODE_W + GAP_X);
		nodes[me].x = x;
		nodes[me].y = EDGE + row * (NODE_H + GAP_Y);
		me
	}
	let (mut nodes, mut edges, mut rows) = (Vec::new(), Vec::new(), 0_usize);
	place(root, 0, &mut rows, &mut nodes, &mut edges);
	let width = nodes.iter().map(|n| n.x + NODE_W).fold(0.0, f64::max) + EDGE;
	let height = nodes.iter().map(|n| n.y + NODE_H).fold(0.0, f64::max) + EDGE;
	(nodes, edges, width, height)
}

fn rows_text(n: f64) -> String {
	if n >= 1_000_000.0 {
		format!("{:.1} M", n / 1_000_000.0)
	} else if n >= 10_000.0 {
		format!("{:.0} k", n / 1000.0)
	} else if n.fract() == 0.0 {
		format!("{n:.0}")
	} else {
		format!("{n:.1}")
	}
}

/// The short object name SSMS shows under an operator: `[Table].[Index]`.
fn short_object(object: &str) -> String {
	let parts: Vec<&str> = object.split("].[").collect();
	match parts.as_slice() {
		[.., table, index] if parts.len() >= 4 => format!("[{}].[{}", table.trim_start_matches('['), index),
		_ => object.to_owned(),
	}
}

fn clip(text: &str, max: usize) -> String {
	if text.chars().count() <= max {
		text.to_owned()
	} else {
		format!("{}…", text.chars().take(max - 1).collect::<String>())
	}
}

/// The icon standing for an operator.
fn operator_icon(op: &Operator) -> &'static str {
	let name = op.physical.as_str();
	let has = |t: &str| name.contains(t);
	if op.node_id == u32::MAX {
		return "op-statement";
	}
	if has("Remote") {
		"op-remote"
	} else if has("Lookup") {
		if has("RID") { "op-rid-lookup" } else { "op-key-lookup" }
	} else if has("Columnstore") {
		"op-columnstore"
	} else if has("Delete") {
		"op-delete"
	} else if has("Insert") && !has("Inserted Scan") {
		"op-insert"
	} else if has("Update") || has("Merge") && !has("Merge Join") && !has("Merge Interval") {
		"op-update"
	} else if has("Spool") {
		"op-spool"
	} else if has("Clustered Index Seek") {
		"op-clustered-seek"
	} else if has("Clustered Index Scan") {
		"op-clustered-scan"
	} else if has("Index Seek") {
		"op-index-seek"
	} else if has("Index Scan") {
		"op-index-scan"
	} else if has("Constant Scan") {
		"op-constant-scan"
	} else if has("Scan") {
		"op-table-scan"
	} else if has("Nested Loops") {
		"op-nested-loops"
	} else if has("Merge") {
		"op-merge-join"
	} else if has("Adaptive Join") {
		"op-adaptive-join"
	} else if op.logical.contains("Aggregate") || has("Aggregate") {
		"op-aggregate"
	} else if has("Hash Match") || has("Join") {
		"op-hash-match"
	} else if has("Sort") {
		"op-sort"
	} else if has("Top") {
		"op-top"
	} else if has("Filter") {
		"op-filter"
	} else if has("Compute") {
		"op-compute"
	} else if has("Parallelism") {
		match op.logical.as_str() {
			"Gather Streams" => "op-gather",
			"Distribute Streams" => "op-distribute",
			_ => "op-repartition",
		}
	} else if has("Concatenation") || name == "Sequence" {
		"op-concatenation"
	} else if has("Segment") {
		"op-segment"
	} else if has("Sequence Project") || has("Window") {
		"op-window"
	} else if has("Assert") {
		"op-assert"
	} else if has("Bitmap") {
		"op-bitmap"
	} else if has("function") || has("UDX") {
		"op-function"
	} else {
		"op-operator"
	}
}

/// The statement itself as the tree's root, as SSMS draws it (the showplan's own root is the first operator).
fn with_statement(statement: &Statement, root: &Operator) -> Operator {
	Operator {
		node_id: u32::MAX,
		physical: statement.kind.clone(),
		logical: statement.kind.clone(),
		estimated_rows: statement.estimated_rows,
		subtree_cost: statement.cost,
		own_cost: 0.0,
		parallel: false,
		actual_rows: root.actual_rows,
		actual_executions: None,
		object: None,
		warnings: statement.warnings.clone(),
		properties: statement.properties.clone(),
		children: vec![root.clone()],
	}
}

/// `1,187 of 1,206 (98%)`, and whether the estimate was far off (tenfold, or double with many rows).
fn rows_line(op: &Operator) -> (String, bool) {
	let Some(actual) = op.actual_rows else {
		let rows = rows_text(op.estimated_rows);
		return (
			if rows == "1" {
				t!("1 row").to_owned()
			} else {
				t!("{rows} rows", rows = rows)
			},
			false,
		);
	};
	let estimated = op.expected_rows();
	let share = actual as f64 / estimated * 100.0;
	(
		t!(
			"{0} of {1} ({share}%)",
			0 = rows_text(actual as f64),
			1 = rows_text(estimated),
			share = format_args!("{:.0}", share)
		),
		op.estimate_is_off(),
	)
}

fn operator_card(op: &Operator, cost: f64, close: RwSignal<Option<usize>>, at: (f64, f64)) -> impl IntoView + use<> {
	let fact = |name: &'static str, value: Option<String>| {
		value.map(|v| {
			view! {
				<tr>
					<td>{name}</td>
					<td>{v}</td>
				</tr>
			}
		})
	};
	let sub = (op.logical != op.physical).then(|| op.logical.clone());
	// Beside its operator, which can be past the edge of a small pane.
	let card = NodeRef::<html::Aside>::new();
	Effect::new(move |_| {
		if let Some(el) = card.get() {
			let nearest = web_sys::ScrollIntoViewOptions::new();
			nearest.set_block(web_sys::ScrollLogicalPosition::Nearest);
			nearest.set_inline(web_sys::ScrollLogicalPosition::Nearest);
			el.scroll_into_view_with_scroll_into_view_options(&nearest);
		}
	});
	view! {
		<aside
			node_ref=card
			class="plan-card"
			aria-label=t!("Operator properties")
			style:inset-inline-start=rem(at.0)
			style:top=rem(at.1)
		>
			<header>
				<h3>{op.physical.clone()}</h3>
				<button class="icon-only" aria-label=t!("Close the properties") on:click=move |_| close.set(None)>
					{icon("x")}
				</button>
			</header>
			{sub.map(|s| view! { <p>{s}</p> })}
			{op.warnings.iter().map(|w| view! { <p class="warning">{icon("triangle-alert")} {known(w)}</p> }).collect_view()}
			<table class="plan-properties">
				<tbody>
					{fact(t!("Cost"), Some(format!("{cost:.0}%")))}
					{fact(t!("Actual rows"), op.actual_rows.map(crate::features::query::results::thousands))}
					{fact(t!("Estimated rows"), Some(rows_text(op.estimated_rows)))}
					{fact(t!("Times run"), op.actual_executions.map(crate::features::query::results::thousands))}
					{fact(t!("Object"), op.object.clone())}
				</tbody>
			</table>
			<details>
				<summary>{t!("Everything the plan says about it")}</summary>
				<table class="plan-properties">
					<tbody>
						{op
							.properties
							.iter()
							.map(|(k, v)| {
								view! {
									<tr>
										<td>{k.clone()}</td>
										<td>{v.clone()}</td>
									</tr>
								}
							})
							.collect_view()}
					</tbody>
				</table>
			</details>
		</aside>
	}
}

#[component]
fn StatementPlan(
	index: usize,
	statement: Statement,
	batch_cost: f64,
	zoom: RwSignal<f64>,
	on_script: Callback<String>,
	/// Operators (by what they do and to what) the plan it is compared with doesn't have: outlined.
	#[prop(optional)]
	unmatched: Vec<(String, Option<String>)>,
	/// The drawing's name for screen readers, when there is more than one on the page.
	#[prop(optional)]
	name: Option<String>,
) -> impl IntoView {
	let selected = RwSignal::new(None::<usize>);
	let share = if batch_cost > 0.0 {
		statement.cost / batch_cost * 100.0
	} else {
		100.0
	};
	let header = t!(
		"Query {0}: query cost (relative to the batch): {share}%",
		0 = index + 1,
		share = format_args!("{:.0}", share)
	);
	let total = statement.cost;
	let cost_of = move |op: &Operator| if total > 0.0 { op.own_cost / total * 100.0 } else { 0.0 };
	let drawing = statement.root.as_ref().map(|root| {
		let (nodes, edges, width, height) = layout(&with_statement(&statement, root));
		let most = nodes.iter().map(|n| cost_of(&n.op)).fold(0.0, f64::max);
		// Several data flows into one operator arrive under each other.
		let mut arrived = vec![0_u32; nodes.len()];
		let edge_views = edges
			.iter()
			.map(|(p, c)| {
				let (parent, child) = (&nodes[*p], &nodes[*c]);
				let nth = f64::from(arrived[*p].min(2));
				arrived[*p] += 1;
				let rows = child.op.actual_rows.map_or(child.op.estimated_rows, |r| r as f64);
				let thick = (1.0 + rows.max(1.0).log10()).min(8.0);
				let head = thick / 2.0 + 4.0;
				let many = edges.iter().filter(|(q, _)| q == p).count() > 1;
				let y1 = parent.y + BOX / 2.0 + if many { nth.mul_add(16.0, -8.0) } else { 0.0 };
				let x1 = parent.x + f64::midpoint(NODE_W, BOX) + 8.0;
				let (x2, y2) = (child.x + (NODE_W - BOX) / 2.0 - 8.0, child.y + BOX / 2.0);
				let (tip, turn) = (x1 + head * 1.4, nth.mul_add(-10.0, x1 + 52.0));
				let line = if child.y > parent.y {
					format!("M {tip} {y1} H {turn} V {y2} H {x2}")
				} else {
					format!("M {tip} {y1} H {x2}")
				};
				view! {
					<g class="plan-edge">
						<title>{t!("{rows} rows", rows = rows_text(rows))}</title>
						<path d=line stroke-width=format!("{thick:.1}") />
						<polygon points=format!("{x1},{y1} {tip},{} {tip},{}", y1 - head, y1 + head) />
					</g>
				}
			})
			.collect_view();
		let node_views = nodes
			.iter()
			.enumerate()
			.map(|(i, n)| {
				let op = &n.op;
				let cost = cost_of(op);
				let costly = cost >= 20.0 && cost >= most;
				let only_here = unmatched.contains(&operator_key(op));
				let (rows, off) = rows_line(op);
				let mut label = t!(
					"{0}, cost {cost}%, {rows}",
					0 = op.physical,
					cost = format_args!("{:.0}", cost),
					rows = rows
				);
				if only_here {
					label.push_str(t!(", not in the other plan"));
				}
				let logical = (op.logical != op.physical).then(|| format!("({})", op.logical));
				let object = op.object.as_deref().map(short_object);
				let (x, y) = (n.x, n.y);
				view! {
					<button
						class="plan-node"
						class:costly=costly
						class:unmatched=only_here
						aria-pressed=move || (selected.get() == Some(i)).to_string()
						aria-label=label
						style:inset-inline-start=rem(x)
						style:top=rem(y)
						on:click=move |_| selected.update(|s| *s = if *s == Some(i) { None } else { Some(i) })
					>
						<span class="plan-box">
							{icon(operator_icon(op))}
							{(!op.warnings.is_empty()).then(|| view! { <span class="plan-warn">{icon("triangle-alert")}</span> })}
						</span>
						<strong>{op.physical.clone()} {op.parallel.then_some(" ⇉")}</strong>
						{object.or(logical).map(|t| view! { <span>{t}</span> })}
						<span class="plan-cost">{t!("Cost: {cost}%", cost = format_args!("{:.0}", cost))}</span>
						<span class:plan-off=off>{rows}</span>
					</button>
				}
			})
			.collect_view();
		let stage_height = height.max(300.0);
		view! {
			<div
				class="plan-canvas"
				on:keydown=move |ev| {
					if ev.key() == "Escape" && selected.get_untracked().is_some() {
						ev.stop_propagation();
						selected.set(None);
					}
				}
			>
				<div
					class="plan-stage"
					role="group"
					aria-label=name.unwrap_or_else(|| t!("Execution plan").to_owned())
					style:width=rem(width)
					style:height=rem(stage_height)
					style:zoom=move || format!("{:.2}", zoom.get())
				>
					<svg
						style:width=rem(width)
						style:height=rem(height)
						viewBox=format!("0 0 {width} {height}")
						aria-hidden="true"
					>
						{edge_views}
					</svg>
					{node_views}
					{move || {
						let i = selected.get()?;
						let n = nodes.get(i)?;
						let x = if n.x > CARD_W { n.x - CARD_W + 30.0 } else { n.x + NODE_W - 10.0 };
						let y = n.y.min((stage_height - 290.0).max(10.0));
						Some(operator_card(&n.op, cost_of(&n.op), selected, (x, y)))
					}}
				</div>
			</div>
		}
	});
	view! {
		<section class="plan-statement">
			<div class="plan-about">
				<p class="plan-header">{header}</p>
				<pre class="plan-text">{clip(&statement.text, 600)}</pre>
				{statement
					.warnings
					.iter()
					.map(|w| view! { <p class="warning">{icon("triangle-alert")} {known(w)}</p> })
					.collect_view()}
				{statement
					.missing_indexes
					.iter()
					.map(|m| {
						let script = ssmw_scripting::plan::missing_index_script(m);
						let keys: Vec<String> = m.equality.iter().chain(&m.inequality).cloned().collect();
						view! {
							<div class="plan-missing">
								<p>
									{t!(
										"Missing index (impact {impact}%): {sql}",
										impact = format_args!("{:.0}", m.impact),
										sql = format!(
											"CREATE NONCLUSTERED INDEX ON {}.{} ({}){}",
											m.schema,
											m.table,
											keys.join(", "),
											if m.include.is_empty() { String::new() } else { format!(" INCLUDE ({})", m.include.join(", ")) },
										),
									)}
								</p>
								<button on:click=move |_| {
									on_script.run(script.clone());
								}>{icon("file-code")} {t!("Open as script")}</button>
							</div>
						}
					})
					.collect_view()}
			</div>
			{drawing}
		</section>
	}
}

/// Every plan of the last run (one per statement that had one).
/// Showplan XML one tag per line, indented two spaces a level (SQL Server sends it as one line). Quotes are respected,
/// so a `>` in an attribute value doesn't end its tag; text between tags gets a line of its own.
fn indent_xml(xml: &str) -> String {
	let mut out = String::with_capacity(xml.len() + xml.len() / 4);
	let mut depth = 0_usize;
	let line = |out: &mut String, depth: usize, token: &str| {
		if !out.is_empty() {
			out.push('\n');
		}
		out.extend(std::iter::repeat_n("  ", depth));
		out.push_str(token);
	};
	let mut rest = xml;
	while !rest.is_empty() {
		if rest.starts_with('<') {
			let mut quote = None;
			let end = rest
				.char_indices()
				.find(|&(_, c)| match quote {
					Some(q) if c == q => {
						quote = None;
						false
					}
					Some(_) => false,
					None if c == '"' || c == '\'' => {
						quote = Some(c);
						false
					}
					None => c == '>',
				})
				.map_or(rest.len(), |(i, _)| i + 1);
			let tag = &rest[..end];
			rest = &rest[end..];
			if tag.starts_with("</") {
				depth = depth.saturating_sub(1);
				line(&mut out, depth, tag);
			} else if tag.starts_with("<?") || tag.starts_with("<!") || tag.ends_with("/>") {
				line(&mut out, depth, tag);
			} else {
				line(&mut out, depth, tag);
				depth += 1;
			}
		} else {
			let end = rest.find('<').unwrap_or(rest.len());
			let text = rest[..end].trim();
			if !text.is_empty() {
				line(&mut out, depth, text);
			}
			rest = &rest[end..];
		}
	}
	out
}

#[component]
pub(crate) fn PlanView(#[prop(into)] plans: Signal<Vec<Plan>>, on_script: Callback<String>) -> impl IntoView {
	let zoom = RwSignal::new(1.0_f64);
	let body = NodeRef::<html::Div>::new();
	let unit = crate::settings::use_unit();
	let step = move |by: f64| zoom.update(|z| *z = (*z * by).clamp(0.3, 2.0));
	// The plans' XML instead of their graphs (SSMS's Show Execution Plan XML).
	let xml = RwSignal::new(false);
	// So the widest plan is as wide as the window, never larger than life.
	let fit = move |_| {
		let widest = plans.with_untracked(|p| {
			p.iter()
				.flat_map(|p| &p.statements)
				.filter_map(|s| s.root.as_ref().map(|r| layout(&with_statement(s, r)).2))
				.fold(1.0, f64::max)
		});
		if let Some(el) = body.get_untracked() {
			zoom.set((f64::from(el.client_width()) / (widest * unit.get_untracked())).clamp(0.3, 1.0));
		}
	};
	let save = move || {
		let plans = plans.get();
		let many = plans.len() > 1;
		plans
			.into_iter()
			.enumerate()
			.map(|(i, plan)| {
				let name = format!("plan-{}.sqlplan", i + 1);
				view! {
					<button
						class="flat"
						title=t!("Save as a .sqlplan file (opens in SSMS too)")
						on:click=move |_| crate::files::download(&name, plan.xml.as_bytes())
					>
						{icon("download")}
						{if many { t!("Save plan {0}", 0 = i + 1) } else { t!("Save plan").to_owned() }}
					</button>
				}
			})
			.collect_view()
	};
	view! {
		<div class="plan-view" node_ref=body>
			<div class="plan-tools" role="toolbar" aria-label=t!("Plan")>
				<button
					class="flat"
					aria-pressed=move || xml.get().to_string()
					title=t!("Show the plan's XML")
					on:click=move |_| xml.update(|x| *x = !*x)
				>
					{icon("file-code")}
					{t!("XML")}
				</button>
				<button class="flat" hidden=move || xml.get() on:click=move |_| step(0.8)>
					{icon("zoom-out")}
					{t!("Zoom out")}
				</button>
				<button class="flat" hidden=move || xml.get() on:click=move |_| step(1.25)>
					{icon("zoom-in")}
					{t!("Zoom in")}
				</button>
				<button class="flat" hidden=move || xml.get() on:click=fit>
					{icon("maximize")}
					{t!("Fit")}
				</button>
				{save}
			</div>
			{move || {
				let plans = plans.get();
				if xml.get() {
					let many = plans.len() > 1;
					return plans
						.into_iter()
						.enumerate()
						.map(|(i, plan)| {
							let text = indent_xml(&plan.xml);
							let copied = text.clone();
							view! {
								<section class="plan-xml">
									<div class="section-head">
										<h3>{if many { t!("Plan {0}", 0 = i + 1) } else { t!("Plan").to_owned() }}</h3>
										<button class="flat" on:click=move |_| crate::files::copy_text(&copied)>
											{icon("copy")}
											{t!("Copy XML")}
										</button>
									</div>
									<pre dir="ltr" tabindex="0">
										{text}
									</pre>
								</section>
							}
						})
						.collect_view()
						.into_any();
				}
				let statements: Vec<Statement> = plans
					.iter()
					.flat_map(|p| p.statements.iter().filter(|s| s.root.is_some()).cloned())
					.collect();
				let batch: f64 = statements.iter().map(|s| s.cost).sum();
				if statements.is_empty() {
					return view! { <p class="empty">{t!("No execution plan yet.")}</p> }.into_any();
				}
				statements
					.into_iter()
					.enumerate()
					.map(|(i, s)| {
						view! { <StatementPlan index=i statement=s batch_cost=batch zoom=zoom on_script=on_script /> }
					})
					.collect_view()
					.into_any()
			}}
		</div>
	}
}

/// A property row of a comparison: the two values, and whether they differ.
fn compare_row(pair: PropertyPair, name: String, differences: RwSignal<bool>) -> impl IntoView {
	let differs = pair.differs();
	let shown = |v: Option<String>| v.unwrap_or_else(|| "—".to_owned());
	view! {
		<tr class:differs=differs hidden=move || differences.get() && !differs>
			<th scope="row">
				<bdi>{name}</bdi>
				{differs.then(|| view! { <span class="visually-hidden">{t!(" (differs)")}</span> })}
			</th>
			<td>
				<bdi>{shown(pair.left)}</bdi>
			</td>
			<td>
				<bdi>{shown(pair.right)}</bdi>
			</td>
		</tr>
	}
}

fn pair(name: &str, left: String, right: String) -> PropertyPair {
	PropertyPair {
		name: name.to_owned(),
		left: Some(left),
		right: Some(right),
	}
}

fn warnings(s: &Statement) -> String {
	if s.warnings.is_empty() {
		"—".to_owned()
	} else {
		s.warnings.iter().map(|w| known(w)).collect::<Vec<_>>().join("; ")
	}
}

fn operator_total(s: &Statement) -> usize {
	operator_counts(s).iter().map(|(_, n)| n).sum()
}

/// One statement of each plan, compared: properties, operators that differ, and both graphs.
#[allow(clippy::too_many_arguments, reason = "a view's inputs")]
fn statement_compare(
	index: usize,
	many: bool,
	left: Statement,
	right: Statement,
	names: (String, String),
	differences: RwSignal<bool>,
	zoom: RwSignal<f64>,
	on_script: Callback<String>,
) -> impl IntoView {
	let c = compare(&left, &right);
	let (left_name, right_name) = names;
	let mut rows = vec![
		pair(
			t!("Estimated cost"),
			format!("{:.4}", left.cost),
			format!("{:.4}", right.cost),
		),
		pair(
			t!("Estimated rows"),
			rows_text(left.estimated_rows),
			rows_text(right.estimated_rows),
		),
		pair(
			t!("Operators"),
			operator_total(&left).to_string(),
			operator_total(&right).to_string(),
		),
		pair(t!("Warnings"), warnings(&left), warnings(&right)),
		pair(
			t!("Missing indexes"),
			left.missing_indexes.len().to_string(),
			right.missing_indexes.len().to_string(),
		),
	];
	rows.extend(c.properties);
	let any_differs = rows.iter().any(PropertyPair::differs);
	let keys = |s: &Statement| operator_counts(s).into_iter().map(|(k, _)| k).collect::<Vec<_>>();
	let (left_keys, right_keys) = (keys(&left), keys(&right));
	let only_left: Vec<_> = left_keys.iter().filter(|k| !right_keys.contains(k)).cloned().collect();
	let only_right: Vec<_> = right_keys.iter().filter(|k| !left_keys.contains(k)).cloned().collect();
	let operators = if c.operators.is_empty() {
		view! { <p class="hint">{t!("Both plans use the same operators on the same objects.")}</p> }.into_any()
	} else {
		let (l, r) = (left_name.clone(), right_name.clone());
		view! {
			<table class="details-table boxed compare-table">
				<caption>{t!("Operators that differ")}</caption>
				<thead>
					<tr>
						<th scope="col">{t!("Operator")}</th>
						<th scope="col">{t!("Object")}</th>
						<th scope="col" class="num">
							<bdi>{l}</bdi>
						</th>
						<th scope="col" class="num">
							<bdi>{r}</bdi>
						</th>
					</tr>
				</thead>
				<tbody>
					{c
						.operators
						.into_iter()
						.map(|o| {
							view! {
								<tr>
									<th scope="row">{o.physical}</th>
									<td>
										<bdi>{o.object.as_deref().map(short_object)}</bdi>
									</td>
									<td class="num">{o.left}</td>
									<td class="num">{o.right}</td>
								</tr>
							}
						})
						.collect_view()}
				</tbody>
			</table>
		}
		.into_any()
	};
	let (l, r) = (left_name.clone(), right_name.clone());
	let (left_cost, right_cost) = (left.cost, right.cost);
	let left_label = t!("Execution plan, {0}", 0 = left_name.clone());
	let right_label = t!("Execution plan, {0}", 0 = right_name.clone());
	view! {
		<section class="plan-compare-statement">
			{many.then(|| view! { <h3>{t!("Statement {0}", 0 = index + 1)}</h3> })}
			<table class="details-table boxed compare-table">
				<caption>{t!("Plan properties")}</caption>
				<thead>
					<tr>
						<th scope="col">{t!("Property")}</th>
						<th scope="col">
							<bdi>{l}</bdi>
						</th>
						<th scope="col">
							<bdi>{r}</bdi>
						</th>
					</tr>
				</thead>
				<tbody>
					{rows
						.into_iter()
						.map(|p| {
							let name = known(&p.name);
							compare_row(p, name, differences)
						})
						.collect_view()}
				</tbody>
			</table> {(!any_differs).then(|| view! { <p class="hint">{t!("The plans' properties are the same.")}</p> })}
			<p class="hint">
				<span class="unmatched-swatch" aria-hidden="true" />
				{t!("Dashed: an operator the other plan doesn't have (on that object).")}
			</p> {operators} <h3>
				<bdi>{left_name}</bdi>
			</h3>
			<StatementPlan
				index=index
				statement=left
				batch_cost=left_cost
				zoom=zoom
				on_script=on_script
				unmatched=only_left
				name=left_label
			/> <h3>
				<bdi>{right_name}</bdi>
			</h3>
			<StatementPlan
				index=index
				statement=right
				batch_cost=right_cost
				zoom=zoom
				on_script=on_script
				unmatched=only_right
				name=right_label
			/>
		</section>
	}
}

/// Two plans compared (SSMS's Compare Showplan): statement by statement, their properties side by side (only those
/// that differ, unless asked), the operators one has more of, and both graphs with what the other lacks outlined.
#[component]
pub(crate) fn PlanCompare(
	left: Plan,
	right: Plan,
	left_name: String,
	right_name: String,
	on_script: Callback<String>,
) -> impl IntoView {
	let zoom = RwSignal::new(1.0_f64);
	let differences = RwSignal::new(true);
	let step = move |by: f64| zoom.update(|z| *z = (*z * by).clamp(0.3, 2.0));
	let with_plan = |p: Plan| {
		p.statements
			.into_iter()
			.filter(|s| s.root.is_some())
			.collect::<Vec<_>>()
	};
	let (lefts, rights) = (with_plan(left), with_plan(right));
	let pairs = lefts.len().min(rights.len());
	let uneven = (lefts.len() != rights.len()).then(|| {
		t!(
			"The plans have {0} and {1} statements: the first {2} are compared.",
			0 = lefts.len(),
			1 = rights.len(),
			2 = pairs
		)
	});
	let statements = lefts
		.into_iter()
		.zip(rights)
		.enumerate()
		.map(|(i, (l, r))| {
			statement_compare(
				i,
				pairs > 1,
				l,
				r,
				(left_name.clone(), right_name.clone()),
				differences,
				zoom,
				on_script,
			)
		})
		.collect_view();
	view! {
		<div class="plan-view plan-compare">
			<div class="plan-tools" role="toolbar" aria-label=t!("Compare plans")>
				<label class="inline">
					<input type="checkbox" bind:checked=differences />
					{t!("Only differences")}
				</label>
				<button class="flat" on:click=move |_| step(0.8)>
					{icon("zoom-out")}
					{t!("Zoom out")}
				</button>
				<button class="flat" on:click=move |_| step(1.25)>
					{icon("zoom-in")}
					{t!("Zoom in")}
				</button>
			</div>
			{uneven.map(|u| view! { <p class="hint">{u}</p> })}
			{if pairs == 0 {
				view! { <p class="empty">{t!("No statement with a plan to compare.")}</p> }.into_any()
			} else {
				statements.into_any()
			}}
		</div>
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn operator(physical: &str, estimated: f64, actual: Option<u64>) -> Operator {
		Operator {
			node_id: 0,
			physical: physical.into(),
			logical: physical.into(),
			estimated_rows: estimated,
			subtree_cost: 1.0,
			own_cost: 1.0,
			parallel: false,
			actual_rows: actual,
			actual_executions: actual.map(|_| 1),
			object: None,
			warnings: Vec::new(),
			properties: Vec::new(),
			children: Vec::new(),
		}
	}

	#[test]
	fn lays_the_first_child_beside_its_parent() {
		let mut join = operator("Hash Match", 1.0, None);
		join.children = vec![operator("Index Seek", 1.0, None), operator("Table Scan", 1.0, None)];
		let (nodes, edges, _, _) = layout(&join);
		assert_eq!(edges, [(0, 1), (0, 2)]);
		assert!((nodes[0].y - nodes[1].y).abs() < 0.01 && nodes[2].y > nodes[1].y);
		assert!(nodes[1].x > nodes[0].x);
	}

	#[test]
	fn says_when_an_estimate_was_far_off() {
		assert_eq!(
			rows_line(&operator("Sort", 1206.0, Some(1187))),
			("1187 of 1206 (98%)".into(), false)
		);
		assert!(rows_line(&operator("Sort", 81_400.0, Some(284_113))).1);
		assert!(
			!rows_line(&operator("Sort", 1.0, Some(12))).1,
			"a dozen rows are no news"
		);
		assert_eq!(rows_line(&operator("Sort", 3.0, None)).0, "3 rows");
		assert_eq!(rows_line(&operator("Sort", 1.0, None)).0, "1 row");
	}

	#[test]
	fn xml_is_indented_one_tag_a_line() {
		let xml = r#"<?xml version="1.0"?><A x="1>2"><B/><C>text</C></A>"#;
		assert_eq!(
			indent_xml(xml),
			"<?xml version=\"1.0\"?>\n<A x=\"1>2\">\n  <B/>\n  <C>\n    text\n  </C>\n</A>"
		);
		assert_eq!(indent_xml(""), "");
		assert_eq!(indent_xml("</A><B>"), "</A>\n<B>");
	}

	#[test]
	fn every_kind_has_its_icon() {
		let icon = |physical: &str, logical: &str| {
			let mut op = operator(physical, 1.0, None);
			op.logical = logical.into();
			operator_icon(&op)
		};
		let css = include_str!("../../../styles/plan-icons.css");
		for (physical, logical, expected) in [
			("Clustered Index Scan", "Clustered Index Scan", "op-clustered-scan"),
			("Clustered Index Seek", "Clustered Index Seek", "op-clustered-seek"),
			("Index Seek", "Index Seek", "op-index-seek"),
			("Index Scan", "Index Scan", "op-index-scan"),
			("Table Scan", "Table Scan", "op-table-scan"),
			("Key Lookup", "Key Lookup", "op-key-lookup"),
			("RID Lookup", "RID Lookup", "op-rid-lookup"),
			("Stream Aggregate", "Aggregate", "op-aggregate"),
			("Hash Match", "Aggregate", "op-aggregate"),
			("Hash Match", "Inner Join", "op-hash-match"),
			("Merge Join", "Inner Join", "op-merge-join"),
			("Nested Loops", "Inner Join", "op-nested-loops"),
			("Parallelism", "Gather Streams", "op-gather"),
			("Parallelism", "Repartition Streams", "op-repartition"),
			("Table Spool", "Lazy Spool", "op-spool"),
			("Clustered Index Insert", "Insert", "op-insert"),
			("Clustered Index Merge", "Merge", "op-update"),
			("Columnstore Index Scan", "Columnstore Index Scan", "op-columnstore"),
			("Constant Scan", "Constant Scan", "op-constant-scan"),
			("Sequence Project", "Compute Scalar", "op-window"),
			("Something New", "Something New", "op-operator"),
		] {
			let got = icon(physical, logical);
			assert_eq!(got, expected, "{physical} / {logical}");
			assert!(css.contains(&format!(".i-{got} {{")), "{got} has no icon");
		}
		let mut root = operator("SELECT", 1.0, None);
		root.node_id = u32::MAX;
		assert_eq!(operator_icon(&root), "op-statement");
	}
}
