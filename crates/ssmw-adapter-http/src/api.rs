//! Postcard request/response helpers for `/api/*`.

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use ssmw_application::Error;
use ssmw_protocol::http::CONTENT_TYPE;
use ssmw_protocol::{ApiError, ErrorKind, decode, encode};

/// A postcard response body.
pub(crate) struct Postcard<T>(pub(crate) T);

impl<T: Serialize> IntoResponse for Postcard<T> {
	fn into_response(self) -> Response {
		match encode(&self.0) {
			Ok(bytes) => ([(header::CONTENT_TYPE, HeaderValue::from_static(CONTENT_TYPE))], bytes).into_response(),
			Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
		}
	}
}

/// Decodes a postcard request body.
pub(crate) fn body<T: DeserializeOwned>(headers: &HeaderMap, bytes: &Bytes) -> Result<T, HttpError> {
	let ok = headers
		.get(header::CONTENT_TYPE)
		.is_some_and(|v| v.as_bytes().starts_with(CONTENT_TYPE.as_bytes()));
	if !ok {
		return Err(HttpError(
			StatusCode::UNSUPPORTED_MEDIA_TYPE,
			ErrorKind::BadRequest,
			"expected a postcard body".into(),
		));
	}
	decode(bytes).map_err(|_| {
		HttpError(
			StatusCode::BAD_REQUEST,
			ErrorKind::BadRequest,
			"malformed request".into(),
		)
	})
}

/// An error response with an [`ApiError`] body.
#[derive(Debug)]
pub(crate) struct HttpError(pub(crate) StatusCode, pub(crate) ErrorKind, pub(crate) String);

impl IntoResponse for HttpError {
	fn into_response(self) -> Response {
		let body = ApiError {
			kind: self.1,
			message: self.2,
		};
		(self.0, Postcard(body)).into_response()
	}
}

/// Converts an application error for the browser (WebSocket replies).
pub(crate) fn api_error(err: Error) -> ApiError {
	let HttpError(_, kind, message) = err.into();
	ApiError { kind, message }
}

impl From<Error> for HttpError {
	fn from(err: Error) -> Self {
		let (status, kind) = match &err {
			Error::NotFound => (StatusCode::NOT_FOUND, ErrorKind::NotFound),
			// The second one the page asks for, and calls again.
			Error::Invalid(_) | Error::EntraSignIn => (StatusCode::BAD_REQUEST, ErrorKind::BadRequest),
			Error::Conflict(_) => (StatusCode::CONFLICT, ErrorKind::BadRequest),
			Error::Forbidden | Error::TargetNotAllowed(_) => (StatusCode::FORBIDDEN, ErrorKind::Forbidden),
			Error::Unauthorized => (StatusCode::UNAUTHORIZED, ErrorKind::Unauthorized),
			Error::Sql { .. } | Error::Connection(_) | Error::Connect { .. } => {
				(StatusCode::BAD_GATEWAY, ErrorKind::Database)
			}
			Error::Cancelled => (StatusCode::CONFLICT, ErrorKind::Cancelled),
			Error::Timeout(_) => (StatusCode::GATEWAY_TIMEOUT, ErrorKind::Timeout),
			Error::Storage(_) | Error::Crypto | Error::Internal(_) => {
				tracing::error!(error = %err, "request failed");
				return Self(
					StatusCode::INTERNAL_SERVER_ERROR,
					ErrorKind::Internal,
					"internal error".into(),
				);
			}
		};
		let message = match err {
			Error::Unauthorized => "wrong user name or password".to_owned(),
			other => other.to_string(),
		};
		Self(status, kind, message)
	}
}
