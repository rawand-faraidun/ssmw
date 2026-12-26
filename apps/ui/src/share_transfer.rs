//! Backup files through the backup shares: upload in pieces with progress (`XMLHttpRequest` — `fetch` can't
//! report upload progress) and download links.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures_channel::oneshot;
use leptos::prelude::{RwSignal, Set, set_timeout};
use ssmw_protocol::{ApiError, decode};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

/// Percent-encodes a query value.
fn encode(value: &str) -> String {
	js_sys::encode_uri_component(value).into()
}

/// URL that downloads `server_path` (a file in a share).
pub(crate) fn download_url(server_path: &str) -> String {
	format!("/api/shares/download?path={}", encode(server_path))
}

/// Whether `path` is directly in one of the share folders.
pub(crate) fn in_share(shares: &[String], path: &str) -> bool {
	path
		.rsplit_once(['/', '\\'])
		.is_some_and(|(folder, _)| shares.iter().any(|s| s.eq_ignore_ascii_case(folder)))
}

/// The address of an upload. Size and date go with it, so a changed file starts over.
fn upload_url(folder: &str, file: &web_sys::File) -> String {
	format!(
		"/api/shares/upload?folder={}&name={}&size={}&stamp={:.0}",
		encode(folder),
		encode(&file.name()),
		file.size(),
		file.last_modified().max(0.0),
	)
}

/// Asks whether `server_path` can be downloaded, with the reason when not: a browser would save the error as the file.
async fn can_download(server_path: &str) -> Result<(), String> {
	let url = format!("{}&check=true", download_url(server_path));
	match request("GET", &url, None, &Stop::default(), |_| ()).await? {
		Reply::Lost => Err(t!("the connection was lost").to_owned()),
		Reply::Done(200..=299, _) => Ok(()),
		Reply::Done(status, bytes) => Err(decode::<ApiError>(&bytes).map_or_else(
			|_| t!("download failed (HTTP {status})", status = status),
			|e| e.message,
		)),
	}
}

/// Downloads `server_path`; when it can't be, `error` gets the file and why.
pub(crate) fn save(server_path: String, error: RwSignal<Option<(String, String)>>) {
	error.set(None);
	leptos::task::spawn_local(async move {
		match can_download(&server_path).await {
			Ok(()) => {
				let name = server_path.rsplit(['/', '\\']).next().unwrap_or_default().to_owned();
				crate::platform::download(download_url(&server_path), name);
			}
			Err(why) => {
				let _ = error.try_set(Some((server_path, why)));
			}
		}
	});
}

/// Bytes sent per request: small enough for the body limits of common proxies, large enough to keep a fast line busy.
const PIECE: f64 = 32.0 * 1_048_576.0;
/// Waits between tries after a lost connection (then it gives up; the server keeps what arrived for a day).
const WAITS: [u64; 8] = [1, 2, 5, 10, 20, 30, 60, 60];

/// How an upload is doing, in parts of 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Progress {
	Sending(f64),
	/// The connection was lost; it goes on by itself.
	Waiting(f64),
}

impl Progress {
	pub(crate) const fn part(self) -> f64 {
		match self {
			Self::Sending(part) | Self::Waiting(part) => part,
		}
	}
}

/// Stops a running upload.
#[derive(Clone, Default)]
pub(crate) struct Stop {
	asked: Rc<Cell<bool>>,
	request: Rc<RefCell<Option<web_sys::XmlHttpRequest>>>,
}

impl Stop {
	pub(crate) fn stop(&self) {
		self.asked.set(true);
		if let Some(xhr) = self.request.borrow_mut().take() {
			let _ = xhr.abort();
		}
	}
}

/// How one request ended.
enum Reply {
	Done(u16, Vec<u8>),
	/// No answer: the connection was lost.
	Lost,
}

impl Reply {
	/// Trying again can help: no answer, or one of "too slow", "other place in the file" and a proxy's "not now".
	const fn passes(&self) -> bool {
		matches!(self, Self::Lost | Self::Done(408 | 416 | 502..=504, _))
	}

	fn error(&self) -> String {
		match self {
			Self::Lost => t!("the connection was lost").to_owned(),
			Self::Done(status, bytes) => {
				decode::<ApiError>(bytes).map_or_else(|_| t!("upload failed (HTTP {status})", status = status), |e| e.message)
			}
		}
	}
}

