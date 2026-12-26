//! `/api/shares/*`: download and upload backup files through the backup shares (`SSMW_BACKUP_SHARES`).
//!
//! Files are streamed (never held in memory) and opened through [`crate::share_fs`]. An upload comes in pieces
//! (`POST` says how much is there already, each `PUT` adds to it, `DELETE` gives it up), so it goes on after a lost
//! connection; an unfinished one is deleted after a day. Uploads are limited in size, number at once (one per user),
//! idle time and free disk space, and never replace a file. Every transfer and every refusal is written to the `audit` log target with the client address.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{Extensions, HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::StreamExt;
use serde::Deserialize;
use ssmw_application::Error;
use ssmw_application::shares::ShareFile;
use ssmw_application::uploads::{self, Turn};
use ssmw_domain::identity::User;
use ssmw_protocol::ErrorKind;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::AppState;
use crate::api::{HttpError, Postcard};
use crate::auth::{client_address, current_user, origin_allowed};
use crate::share_fs;
use ssmw_application::audit::TARGET as AUDIT;

/// A piece of an upload that sends nothing for this long is dropped.
const IDLE: Duration = Duration::from_secs(60);
/// Sign-in and role are checked again this often during an upload.
const RECHECK: Duration = Duration::from_secs(30);
/// Space left free on the share's disk (SQL Server writes its backups there).
const RESERVE: u64 = 1 << 30;
/// The free space is checked again after this many bytes.
const SPACE_EVERY: u64 = 64 << 20;

fn error(status: StatusCode, kind: ErrorKind, message: impl Into<String>) -> HttpError {
	HttpError(status, kind, message.into())
}

fn io_error(e: &std::io::Error) -> HttpError {
	match e.kind() {
		std::io::ErrorKind::NotFound => HttpError::from(Error::NotFound),
		std::io::ErrorKind::InvalidInput => error(StatusCode::NOT_FOUND, ErrorKind::NotFound, "not a backup file"),
		std::io::ErrorKind::AlreadyExists => error(StatusCode::CONFLICT, ErrorKind::BadRequest, "that file already exists"),
		std::io::ErrorKind::PermissionDenied => HttpError::from(Error::Conflict(
			"SSMW's account isn't allowed to use this file or folder of the backup share: give it the same access as SQL Server's account"
				.into(),
		)),
		_ => HttpError::from(Error::Conflict(format!("the backup share can't be used: {e}"))),
	}
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> std::io::Result<T> + Send + 'static) -> Result<T, HttpError> {
	tokio::task::spawn_blocking(f)
		.await
		.map_err(|_| HttpError::from(Error::Internal("file task failed".into())))?
		.map_err(|e| io_error(&e))
}

async fn operator(state: &AppState, headers: &HeaderMap) -> Result<User, HttpError> {
	let user = current_user(state, headers)
		.await?
		.ok_or_else(|| error(StatusCode::UNAUTHORIZED, ErrorKind::Unauthorized, "sign-in required"))?;
	if user.role.can_write() {
		Ok(user)
	} else {
		Err(HttpError::from(Error::Forbidden))
	}
}

async fn refused(state: &AppState, headers: &HeaderMap, action: &str, target: &str, client: &str, e: &HttpError) {
	let Some(user) = current_user(state, headers).await.ok().flatten() else {
		// Nobody signed in: anyone can send these, so they go to the log only, not into the audit trail.
		tracing::warn!(
			action,
			client,
			status = e.0.as_u16(),
			"backup file transfer refused: not signed in"
		);
		return;
	};
	let user = user.username.as_str();
	tracing::warn!(target: AUDIT, action, user, file = %target, client, status = e.0.as_u16(), reason = %e.2, "backup file transfer refused");
}

