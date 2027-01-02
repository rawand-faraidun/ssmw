//! The full value of a grid cell (Show the whole value). `xml` and JSON values (by type, by SQL Server's `FOR XML` /
//! `FOR JSON` column name, or by their look) are shown indented, like SSMS opens them in an editor; the stored text
//! is one click away and either can be saved to a file.

use leptos::prelude::*;
use ssmw_ui_kit::Dialog;

use crate::features::query::pretty::{self, Kind};
use crate::files::download;

/// What the viewer shows: the column, its SQL type and the value as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CellValue {
	pub(crate) column: String,
	pub(crate) type_name: String,
	pub(crate) text: String,
}

#[component]
pub(crate) fn CellViewer(value: CellValue, on_close: Callback<()>) -> impl IntoView {
	let CellValue {
		column,
		type_name,
		text,
	} = value;
	let kind = pretty::detect(&type_name, &column, &text);
	let pretty = kind.map(|k| pretty::format(k, &text));
	let formatted = RwSignal::new(pretty.is_some());
	let shown = StoredValue::new((text, pretty));
	let current = move || {
		shown.with_value(|(raw, pretty)| if formatted.get() { pretty.clone() } else { None }.unwrap_or_else(|| raw.clone()))
	};
	let extension = match kind {
		Some(Kind::Xml) => "xml",
		Some(Kind::Json) => "json",
		None => "txt",
	};
	let title = if column.is_empty() || pretty::split_result(&column).is_some() {
		match kind {
			Some(Kind::Xml) => "XML".to_owned(),
			Some(Kind::Json) => "JSON".to_owned(),
			None => t!("(No column name)").to_owned(),
		}
	} else {
		column.clone()
	};
	let file = format!(
		"{}.{extension}",
		title
			.chars()
			.map(|c| if c.is_alphanumeric() || c == '_' || c == '-' {
				c
			} else {
				'_'
			})
			.collect::<String>()
	);
	let save = move |_| download(&file, untrack(current).as_bytes());
	view! {
		<Dialog label=t!("Cell value") class="cell-viewer" on_close=on_close>
			<h2>{title} {(!type_name.is_empty()).then(|| view! { <span class="hint">{format!(" {type_name}")}</span> })}</h2>
			<pre tabindex="0">{current}</pre>
			<div class="modal-actions">
				{kind
					.map(|_| {
						view! {
							<button
								class="ghost"
								aria-pressed=move || formatted.get().to_string()
								title=t!("Indented, or exactly as stored")
								on:click=move |_| formatted.update(|f| *f = !*f)
							>
								{t!("Formatted")}
							</button>
						}
					})} <button title=t!("Download what is shown") on:click=save>
					{t!("Save…")}
				</button> <button class="primary" on:click=move |_| on_close.run(())>
					{t!("Close")}
				</button>
			</div>
		</Dialog>
	}
}