/// One request of an upload; `progress` gets the bytes of `body` sent so far.
async fn request(
	method: &str,
	url: &str,
	body: Option<&web_sys::Blob>,
	stop: &Stop,
	progress: impl Fn(f64) + 'static,
) -> Result<Reply, String> {
	let failed = |_: JsValue| t!("could not send the file").to_owned();
	let xhr = web_sys::XmlHttpRequest::new().map_err(|_| t!("this browser can't upload").to_owned())?;
	xhr.open(method, url).map_err(failed)?;
	xhr.set_response_type(web_sys::XmlHttpRequestResponseType::Arraybuffer);
	let on_progress = Closure::<dyn FnMut(web_sys::ProgressEvent)>::new(move |ev: web_sys::ProgressEvent| {
		progress(ev.loaded());
	});
	if let Ok(upload) = xhr.upload() {
		upload.set_onprogress(Some(on_progress.as_ref().unchecked_ref()));
	}
	let (tx, rx) = oneshot::channel::<()>();
	let tx = RefCell::new(Some(tx));
	let done = Closure::<dyn FnMut()>::new(move || {
		if let Some(tx) = tx.borrow_mut().take() {
			let _ = tx.send(());
		}
	});
	xhr.set_onloadend(Some(done.as_ref().unchecked_ref()));
	match body {
		Some(body) => xhr.send_with_opt_blob(Some(body)),
		None => xhr.send(),
	}
	.map_err(failed)?;
	*stop.request.borrow_mut() = Some(xhr.clone());
	let _ = rx.await;
	stop.request.borrow_mut().take();
	drop((on_progress, done));
	let bytes = xhr
		.response()
		.ok()
		.and_then(|r| r.dyn_into::<js_sys::ArrayBuffer>().ok())
		.map(|b| js_sys::Uint8Array::new(&b).to_vec())
		.unwrap_or_default();
	Ok(match xhr.status().unwrap_or(0) {
		0 => Reply::Lost,
		status => Reply::Done(status, bytes),
	})
}

async fn wait(seconds: u64) {
	let (tx, rx) = oneshot::channel::<()>();
	set_timeout(
		move || {
			let _ = tx.send(());
		},
		Duration::from_secs(seconds),
	);
	let _ = rx.await;
}

/// Uploads `file` into the share `folder`, a piece at a time, going on by itself after a lost connection. Choosing
/// the same file again later goes on too. Returns the file's path as SQL Server sees it, or `None` when stopped.
pub(crate) async fn upload(
	folder: &str,
	file: &web_sys::File,
	stop: &Stop,
	progress: impl Fn(Progress) + Clone + 'static,
) -> Result<Option<String>, String> {
	let size = file.size();
	let url = upload_url(folder, file);
	let unexpected = || t!("unexpected reply").to_owned();
	let mut tries = 0;
	// Where to go on; asked after every failure.
	let mut at = None::<f64>;
	loop {
		let reply = match at {
			None => request("POST", &url, None, stop, |_| {}).await?,
			Some(from) => {
				let piece = file
					.slice_with_f64_and_f64(from, (from + PIECE).min(size))
					.map_err(|_| t!("could not read the file").to_owned())?;
				let progress = progress.clone();
				request(
					"PUT",
					&format!("{url}&offset={from}"),
					Some(&piece),
					stop,
					move |sent| {
						progress(Progress::Sending(((from + sent) / size).min(1.0)));
					},
				)
				.await?
			}
		};
		if stop.asked.get() {
			return Ok(None);
		}
		match &reply {
			Reply::Done(202, bytes) => {
				#[allow(clippy::cast_precision_loss, reason = "file sizes are far below 2^53")]
				let received = decode::<u64>(bytes).map_err(|_| unexpected())? as f64;
				if at.is_some_and(|from| received > from) {
					tries = 0;
				}
				at = Some(received);
				progress(Progress::Sending((received / size).min(1.0)));
			}
			Reply::Done(201, bytes) => return decode::<String>(bytes).map(Some).map_err(|_| unexpected()),
			lost if lost.passes() => {
				let Some(seconds) = WAITS.get(tries) else {
					return Err(t!(
						"the upload stopped: {reason}. Choose the same file again within a day to go on where it stopped",
						reason = lost.error()
					));
				};
				tries += 1;
				progress(Progress::Waiting((at.unwrap_or(0.0) / size).min(1.0)));
				at = None;
				wait(*seconds).await;
				if stop.asked.get() {
					return Ok(None);
				}
			}
			refused => return Err(refused.error()),
		}
	}
}

/// Deletes what arrived of an upload that was stopped.
pub(crate) async fn discard(folder: &str, file: &web_sys::File) {
	let _ = request("DELETE", &upload_url(folder, file), None, &Stop::default(), |_| {}).await;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn knows_which_paths_are_in_a_share() {
		let shares = vec!["/var/opt/mssql/backup".to_owned()];
		assert!(in_share(&shares, "/var/opt/mssql/backup/a.bak"));
		assert!(!in_share(&shares, "/var/opt/mssql/data/a.bak"));
		assert!(!in_share(&shares, "/var/opt/mssql/backup/sub/a.bak"));
	}
}