/// The shares' folders as SQL Server sees them (empty for readers and when none are configured).
pub(crate) async fn list(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Result<Response, HttpError> {
	let user = current_user(&state, &headers)
		.await?
		.ok_or_else(|| error(StatusCode::UNAUTHORIZED, ErrorKind::Unauthorized, "sign-in required"))?;
	let folders = if user.role.can_write() {
		state.shares.server_folders()
	} else {
		Vec::new()
	};
	Ok(Postcard(folders).into_response())
}

#[derive(Debug, Deserialize)]
pub(crate) struct DownloadQuery {
	/// The file as SQL Server sees it, e.g. `/var/opt/mssql/backup/Shop.bak`.
	path: String,
	/// Only say whether the file can be downloaded: a browser would save the error in place of the file.
	#[serde(default)]
	check: bool,
}

/// Logs how much of a download was sent once its stream ends (or the client goes away).
struct DownloadAudit {
	user: String,
	file: String,
	client: String,
	size: u64,
	sent: u64,
}

impl Drop for DownloadAudit {
	fn drop(&mut self) {
		tracing::info!(
			target: AUDIT,
			user = %self.user,
			file = %self.file,
			client = %self.client,
			bytes = self.sent,
			complete = self.sent == self.size,
			"backup file downloaded"
		);
	}
}

pub(crate) async fn download(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	Query(q): Query<DownloadQuery>,
) -> Result<Response, HttpError> {
	let client = client_address(&extensions);
	let result = start_download(&state, &headers, &q, client.clone()).await;
	if let Err(e) = &result {
		refused(&state, &headers, "download", &q.path, &client, e).await;
	}
	result
}

async fn start_download(
	state: &AppState,
	headers: &HeaderMap,
	q: &DownloadQuery,
	client: String,
) -> Result<Response, HttpError> {
	// A page on another site may navigate here (a plain download) but not fetch the bytes. Behind a sign-in proxy not
	// even navigate: the proxy's cookie, unlike SSMW's `SameSite=Strict` one, may come along.
	let fetch = |name: &str| {
		headers
			.get(name)
			.and_then(|v| v.to_str().ok())
			.unwrap_or_default()
			.to_owned()
	};
	let proxy = state.auth.mode() == ssmw_application::auth::AuthMode::Proxy;
	if fetch("sec-fetch-site") == "cross-site" && (proxy || fetch("sec-fetch-mode") != "navigate") {
		return Err(error(
			StatusCode::FORBIDDEN,
			ErrorKind::Forbidden,
			"cross-site request refused",
		));
	}
	let user = operator(state, headers).await?;
	let file = state.shares.existing(&user, &q.path)?;
	let (folder, name) = (file.folder.clone(), file.name.clone());
	let (handle, size) = blocking(move || share_fs::open_plain(&folder, &name)).await?;
	if q.check {
		return Ok(StatusCode::NO_CONTENT.into_response());
	}
	let mut audit = DownloadAudit {
		user: user.username.as_str().to_owned(),
		file: file.server_path.clone(),
		client,
		size,
		sent: 0,
	};
	let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(handle)).map(move |chunk| {
		// The whole guard moves into the stream (not just the field), so it is dropped, and logs, when the stream is.
		let audit = &mut audit;
		if let Ok(bytes) = &chunk {
			audit.sent += bytes.len() as u64;
		}
		chunk
	});
	let mut response = Body::from_stream(stream).into_response();
	let h = response.headers_mut();
	h.insert(
		header::CONTENT_TYPE,
		HeaderValue::from_static("application/octet-stream"),
	);
	h.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
	// The name was checked (ASCII letters, digits, spaces, `._-()` only), so it needs no escaping.
	if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", file.name)) {
		h.insert(header::CONTENT_DISPOSITION, v);
	}
	h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
	Ok(response)
}

#[derive(Debug, Deserialize)]
pub(crate) struct UploadQuery {
	/// The share's folder as SQL Server sees it.
	folder: String,
	name: String,
	/// Size of the whole file.
	size: u64,
	/// The file's date on the user's computer (milliseconds): a changed file starts over.
	#[serde(default)]
	stamp: u64,
	/// Where this piece starts (`PUT`).
	#[serde(default)]
	offset: u64,
}

/// An upload the user may make, checked again for every piece.
struct Allowed {
	user: User,
	file: ShareFile,
	key: String,
}

