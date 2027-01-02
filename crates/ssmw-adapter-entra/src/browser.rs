//! A person signs in in the browser of this computer (RFC 8252): the page comes back to a port only this computer
//! reaches, with a code that is worth nothing without the number SSMW made up for it (PKCE).

use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use ssmw_application::ports::{EntraPlace, EntraToken, StartedSignIn};
use ssmw_application::{Error, Result};
use ssmw_domain::Secret;
use ssmw_domain::entra::Prompt;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

use crate::{EntraClient, refused, said, scope};

/// How long somebody may take, MFA included.
const PATIENCE: Duration = Duration::from_mins(10);

/// How long one request to the port may take to arrive.
const REQUEST: Duration = Duration::from_secs(10);

/// Longest request that is read.
const MAX_REQUEST: usize = 32 * 1024;

fn random() -> Result<Secret> {
	let mut bytes = [0_u8; 32];
	getrandom::fill(&mut bytes).map_err(|_| Error::Crypto)?;
	Ok(Secret(URL_SAFE_NO_PAD.encode(bytes)))
}

pub(crate) async fn start(client: &EntraClient, place: &EntraPlace, account: &str) -> Result<StartedSignIn> {
	let busy = |e: std::io::Error| Error::Internal(format!("no port for the sign-in: {e}"));
	let here = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.map_err(busy)?;
	let port = here.local_addr().map_err(busy)?.port();
	// Browsers may take `localhost` for this one first. Where it isn't there, they go on to the other.
	let here6 = TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await.ok();
	// The name, not the number: Entra takes any port with it.
	let back = format!("http://localhost:{port}");
	let (state, verifier) = (random()?, random()?);
	let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.expose()));
	let mut url = reqwest::Url::parse(&client.endpoint(place, "authorize")).map_err(|e| refused(e.to_string()))?;
	{
		let mut query = url.query_pairs_mut();
		query
			.append_pair("client_id", &client.client_id)
			.append_pair("response_type", "code")
			.append_pair("response_mode", "query")
			.append_pair("redirect_uri", &back)
			.append_pair("scope", &scope(place.cloud, true))
			.append_pair("state", state.expose())
			.append_pair("code_challenge", &challenge)
			.append_pair("code_challenge_method", "S256");
		if account.is_empty() {
			query.append_pair("prompt", "select_account");
		} else {
			query.append_pair("login_hint", account);
		}
	}
	let (client, place) = (client.clone(), place.clone());
	let token = async move {
		let code = tokio::time::timeout(PATIENCE, came_back(here, here6, &state))
			.await
			.map_err(|_| refused("Nobody signed in to Microsoft Entra in time: start again".into()))??;
		code_for_token(&client, &place, &code, &back, &verifier).await
	};
	Ok(StartedSignIn {
		prompt: Prompt::Browser { url: url.into() },
		token: Box::pin(token),
	})
}

async fn code_for_token(
	client: &EntraClient,
	place: &EntraPlace,
	code: &Secret,
	back: &str,
	verifier: &Secret,
) -> Result<EntraToken> {
	let form = [
		("grant_type", "authorization_code"),
		("client_id", client.client_id.as_str()),
		("code", code.expose()),
		("redirect_uri", back),
		("code_verifier", verifier.expose()),
		("scope", &scope(place.cloud, true)),
	];
	client.token(place, &form).await?.into_token()
}

