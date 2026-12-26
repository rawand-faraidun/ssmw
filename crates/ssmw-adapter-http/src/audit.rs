//! `GET /api/audit.csv`: the whole audit trail as CSV, for administrators.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use ssmw_domain::audit::{AuditRecord, utc_text};
use ssmw_protocol::ErrorKind;

use crate::AppState;
use crate::api::HttpError;
use crate::auth::current_user;
use ssmw_application::audit::TARGET as AUDIT;

/// The first line (after a byte order mark: spreadsheets then read the file as UTF-8).
const HEADER: &str = "\u{feff}time,user,action,outcome,details,script\r\n";

/// Records read per round trip to the store (scripts can be 64 KiB each).
const CHUNK: u32 = 100;

pub(crate) async fn export(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, HttpError> {
	// Not even a plain navigation from another site: with sign-in off there is no cookie to keep it out.
	if headers
		.get("sec-fetch-site")
		.is_some_and(|v| v.as_bytes() == b"cross-site")
	{
		return Err(HttpError(
			StatusCode::FORBIDDEN,
			ErrorKind::Forbidden,
			"cross-site request refused".into(),
		));
	}
	let user = current_user(&state, &headers).await?.ok_or_else(|| {
		HttpError(
			StatusCode::UNAUTHORIZED,
			ErrorKind::Unauthorized,
			"sign-in required".into(),
		)
	})?;
	let user = state.auth.current(&user).await?;
	// The first page now (`page` checks that they administer SSMW), so a refusal is an error status rather than a
	// broken download.
	let first = state.audit.page(&user, None, "", CHUNK, None).await?;
	tracing::info!(target: AUDIT, user = user.username.as_str(), "audit trail exported");
	let stream = futures_util::stream::unfold(Some((state, user, first, true)), |step| async move {
		let (state, user, page, first_chunk) = step?;
		let mut chunk = String::new();
		if first_chunk {
			chunk.push_str(HEADER);
		}
		for record in &page.records {
			row(&mut chunk, record);
		}
		let next = match (page.more, page.records.last()) {
			(true, Some(last)) => match state.audit.page(&user, Some(last.seq), "", CHUNK, None).await {
				Ok(next) => Some(next),
				Err(err) => {
					tracing::warn!(%err, "audit export stopped early");
					None
				}
			},
			_ => None,
		};
		let rest = next.map(|next| (state, user, next, false));
		Some((Ok::<_, std::io::Error>(Bytes::from(chunk)), rest))
	});
	let mut res = (StatusCode::OK, Body::from_stream(stream)).into_response();
	let h = res.headers_mut();
	h.insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("text/csv; charset=utf-8"),
	);
	h.insert(
		header::CONTENT_DISPOSITION,
		HeaderValue::from_static("attachment; filename=\"ssmw-audit.csv\""),
	);
	h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	Ok(res)
}

fn row(out: &mut String, r: &AuditRecord) {
	let outcome = if r.refused { "refused" } else { "ok" };
	let cells = [
		utc_text(r.at),
		cell(&r.user),
		cell(&r.action),
		outcome.to_owned(),
		cell(&r.details),
		cell(r.statement.as_deref().unwrap_or_default()),
	];
	out.push_str(&cells.join(","));
	out.push_str("\r\n");
}

/// One CSV cell: quoted, and never read as a formula by a spreadsheet (a refused sign-in's name comes from anyone).
fn cell(text: &str) -> String {
	let guarded = if text.starts_with(['=', '+', '-', '@', '\t', '\r']) {
		format!("'{text}")
	} else {
		text.to_owned()
	};
	format!("\"{}\"", guarded.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
	use ssmw_domain::Timestamp;

	use super::*;

	#[test]
	fn rows_are_quoted_and_formulas_defused() {
		let mut out = String::new();
		row(
			&mut out,
			&AuditRecord {
				seq: 1,
				at: Timestamp(0),
				user: "=HYPERLINK(\"x\")".into(),
				action: "sign-in refused".into(),
				refused: true,
				details: "client=10.0.0.1".into(),
				statement: Some("SELECT 'a,b'\nGO".into()),
			},
		);
		assert_eq!(
			out,
			"1970-01-01T00:00:00.000Z,\"'=HYPERLINK(\"\"x\"\")\",\"sign-in refused\",refused,\"client=10.0.0.1\",\
			 \"SELECT 'a,b'\nGO\"\r\n"
		);
	}
}
