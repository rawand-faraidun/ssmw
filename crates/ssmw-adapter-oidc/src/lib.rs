//! Sign-in to SSMW with a service people have an account at already (OIDC): Entra ID, Google, Okta, Keycloak,
//! Authentik… The browser goes there and comes back with a code; SSMW trades the code for a token that says who it is.

use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::{Client, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};
use ssmw_application::ports::{BegunSignIn, KnownAs, Person, SignInService};
use ssmw_application::{Error, Result};
use ssmw_domain::Secret;
use tokio::sync::Mutex;

/// How long one answer may take.
const PATIENCE: Duration = Duration::from_secs(30);

/// How long its description of itself may take: everybody who wants to sign in meanwhile waits for it.
const PATIENCE_AT_FIRST: Duration = Duration::from_secs(10);

/// Largest answer that is read. A token with hundreds of groups is some tens of KB.
const MAX_ANSWER: usize = 1024 * 1024;

/// How long what the service says about itself is believed.
const KNOWN_FOR: Duration = Duration::from_hours(1);

/// How long nobody asks again after it didn't answer.
const AFTER_FAILURE: Duration = Duration::from_secs(5);

/// How far its clock may be from ours.
const SKEW_S: i64 = 60;

/// The service, and SSMW as it is registered there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OidcOptions {
	/// Its address, as it writes it into its tokens: `https://id.example.com/realms/work`.
	pub issuer: String,
	pub client_id: String,
	/// None: SSMW is registered as a public client, and only PKCE proves who began the sign-in.
	pub client_secret: Option<Secret>,
	/// What is asked for besides `openid`.
	pub scopes: Vec<String>,
	/// The claim with the groups or roles of a person. A path (`realm_access.roles`) when no claim has the whole name.
	pub role_claim: String,
}

/// What the service says about itself.
#[derive(Debug, Clone, Deserialize)]
struct Discovery {
	issuer: String,
	authorization_endpoint: String,
	token_endpoint: String,
	userinfo_endpoint: Option<String>,
	token_endpoint_auth_methods_supported: Option<Vec<String>>,
}

/// A sign-in service, over HTTPS.
#[derive(Debug)]
pub struct OidcClient {
	http: Client,
	options: OidcOptions,
	/// The last answer, or why there was none.
	known: Mutex<Option<(Instant, Result<Discovery, String>)>>,
}

/// The service didn't do its part. Only the log says what: the person at the sign-in page can't change it.
fn failed(message: impl Into<String>) -> Error {
	Error::Connection(message.into())
}

fn random() -> Result<Secret> {
	let mut bytes = [0_u8; 32];
	getrandom::fill(&mut bytes).map_err(|_| Error::Crypto)?;
	Ok(Secret(URL_SAFE_NO_PAD.encode(bytes)))
}

/// `text` as it is written into a form: a client's name and secret are, before they go into the header.
fn form_encoded(text: &str) -> String {
	Url::parse("form:/")
		.map(|mut url| {
			url.query_pairs_mut().append_key_only(text);
			url.query().unwrap_or_default().to_owned()
		})
		.unwrap_or_default()
}

/// Why nothing came, without the address: it can hold what was asked.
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
	failed(format!("the sign-in service can't be reached{colon}{why}"))
}

/// An error as the service describes it.
#[derive(Deserialize)]
struct Refusal {
	error: String,
	error_description: Option<String>,
}

/// Reads an answer; `what` names it in the log.
async fn answer<T: DeserializeOwned>(sent: reqwest::Result<reqwest::Response>, what: &str) -> Result<T> {
	let mut response = sent.map_err(|e| unreachable(&e))?;
	let status = response.status();
	let mut body = Vec::new();
	while let Some(part) = response.chunk().await.map_err(|e| unreachable(&e))? {
		if body.len() + part.len() > MAX_ANSWER {
			return Err(failed(format!("the sign-in service's {what} is too long")));
		}
		body.extend_from_slice(&part);
	}
	if status.is_success() {
		return serde_json::from_slice(&body)
			.map_err(|_| failed(format!("the sign-in service's {what} isn't what OIDC describes")));
	}
	let why = serde_json::from_slice::<Refusal>(&body).map_or_else(
		|_| String::new(),
		|r| format!(": {} {}", r.error, r.error_description.unwrap_or_default()),
	);
	let why: String = why.chars().filter(|c| !c.is_control()).take(500).collect();
	Err(failed(format!("the sign-in service's {what}: {status}{why}")))
}

#[derive(Deserialize)]
struct Tokens {
	id_token: Secret,
	access_token: Option<Secret>,
}

type Claims = Map<String, Value>;

fn text<'a>(claims: &'a Claims, name: &str) -> &'a str {
	claims.get(name).and_then(Value::as_str).unwrap_or_default().trim()
}

/// A moment in seconds; some services write it with a fraction.
fn seconds(claims: &Claims, name: &str) -> Option<i64> {
	let value = claims.get(name)?;
	#[allow(clippy::cast_possible_truncation, reason = "a moment, and too large ones stay large")]
	value.as_i64().or_else(|| value.as_f64().map(|n| n as i64))
}

