//! Microsoft Entra ID adapter: the tokens SQL Server takes in place of a password. A person signs in in their browser
//! (authorization code with PKCE, back to this computer) or with a code on any device; a program with its secret; the
//! computer SSMW runs on with its managed identity.

mod browser;
mod machine;

use std::time::Duration;

use async_trait::async_trait;
use reqwest::Client;
use serde::Deserialize;
use ssmw_application::ports::{EntraPlace, EntraService, EntraToken, EntraWay, StartedSignIn};
use ssmw_application::{Error, Result};
use ssmw_domain::Secret;
use ssmw_domain::connection::ConnectStage;
use ssmw_domain::entra::{Cloud, Prompt, is_client_id};

/// The application people sign in to when none is configured: the one Microsoft's own libraries use for tools without a
/// registration. It may ask for Azure SQL in every directory, and comes back to `http://localhost`.
const USUAL_CLIENT: &str = "04b07795-8ddb-461a-bbee-02f9e1bf7b46";

/// How long one answer may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// Largest answer that is read. Tokens are a few KB.
const MAX_ANSWER: usize = 256 * 1024;

/// How SSMW reaches Entra.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntraOptions {
	/// An application of one's own that people sign in to.
	pub client_id: Option<String>,
	/// Another sign-in service, for a private Azure: `https://login.example.com`.
	pub authority: Option<String>,
}

/// Microsoft Entra ID, over HTTPS.
#[derive(Debug, Clone)]
pub struct EntraClient {
	http: Client,
	/// For addresses of this computer: never through a proxy.
	near: Client,
	client_id: String,
	authority: Option<String>,
}

fn client(near: bool) -> Result<Client, String> {
	let builder = Client::builder()
		.tls_backend_native()
		.user_agent(concat!("SSMW/", env!("CARGO_PKG_VERSION")))
		.timeout(PATIENCE)
		// A secret goes to the address it is for, and nowhere that address points at.
		.redirect(reqwest::redirect::Policy::none());
	let builder = if near { builder.no_proxy() } else { builder };
	builder.build().map_err(|e| e.to_string())
}

impl EntraClient {
	pub fn new(options: EntraOptions) -> Result<Self, String> {
		// An empty setting is none.
		let said = |given: Option<String>| given.map(|g| g.trim().to_owned()).filter(|g| !g.is_empty());
		let client_id = said(options.client_id).map(|id| id.to_ascii_lowercase());
		if let Some(id) = &client_id
			&& !is_client_id(id)
		{
			return Err(format!("`{id}` is not an application (client) id: that is a GUID"));
		}
		let authority = said(options.authority).map(|a| a.trim_end_matches('/').to_owned());
		if let Some(url) = &authority {
			let page = reqwest::Url::parse(url).map_err(|e| format!("`{url}`: {e}"))?;
			if !matches!(page.scheme(), "https" | "http") || page.host_str().is_none() {
				return Err(format!("`{url}` is not the address of a sign-in service"));
			}
			if page.scheme() == "http" {
				tracing::warn!(%url, "signing in to Microsoft Entra without encryption: only for tests");
			}
		}
		Ok(Self {
			http: client(false)?,
			near: client(true)?,
			client_id: client_id.unwrap_or_else(|| USUAL_CLIENT.to_owned()),
			authority,
		})
	}

	fn endpoint(&self, place: &EntraPlace, what: &str) -> String {
		let authority = self.authority.as_deref().unwrap_or(place.cloud.authority());
		format!("{authority}/{}/oauth2/v2.0/{what}", place.directory)
	}

	/// Asks for a token.
	async fn token(&self, place: &EntraPlace, form: &[(&str, &str)]) -> Result<Answer> {
		let sent = self.http.post(self.endpoint(place, "token")).form(form).send().await;
		answer(sent).await
	}
}

/// What a token for SQL Server is asked with. People also get what signs them in again.
fn scope(cloud: Cloud, person: bool) -> String {
	let more = if person { " offline_access openid profile" } else { "" };
	format!("{}.default{more}", cloud.resource())
}

/// An answer of the token service.
enum Answer {
	Token(EntraToken),
	/// Its short name for what is wrong, and what it says.
	Refused(String, String),
}