/// Waits for the browser to come back with the code.
async fn came_back(here: TcpListener, here6: Option<TcpListener>, state: &Secret) -> Result<Secret> {
	loop {
		let accepted = match &here6 {
			Some(here6) => tokio::select! {
				a = here.accept() => a,
				a = here6.accept() => a,
			},
			None => here.accept().await,
		};
		let Ok((mut stream, _)) = accepted else {
			tokio::time::sleep(Duration::from_millis(100)).await;
			continue;
		};
		// One after the other: a browser sends one, and anything that keeps a connection open loses it soon.
		let Ok(Some(asked)) = tokio::time::timeout(REQUEST, request(&mut stream)).await else {
			continue;
		};
		let found = read(&asked, state);
		let (status, text) = match &found {
			Found::Code(_) => ("200 OK", "You are signed in. Close this page and go back to SSMW."),
			Found::Refused(_) => ("200 OK", "You are not signed in. Close this page and go back to SSMW."),
			Found::Other => ("404 Not Found", "This page belongs to a sign-in of SSMW."),
		};
		let _ = tokio::time::timeout(REQUEST, reply(&mut stream, status, text)).await;
		match found {
			Found::Code(code) => return Ok(code),
			Found::Refused(why) => return Err(refused(why)),
			Found::Other => {}
		}
	}
}

/// The path that was asked for.
async fn request(stream: &mut TcpStream) -> Option<Secret> {
	let mut all = Secret(String::new());
	let mut part = [0_u8; 4_096];
	while !all.0.contains("\r\n\r\n") {
		let n = stream.read(&mut part).await.ok().filter(|n| *n > 0)?;
		if all.0.len() + n > MAX_REQUEST {
			return None;
		}
		all.0.push_str(std::str::from_utf8(&part[..n]).ok()?);
	}
	let mut line = all.0.lines().next()?.split(' ');
	(line.next()? == "GET").then(|| line.next().map(|path| Secret(path.to_owned())))?
}

#[derive(Debug, PartialEq, Eq)]
enum Found {
	Code(Secret),
	Refused(String),
	/// Not the page of this sign-in.
	Other,
}

fn read(path: &Secret, state: &Secret) -> Found {
	let Ok(url) = reqwest::Url::parse("http://localhost").and_then(|base| base.join(path.expose())) else {
		return Found::Other;
	};
	let get = |name: &str| url.query_pairs().find(|(n, _)| n == name).map(|(_, v)| v.into_owned());
	// Without it, any page could send somebody else's code.
	if url.path() != "/" || get("state").as_deref() != Some(state.expose()) {
		return Found::Other;
	}
	match (get("code"), get("error")) {
		(Some(code), None) => Found::Code(Secret(code)),
		(_, Some(error)) if error == "access_denied" => {
			Found::Refused("The sign-in was refused on the page of Microsoft Entra".into())
		}
		(_, Some(error)) => Found::Refused(get("error_description").as_deref().map_or(error, said)),
		(None, None) => Found::Other,
	}
}

async fn reply(stream: &mut TcpStream, status: &str, text: &str) -> std::io::Result<()> {
	let page = format!(
		"<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>SSMW</title>\
		 <style>body{{font:16px system-ui,sans-serif;margin:20vh auto;max-width:30rem;text-align:center}}</style>\
		 <p>{text}</p></html>"
	);
	let head = format!(
		"HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
		 Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
		 Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nConnection: close\r\n\r\n",
		page.len()
	);
	stream.write_all(head.as_bytes()).await?;
	stream.write_all(page.as_bytes()).await?;
	stream.shutdown().await
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_page_of_this_sign_in() {
		let state = Secret("abc".into());
		let found = |path: &str| read(&Secret(path.into()), &state);
		assert_eq!(found("/?code=c%2B1&state=abc"), Found::Code(Secret("c+1".into())));
		assert_eq!(found("/?code=c&state=other"), Found::Other);
		assert_eq!(found("/?code=c"), Found::Other);
		assert_eq!(found("/favicon.ico"), Found::Other);
		assert_eq!(found("/x?code=c&state=abc"), Found::Other);
		assert!(matches!(found("/?error=access_denied&state=abc"), Found::Refused(_)));
		assert_eq!(
			found("/?error=x&error_description=AADSTS50020%3A+No.%0D%0ATrace+ID%3A+1&state=abc"),
			Found::Refused("AADSTS50020: No.".into())
		);
	}
}