fn one_or_more(value: &Value) -> Vec<String> {
	match value {
		Value::String(one) => vec![one.clone()],
		Value::Array(list) => list.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
		_ => Vec::new(),
	}
}

/// The groups or roles in `claims`; `None`: they aren't said.
fn belongs_to(claims: &Claims, claim: &str) -> Option<Vec<String>> {
	if let Some(value) = claims.get(claim) {
		return Some(one_or_more(value));
	}
	let mut path = claim.split('.');
	let mut value = claims.get(path.next()?)?;
	for step in path {
		value = value.get(step)?;
	}
	Some(one_or_more(value))
}

/// The claims of an ID token. Its signature isn't checked: it came from the service itself, over the connection SSMW
/// opened to it, which says the same (OIDC Core 3.1.3.7, point 6).
fn read(token: &Secret) -> Option<Claims> {
	let mut parts = token.expose().split('.');
	let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
	if parts.next().is_some() {
		return None;
	}
	let bytes = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
	serde_json::from_slice(&bytes).ok()
}

fn same_issuer(one: &str, other: &str) -> bool {
	one.trim_end_matches('/') == other.trim_end_matches('/')
}

impl OidcClient {
	pub fn new(mut options: OidcOptions) -> Result<Self, String> {
		let OidcOptions { issuer, client_id, .. } = &options;
		let (issuer, client_id) = (
			issuer.trim().trim_end_matches('/').to_owned(),
			client_id.trim().to_owned(),
		);
		(options.issuer, options.client_id) = (issuer, client_id);
		let issuer = Url::parse(&options.issuer).map_err(|e| format!("`{}`: {e}", options.issuer))?;
		if !matches!(issuer.scheme(), "https" | "http") || issuer.query().is_some() || issuer.fragment().is_some() {
			return Err(format!("`{}` is not the address of a sign-in service", options.issuer));
		}
		if options.client_id.is_empty() {
			return Err("the client id is missing".into());
		}
		if issuer.scheme() == "http" {
			tracing::warn!(
				issuer = options.issuer,
				"signing in without encryption: anyone in between can sign in as anybody. Only for tests"
			);
		}
		let http = Client::builder()
			.tls_backend_native()
			.user_agent(concat!("SSMW/", env!("CARGO_PKG_VERSION")))
			.timeout(PATIENCE)
			// A secret goes to the address it is for, and nowhere that address points at.
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.map_err(|e| e.to_string())?;
		Ok(Self {
			http,
			options,
			known: Mutex::new(None),
		})
	}

	/// Whether the service answers and is the one that was named.
	pub async fn check(&self) -> Result<()> {
		self.discovery().await.map(drop)
	}

	async fn discovery(&self) -> Result<Discovery> {
		// Whoever comes meanwhile waits for the same answer.
		let mut known = self.known.lock().await;
		if let Some((since, last)) = &*known
			&& since.elapsed() < if last.is_ok() { KNOWN_FOR } else { AFTER_FAILURE }
		{
			return last.clone().map_err(failed);
		}
		let found = self.ask_about_itself().await;
		let kept = found.as_ref().map(Clone::clone).map_err(ToString::to_string);
		*known = Some((Instant::now(), kept));
		drop(known);
		found
	}

	async fn ask_about_itself(&self) -> Result<Discovery> {
		let issuer = &self.options.issuer;
		let sent = self
			.http
			.get(format!("{issuer}/.well-known/openid-configuration"))
			.timeout(PATIENCE_AT_FIRST)
			.send();
		let found: Discovery = answer(sent.await, "description of itself").await?;
		if !same_issuer(&found.issuer, issuer) {
			return Err(failed(format!(
				"the sign-in service calls itself `{}`, not `{issuer}`: use that as its address",
				found.issuer
			)));
		}
		let plain = issuer.starts_with("http://");
		let addresses = [
			Some(&found.authorization_endpoint),
			Some(&found.token_endpoint),
			found.userinfo_endpoint.as_ref(),
		];
		for address in addresses.into_iter().flatten() {
			let scheme = Url::parse(address).map(|u| u.scheme().to_owned()).unwrap_or_default();
			if scheme != "https" && !(plain && scheme == "http") {
				return Err(failed(format!(
					"the sign-in service names `{address}`, which isn't https"
				)));
			}
		}
		Ok(found)
	}

	/// Trades the code for the tokens.
	async fn tokens(&self, service: &Discovery, back: &str, code: &Secret, verifier: &Secret) -> Result<Tokens> {
		let mut form = vec![
			("grant_type", "authorization_code"),
			("code", code.expose()),
			("redirect_uri", back),
			("code_verifier", verifier.expose()),
		];
		let mut request = self.http.post(&service.token_endpoint);
		let id = self.options.client_id.as_str();
		// Not said: the header, as the standard has it.
		let takes = |way: &str| {
			service
				.token_endpoint_auth_methods_supported
				.as_ref()
				.map_or(way == "client_secret_basic", |all| all.iter().any(|w| w == way))
		};
		match &self.options.client_secret {
			None => form.push(("client_id", id)),
			Some(secret) if takes("client_secret_basic") => {
				request = request.basic_auth(form_encoded(id), Some(form_encoded(secret.expose())));
			}
			Some(secret) if takes("client_secret_post") => {
				form.extend([("client_id", id), ("client_secret", secret.expose())]);
			}
			Some(_) => {
				return Err(failed(
					"the sign-in service takes no client secret, neither in a header nor in a form",
				));
			}
		}
		answer(request.form(&form).send().await, "answer to the code").await
	}