impl Answer {
	fn into_token(self) -> Result<EntraToken> {
		match self {
			Self::Token(token) => Ok(token),
			Self::Refused(_, why) => Err(refused(why)),
		}
	}
}

/// Signing in failed.
fn refused(message: String) -> Error {
	Error::Connect {
		stage: ConnectStage::SignIn,
		message,
	}
}

/// Numbers that some of the services write as text.
#[derive(Deserialize)]
#[serde(untagged)]
enum Number {
	Number(u64),
	Text(String),
}

impl Number {
	fn seconds(&self) -> Option<u64> {
		match self {
			Self::Number(n) => Some(*n),
			Self::Text(t) => t.trim().parse().ok(),
		}
	}
}

#[derive(Deserialize)]
struct TokenAnswer {
	access_token: Option<Secret>,
	expires_in: Option<Number>,
	/// When it ends, since 1970: all that the managed identity of some services gives.
	expires_on: Option<Number>,
	refresh_token: Option<Secret>,
	error: Option<String>,
	error_description: Option<String>,
}

/// The body of an answer, with a limit.
async fn body(mut response: reqwest::Response) -> Result<Vec<u8>> {
	let mut all = Vec::new();
	while let Some(part) = response.chunk().await.map_err(|e| unreachable(&e))? {
		if all.len() + part.len() > MAX_ANSWER {
			return Err(refused("Microsoft Entra gave an answer that is too long".into()));
		}
		all.extend_from_slice(&part);
	}
	Ok(all)
}

/// Entra didn't answer. The address isn't said: it can hold what was asked.
fn unreachable(err: &reqwest::Error) -> Error {
	let mut why = String::new();
	let mut source = std::error::Error::source(err);
	while let Some(cause) = source {
		why = cause.to_string();
		source = cause.source();
	}
	if err.is_timeout() {
		"no answer in time".clone_into(&mut why);
	}
	let colon = if why.is_empty() { "" } else { ": " };
	refused(format!("Microsoft Entra can't be reached{colon}{why}"))
}

async fn answer(sent: reqwest::Result<reqwest::Response>) -> Result<Answer> {
	let response = sent.map_err(|e| unreachable(&e))?;
	let status = response.status();
	let body = body(response).await?;
	let odd = || {
		refused(format!(
			"Microsoft Entra gave an answer SSMW doesn't understand ({status})"
		))
	};
	let read: TokenAnswer = serde_json::from_slice(&body).map_err(|_| odd())?;
	if let Some(access) = read.access_token {
		return Ok(Answer::Token(EntraToken {
			access,
			lasts: lasts(read.expires_in.as_ref(), read.expires_on.as_ref()),
			refresh: read.refresh_token,
		}));
	}
	let error = read.error.ok_or_else(odd)?;
	let why = read.error_description.as_deref().map_or_else(|| error.clone(), said);
	Ok(Answer::Refused(error, why))
}

fn lasts(seconds: Option<&Number>, until: Option<&Number>) -> Duration {
	let seconds = seconds.and_then(Number::seconds).or_else(|| {
		let now = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.ok()?
			.as_secs();
		Some(until?.seconds()?.saturating_sub(now))
	});
	// A day at most: longer ones are asked for again anyway.
	Duration::from_secs(seconds.unwrap_or(0).min(86_400))
}

/// What Entra says is wrong, without the numbers for its own log after it.
fn said(description: &str) -> String {
	let text = description.split(['\r', '\n']).next().unwrap_or_default();
	let text = text.split(" Trace ID:").next().unwrap_or_default().trim();
	text.chars().take(1_000).collect()
}

#[derive(Deserialize)]
struct CodeAnswer {
	device_code: Secret,
	user_code: String,
	#[serde(alias = "verification_url")]
	verification_uri: String,
	expires_in: Number,
	interval: Option<Number>,
}