/// How an upload request ended.
enum Received {
	/// Bytes of the file that have arrived.
	SoFar(u64),
	/// The file is in the share, under this path on SQL Server's side.
	All(String),
}

impl IntoResponse for Received {
	fn into_response(self) -> Response {
		match self {
			Self::SoFar(bytes) => (StatusCode::ACCEPTED, Postcard(bytes)).into_response(),
			Self::All(path) => (StatusCode::CREATED, Postcard(path)).into_response(),
		}
	}
}

async fn audited<T>(
	state: &AppState,
	headers: &HeaderMap,
	q: &UploadQuery,
	client: &str,
	result: Result<T, HttpError>,
) -> Result<T, HttpError> {
	if let Err(e) = &result {
		let target = format!("{}/{}", q.folder, q.name);
		refused(state, headers, "upload", &target, client, e).await;
	}
	result
}

/// Starts an upload or goes on with it: how much of the file is here already.
pub(crate) async fn begin_upload(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	Query(q): Query<UploadQuery>,
) -> Result<Response, HttpError> {
	let client = client_address(&extensions);
	let result = begin(&state, &headers, &q, &client).await;
	audited(&state, &headers, &q, &client, result)
		.await
		.map(IntoResponse::into_response)
}

/// Receives the piece of the file that starts at `offset`.
pub(crate) async fn upload(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	Query(q): Query<UploadQuery>,
	body: Body,
) -> Result<Response, HttpError> {
	let client = client_address(&extensions);
	let result = receive(&state, &headers, &q, body, &client).await;
	audited(&state, &headers, &q, &client, result)
		.await
		.map(IntoResponse::into_response)
}

/// Gives an unfinished upload up.
pub(crate) async fn discard_upload(
	State(state): State<Arc<AppState>>,
	extensions: Extensions,
	headers: HeaderMap,
	Query(q): Query<UploadQuery>,
) -> Result<StatusCode, HttpError> {
	let client = client_address(&extensions);
	let result = discard(&state, &headers, &q, &client).await;
	audited(&state, &headers, &q, &client, result).await
}

async fn allowed(state: &AppState, headers: &HeaderMap, q: &UploadQuery) -> Result<Allowed, HttpError> {
	if !origin_allowed(headers, state.config.public_origin.as_deref()) {
		return Err(error(
			StatusCode::FORBIDDEN,
			ErrorKind::Forbidden,
			"cross-origin request refused",
		));
	}
	let user = operator(state, headers).await?;
	let file = state.shares.upload_target(&user, &q.folder, &q.name)?;
	let limit = state.config.max_upload_bytes;
	if q.size > limit {
		return Err(error(
			StatusCode::PAYLOAD_TOO_LARGE,
			ErrorKind::BadRequest,
			format!("larger than the upload limit ({} MB)", limit / 1_048_576),
		));
	}
	if q.size == 0 {
		return Err(HttpError::from(Error::Invalid("the file is empty".into())));
	}
	let key = uploads::upload_key(user.id, &file, q.size, q.stamp);
	Ok(Allowed { user, file, key })
}

/// Refuses an upload whose name is taken or whose rest doesn't fit on the disk, and drops the user's oldest
/// unfinished uploads (in any share) when the limit needs it. Returns how much of this one has arrived.
async fn make_room(state: &AppState, allowed: &Allowed, size: u64, client: &str) -> Result<u64, HttpError> {
	let (file, key, user) = (allowed.file.clone(), allowed.key.clone(), allowed.user.clone());
	let (folders, limit) = (state.shares.local_folders(), state.config.max_upload_bytes);
	let client = client.to_owned();
	blocking(move || {
		if share_fs::exists(&file.folder, &file.name)? {
			return Ok(Err(already_there(&file.name)));
		}
		let mut kept = Vec::new();
		for folder in &folders {
			kept.extend(share_fs::unfinished(folder)?);
		}
		let received = kept
			.iter()
			.find(|u| u.key == key && u.folder == file.folder)
			.map_or(0, |u| u.size);
		// Longer than the file it claims to be: not what this upload wrote.
		let received = if received > size { 0 } else { received };
		let drops = uploads::to_drop(kept, user.id, &key, size, limit);
		let freed = drops
			.iter()
			.filter(|u| u.folder == file.folder)
			.fold(0, |sum: u64, u| sum.saturating_add(u.size));
		let free = share_fs::free_space(&file.folder)?.saturating_add(freed);
		if free < (size - received).saturating_add(RESERVE) {
			return Ok(Err(no_space()));
		}
		for old in drops {
			share_fs::remove(&old.folder, &share_fs::temp_name(&old.key))?;
			tracing::info!(
				target: AUDIT,
				user = %user.username.as_str(),
				folder = %old.folder.display(),
				upload = old.key,
				client,
				bytes = old.size,
				"unfinished backup file upload made room for a new one"
			);
		}
		Ok(Ok(received))
	})
	.await?
}