	/// Whether the ID token is the service's, for SSMW, for this sign-in, and fresh.
	fn check_claims(&self, claims: &Claims, nonce: &Secret, now_s: i64) -> Result<(), String> {
		let id = self.options.client_id.as_str();
		if !same_issuer(text(claims, "iss"), &self.options.issuer) {
			return Err(format!("it is from `{}`", text(claims, "iss")));
		}
		let audience = claims.get("aud").map(one_or_more).unwrap_or_default();
		if !audience.iter().any(|a| a == id) {
			return Err("it is for another program".into());
		}
		let party = text(claims, "azp");
		if (party.is_empty() && audience.len() > 1) || (!party.is_empty() && party != id) {
			return Err("it was given to another program".into());
		}
		if seconds(claims, "exp").is_none_or(|until| until.saturating_add(SKEW_S) <= now_s) {
			return Err("it is too old: compare the clocks of both computers".into());
		}
		if seconds(claims, "iat").is_none_or(|since| since.saturating_sub(SKEW_S) > now_s) {
			return Err("it is from the future: compare the clocks of both computers".into());
		}
		if text(claims, "nonce") != nonce.expose() {
			return Err("it belongs to another sign-in".into());
		}
		if text(claims, "sub").is_empty() {
			return Err("it names nobody".into());
		}
		Ok(())
	}

	/// What the ID token leaves out: many services say names and groups only when asked.
	async fn complete(&self, service: &Discovery, claims: &mut Claims, access: Option<&Secret>) -> Result<()> {
		let whole = belongs_to(claims, &self.options.role_claim).is_some()
			&& ["preferred_username", "name"]
				.iter()
				.all(|n| !text(claims, n).is_empty());
		let (false, Some(address), Some(access)) = (whole, &service.userinfo_endpoint, access) else {
			return Ok(());
		};
		let sent = self.http.get(address).bearer_auth(access.expose()).send().await;
		let more: Claims = answer(sent, "answer about the person").await?;
		if text(&more, "sub") != text(claims, "sub") {
			return Err(failed("the sign-in service answered about another person"));
		}
		for (name, value) in more {
			claims.entry(name).or_insert(value);
		}
		Ok(())
	}
}

#[async_trait]
impl SignInService for OidcClient {
	async fn begin(&self, back: &str) -> Result<BegunSignIn> {
		let service = self.discovery().await?;
		let (state, nonce, verifier) = (random()?, random()?, random()?);
		let mut url = Url::parse(&service.authorization_endpoint).map_err(|e| failed(e.to_string()))?;
		let mut scope = String::from("openid");
		for more in self.options.scopes.iter().filter(|s| *s != "openid") {
			scope.push(' ');
			scope.push_str(more);
		}
		url
			.query_pairs_mut()
			.append_pair("response_type", "code")
			.append_pair("client_id", &self.options.client_id)
			.append_pair("redirect_uri", back)
			.append_pair("scope", &scope)
			.append_pair("state", state.expose())
			.append_pair("nonce", nonce.expose())
			.append_pair(
				"code_challenge",
				&URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.expose())),
			)
			.append_pair("code_challenge_method", "S256");
		Ok(BegunSignIn {
			url: url.into(),
			state,
			nonce,
			verifier,
		})
	}

	async fn finish(&self, back: &str, code: &Secret, begun: &BegunSignIn) -> Result<Person> {
		let service = self.discovery().await?;
		let tokens = self.tokens(&service, back, code, &begun.verifier).await?;
		let mut claims = read(&tokens.id_token).ok_or_else(|| failed("the sign-in service's ID token can't be read"))?;
		let now_s = SystemTime::now()
			.duration_since(SystemTime::UNIX_EPOCH)
			.map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
		self
			.check_claims(&claims, &begun.nonce, now_s)
			.map_err(|why| failed(format!("the sign-in service's ID token is refused: {why}")))?;
		self
			.complete(&service, &mut claims, tokens.access_token.as_ref())
			.await?;
		let subject = text(&claims, "sub");
		let called = ["preferred_username", "email"]
			.into_iter()
			.map(|n| text(&claims, n))
			.find(|n| !n.is_empty())
			.unwrap_or(subject);
		Ok(Person {
			known: KnownAs {
				// As it is configured: with or without the last slash it is the same service.
				issuer: self.options.issuer.clone(),
				subject: subject.to_owned(),
			},
			user_name: called.to_owned(),
			display_name: text(&claims, "name").to_owned(),
			belongs_to: belongs_to(&claims, &self.options.role_claim).unwrap_or_default(),
		})
	}
}

#[cfg(test)]
mod tests;