impl EntraClient {
	async fn with_code(&self, place: &EntraPlace) -> Result<StartedSignIn> {
		let scope = scope(place.cloud, true);
		let sent = self
			.http
			.post(self.endpoint(place, "devicecode"))
			.form(&[("client_id", self.client_id.as_str()), ("scope", &scope)])
			.send()
			.await
			.map_err(|e| unreachable(&e))?;
		let good = sent.status().is_success();
		let body = body(sent).await?;
		if !good {
			let read: Option<TokenAnswer> = serde_json::from_slice(&body).ok();
			let why = read.and_then(|r| r.error_description.as_deref().map(said).or(r.error));
			return Err(refused(
				why.unwrap_or_else(|| "Microsoft Entra gave no code to sign in with".into()),
			));
		}
		let code: CodeAnswer = serde_json::from_slice(&body)
			.map_err(|_| refused("Microsoft Entra gave an answer SSMW doesn't understand".into()))?;
		// It becomes a link.
		let page = reqwest::Url::parse(&code.verification_uri)
			.ok()
			.filter(|u| matches!(u.scheme(), "https" | "http"))
			.ok_or_else(|| refused("Microsoft Entra gave no page to sign in on".into()))?;
		let lasts = Duration::from_secs(code.expires_in.seconds().unwrap_or(900).clamp(60, 1_800));
		let pause = Duration::from_secs(code.interval.and_then(|i| i.seconds()).unwrap_or(5).clamp(1, 60));
		let prompt = Prompt::Code {
			code: code.user_code,
			url: page.into(),
			minutes: u32::try_from(lasts.as_secs() / 60).unwrap_or(15),
		};
		let (client, place) = (self.clone(), place.clone());
		let token = async move {
			let over = || refused("The code to sign in with is too old: start again".into());
			tokio::time::timeout(lasts, client.ask_until_signed_in(&place, &code.device_code, pause))
				.await
				.map_err(|_| over())?
		};
		Ok(StartedSignIn {
			prompt,
			token: Box::pin(token),
		})
	}

	async fn ask_until_signed_in(&self, place: &EntraPlace, code: &Secret, mut pause: Duration) -> Result<EntraToken> {
		loop {
			tokio::time::sleep(pause).await;
			let form = [
				("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
				("client_id", self.client_id.as_str()),
				("device_code", code.expose()),
			];
			match self.token(place, &form).await? {
				Answer::Token(token) => return Ok(token),
				Answer::Refused(error, why) => match error.as_str() {
					"authorization_pending" => {}
					"slow_down" => pause += Duration::from_secs(5),
					"authorization_declined" | "access_denied" => {
						return Err(refused("The sign-in was refused on the page of Microsoft Entra".into()));
					}
					"expired_token" => return Err(refused("The code to sign in with is too old: start again".into())),
					_ => return Err(refused(why)),
				},
			}
		}
	}
}

#[async_trait]
impl EntraService for EntraClient {
	async fn program(&self, place: &EntraPlace, client_id: &str, secret: &Secret) -> Result<EntraToken> {
		let form = [
			("grant_type", "client_credentials"),
			("client_id", client_id),
			("client_secret", secret.expose()),
			("scope", &scope(place.cloud, false)),
		];
		self.token(place, &form).await?.into_token()
	}

	async fn machine(&self, cloud: Cloud, client_id: Option<&str>) -> Result<EntraToken> {
		machine::token(self, cloud, client_id, &machine::Surroundings::read()).await
	}

	async fn refresh(&self, place: &EntraPlace, refresh: &Secret) -> Result<EntraToken> {
		let form = [
			("grant_type", "refresh_token"),
			("client_id", self.client_id.as_str()),
			("refresh_token", refresh.expose()),
			("scope", &scope(place.cloud, true)),
		];
		match self.token(place, &form).await? {
			// Too old, revoked, or the directory asks for more (MFA) than back then.
			Answer::Refused(error, why) if matches!(error.as_str(), "invalid_grant" | "interaction_required") => {
				tracing::info!(%why, "a sign-in to Microsoft Entra is over");
				Err(Error::EntraSignIn)
			}
			other => other.into_token(),
		}
	}

	async fn start(&self, place: &EntraPlace, account: &str, way: EntraWay) -> Result<StartedSignIn> {
		match way {
			EntraWay::Browser => browser::start(self, place, account).await,
			EntraWay::Code => self.with_code(place).await,
		}
	}
}

#[cfg(test)]
mod tests;