fn no_space() -> HttpError {
	error(
		StatusCode::INSUFFICIENT_STORAGE,
		ErrorKind::BadRequest,
		"not enough free space in the backup share",
	)
}

fn already_there(name: &str) -> HttpError {
	error(
		StatusCode::CONFLICT,
		ErrorKind::BadRequest,
		format!("{name} already exists in the share"),
	)
}

/// The path of this upload when it was finished a moment ago and is still there (the last answer was lost).
async fn finished(state: &AppState, allowed: &Allowed) -> Result<Option<String>, HttpError> {
	let Some(path) = state.uploads.finished(&allowed.key, Instant::now()) else {
		return Ok(None);
	};
	let (root, name) = (allowed.file.folder.clone(), allowed.file.name.clone());
	let there = blocking(move || share_fs::exists(&root, &name)).await?;
	Ok(there.then_some(path))
}

async fn begin(state: &AppState, headers: &HeaderMap, q: &UploadQuery, client: &str) -> Result<Received, HttpError> {
	let upload = allowed(state, headers, q).await?;
	if let Some(path) = finished(state, &upload).await? {
		return Ok(Received::All(path));
	}
	let turn = state.uploads.start(upload.user.id, &upload.key, Instant::now())?;
	let received = match make_room(state, &upload, q.size, client).await {
		Ok(received) => received,
		Err(e) => {
			turn.release();
			return Err(e);
		}
	};
	tracing::info!(
		target: AUDIT,
		user = %upload.user.username.as_str(),
		file = %upload.file.server_path,
		client,
		size = q.size,
		received,
		"backup file upload started"
	);
	Ok(Received::SoFar(received))
}

async fn receive(
	state: &AppState,
	headers: &HeaderMap,
	q: &UploadQuery,
	body: Body,
	client: &str,
) -> Result<Received, HttpError> {
	let upload = allowed(state, headers, q).await?;
	if q.offset > q.size {
		return Err(HttpError::from(Error::Invalid("that piece is outside the file".into())));
	}
	let turn = state.uploads.start(upload.user.id, &upload.key, Instant::now())?;
	if let Err(e) = make_room(state, &upload, q.size, client).await {
		turn.release();
		return Err(e);
	}
	let temp = share_fs::temp_name(&upload.key);
	let (root, t, offset, size) = (upload.file.folder.clone(), temp.clone(), q.offset, q.size);
	let out = blocking(move || {
		let (out, there) = share_fs::open_partial(&root, &t)?;
		let there = if there > size {
			out.set_len(0)?;
			0
		} else {
			there
		};
		Ok((there == offset).then_some(out))
	})
	.await?
	.ok_or_else(|| {
		error(
			StatusCode::RANGE_NOT_SATISFIABLE,
			ErrorKind::BadRequest,
			"the upload stopped somewhere else; ask where to go on",
		)
	})?;
	let out = tokio::fs::File::from_std(out);
	let written = copy_body(state, headers, body, out, &upload.file, q, &turn).await?;
	let received = q.offset + written;
	if received < q.size {
		return Ok(Received::SoFar(received));
	}
	turn.publishing()?;
	// A task of its own: it ends, and is recorded, even when the browser is gone by now.
	tokio::spawn(publish(upload, turn, q.size, client.to_owned()))
		.await
		.map_err(|_| HttpError::from(Error::Internal("file task failed".into())))?
		.map(Received::All)
}

