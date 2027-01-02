//! `fetch` helpers for the postcard `/api/*` endpoints.

use serde::Serialize;
use serde::de::DeserializeOwned;
use ssmw_protocol::http::CONTENT_TYPE;
use ssmw_protocol::{ApiError, decode, encode};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestInit, Response};

/// Why a request failed, ready to show to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure(pub(crate) String);

async fn send(method: &str, path: &str, body: Option<Vec<u8>>) -> Result<Vec<u8>, Failure> {
	let init = RequestInit::new();
	init.set_method(method);
	if let Some(body) = &body {
		let array = js_sys::Uint8Array::from(body.as_slice());
		init.set_body(&array);
	}
	let request =
		Request::new_with_str_and_init(path, &init).map_err(|_| Failure(t!("could not build request").into()))?;
	if body.is_some() {
		let _ = request.headers().set("content-type", CONTENT_TYPE);
	}
	let response = JsFuture::from(leptos::prelude::window().fetch_with_request(&request))
		.await
		.map_err(|_| Failure(t!("SSMW server is not reachable").into()))?;
	let response: Response = response
		.dyn_into()
		.map_err(|_| Failure(t!("unexpected response").into()))?;
	let bytes = match response.array_buffer() {
		Ok(promise) => JsFuture::from(promise)
			.await
			.map(|b| js_sys::Uint8Array::new(&b).to_vec())
			.unwrap_or_default(),
		Err(_) => Vec::new(),
	};
	if response.ok() {
		Ok(bytes)
	} else {
		let message = decode::<ApiError>(&bytes).map_or_else(|_| format!("HTTP {}", response.status()), |e| e.message);
		Err(Failure(message))
	}
}

pub(crate) async fn get<T: DeserializeOwned>(path: &str) -> Result<T, Failure> {
	let bytes = send("GET", path, None).await?;
	decode(&bytes).map_err(|_| Failure(t!("unexpected response").into()))
}

pub(crate) async fn post<B: Serialize, T: DeserializeOwned>(path: &str, body: &B) -> Result<T, Failure> {
	let bytes = send(
		"POST",
		path,
		Some(encode(body).map_err(|_| Failure(t!("could not encode request").into()))?),
	)
	.await?;
	decode(&bytes).map_err(|_| Failure(t!("unexpected response").into()))
}

/// A `POST` whose answer has no body (204).
pub(crate) async fn post_only<B: Serialize>(path: &str, body: &B) -> Result<(), Failure> {
	let body = encode(body).map_err(|_| Failure(t!("could not encode request").into()))?;
	send("POST", path, Some(body)).await.map(|_| ())
}

pub(crate) async fn post_empty(path: &str) -> Result<(), Failure> {
	send("POST", path, None).await.map(|_| ())
}