/// Gives the complete upload its name.
async fn publish(upload: Allowed, turn: Turn, size: u64, client: String) -> Result<String, HttpError> {
	let Allowed { user, file, key } = upload;
	let (root, name, temp) = (file.folder.clone(), file.name.clone(), share_fs::temp_name(&key));
	let result = blocking(move || {
		share_fs::publish(&root, &temp, &name, size).inspect_err(|e| {
			// Someone else's file has the name by now: this one can never get it.
			if e.kind() == std::io::ErrorKind::AlreadyExists {
				let _ = share_fs::remove(&root, &temp);
			}
		})
	})
	.await;
	if let Err(e) = result {
		turn.release();
		return Err(if e.0 == StatusCode::CONFLICT {
			already_there(&file.name)
		} else {
			e
		});
	}
	turn.finish(&file.server_path);
	tracing::info!(
		target: AUDIT,
		user = %user.username.as_str(),
		file = %file.server_path,
		client,
		bytes = size,
		"backup file uploaded"
	);
	Ok(file.server_path)
}

async fn discard(
	state: &AppState,
	headers: &HeaderMap,
	q: &UploadQuery,
	client: &str,
) -> Result<StatusCode, HttpError> {
	let Allowed { user, file, key } = allowed(state, headers, q).await?;
	// Takes the turn first, so a piece still being received stops.
	let turn = state.uploads.start(user.id, &key, Instant::now())?;
	let folder = file.folder;
	blocking(move || match share_fs::remove(&folder, &share_fs::temp_name(&key)) {
		Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
		_ => Ok(()),
	})
	.await?;
	turn.release();
	tracing::info!(
		target: AUDIT,
		user = %user.username.as_str(),
		file = %file.server_path,
		client,
		"backup file upload given up"
	);
	Ok(StatusCode::NO_CONTENT)
}

/// Streams a piece into `out`, enforcing the file's size and the idle time, and stopping if the user signs out,
/// loses the operator role or goes on in another request meanwhile. What arrived stays when it is cut short.
async fn copy_body(
	state: &AppState,
	headers: &HeaderMap,
	body: Body,
	mut out: tokio::fs::File,
	file: &ShareFile,
	q: &UploadQuery,
	turn: &Turn,
) -> Result<u64, HttpError> {
	let write_error = |e: std::io::Error| HttpError::from(Error::Conflict(format!("can't write to the share: {e}")));
	out
		.seek(std::io::SeekFrom::Start(q.offset))
		.await
		.map_err(write_error)?;
	let mut written: u64 = 0;
	let mut checked = Instant::now();
	let mut unchecked_space: u64 = 0;
	let mut stream = body.into_data_stream();
	loop {
		let next = tokio::time::timeout(IDLE, stream.next())
			.await
			.map_err(|_| error(StatusCode::REQUEST_TIMEOUT, ErrorKind::BadRequest, "the upload stalled"))?;
		let Some(chunk) = next else { break };
		let chunk = chunk.map_err(|_| error(StatusCode::BAD_REQUEST, ErrorKind::BadRequest, "upload interrupted"))?;
		turn.check()?;
		written += chunk.len() as u64;
		if written > q.size - q.offset {
			return Err(HttpError::from(Error::Invalid(
				"more than the file's size arrived".into(),
			)));
		}
		out.write_all(&chunk).await.map_err(write_error)?;
		// Others write to the disk too.
		unchecked_space += chunk.len() as u64;
		if unchecked_space >= SPACE_EVERY {
			let root = file.folder.clone();
			if blocking(move || share_fs::free_space(&root)).await? < RESERVE {
				return Err(no_space());
			}
			unchecked_space = 0;
		}
		if checked.elapsed() > RECHECK {
			operator(state, headers).await?;
			checked = Instant::now();
		}
	}
	out.flush().await.map_err(write_error)?;
	out.sync_all().await.map_err(write_error)?;
	Ok(written)
}
