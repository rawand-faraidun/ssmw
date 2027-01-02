//! Against a sign-in service of our own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as Lock};

use axum::extract::{Form, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;

use super::*;

const BACK: &str = "https://ssmw.example.com/api/auth/oidc/callback";

#[derive(Default)]
struct Fake {
	/// Laid over what it says about itself.
	about: Lock<Value>,
	/// Laid over the claims of the ID token.
	claims: Lock<Value>,
	userinfo: Lock<Value>,
	/// Forms sent to the token endpoint, with the header.
	asked: Lock<Vec<HashMap<String, String>>>,
	nonce: Lock<String>,
	described: Lock<u32>,
}

fn over(mut base: Value, more: &Value) -> Value {
	for (name, value) in more.as_object().into_iter().flatten() {
		if value.is_null() {
			base.as_object_mut().expect("object").remove(name);
		} else {
			base[name] = value.clone();
		}
	}
	base
}

fn now_s() -> i64 {
	i64::try_from(
		SystemTime::now()
			.duration_since(SystemTime::UNIX_EPOCH)
			.expect("clock")
			.as_secs(),
	)
	.expect("seconds")
}

async fn token(
	State((fake, address)): State<(Arc<Fake>, String)>,
	headers: HeaderMap,
	Form(mut form): Form<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
	if let Some(basic) = headers.get(header::AUTHORIZATION) {
		form.insert("header".into(), basic.to_str().expect("text").into());
	}
	let good = form.get("code").is_some_and(|c| c == "code");
	fake.asked.lock().expect("lock").push(form);
	if !good {
		let said = json!({ "error": "invalid_grant", "error_description": "Code not valid" });
		return (StatusCode::BAD_REQUEST, Json(said));
	}
	let claims = json!({
		"iss": address, "aud": "ssmw", "sub": "42", "nonce": *fake.nonce.lock().expect("lock"),
		"exp": now_s() + 300, "iat": now_s(), "preferred_username": "ana", "name": "Ana Example", "groups": ["dba"],
	});
	let claims = over(claims, &fake.claims.lock().expect("lock"));
	let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
	let id_token = format!("{}.{}.c2ln", part(&json!({ "alg": "RS256" })), part(&claims));
	(
		StatusCode::OK,
		Json(json!({ "id_token": id_token, "access_token": "access", "token_type": "Bearer" })),
	)
}

async fn userinfo(State((fake, _)): State<(Arc<Fake>, String)>, headers: HeaderMap) -> (StatusCode, Json<Value>) {
	if headers.get(header::AUTHORIZATION).is_none_or(|h| h != "Bearer access") {
		return (StatusCode::UNAUTHORIZED, Json(json!({})));
	}
	(StatusCode::OK, Json(fake.userinfo.lock().expect("lock").clone()))
}

async fn about(State((fake, address)): State<(Arc<Fake>, String)>) -> Json<Value> {
	*fake.described.lock().expect("lock") += 1;
	let base = json!({
		"issuer": address,
		"authorization_endpoint": format!("{address}/authorize?tenant=a"),
		"token_endpoint": format!("{address}/token"),
		"userinfo_endpoint": format!("{address}/userinfo"),
	});
	Json(over(base, &fake.about.lock().expect("lock")))
}

async fn service() -> (Arc<Fake>, String) {
	let fake = Arc::new(Fake::default());
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("port");
	let address = format!("http://{}", listener.local_addr().expect("address"));
	let app = Router::new()
		.route("/.well-known/openid-configuration", get(about))
		.route("/token", post(token))
		.route("/userinfo", get(userinfo))
		.with_state((Arc::clone(&fake), address.clone()));
	tokio::spawn(async move { axum::serve(listener, app).await });
	(fake, address)
}

fn options(issuer: &str) -> OidcOptions {
	OidcOptions {
		issuer: issuer.into(),
		client_id: "ssmw".into(),
		client_secret: Some(Secret("p+w d".into())),
		scopes: vec!["openid".into(), "profile".into(), "email".into()],
		role_claim: "groups".into(),
	}
}

fn client(issuer: &str) -> OidcClient {
	OidcClient::new(options(issuer)).expect("client")
}

async fn whole(fake: &Fake, client: &OidcClient) -> Result<Person> {
	let begun = client.begin(BACK).await?;
	begun.nonce.expose().clone_into(&mut fake.nonce.lock().expect("lock"));
	client.finish(BACK, &Secret("code".into()), &begun).await
}

#[tokio::test]
async fn somebody_goes_there_and_comes_back() {
	let (fake, address) = service().await;
	// With the last slash it is the same service.
	let client = client(&format!("{address}/"));
	let begun = client.begin(BACK).await.expect("begun");
	let url = Url::parse(&begun.url).expect("address");
	let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
	assert_eq!(query["tenant"], "a", "what the address had stays");
	assert_eq!(
		(query["scope"].as_str(), query["redirect_uri"].as_str()),
		("openid profile email", BACK)
	);
	assert_eq!((&query["state"], &query["nonce"]), (&begun.state.0, &begun.nonce.0));
	assert_eq!(
		query["code_challenge"],
		URL_SAFE_NO_PAD.encode(Sha256::digest(begun.verifier.expose()))
	);
	assert!(!begun.url.contains(begun.verifier.expose()));
	let person = whole(&fake, &client).await.expect("in");
	assert_eq!(
		person,
		Person {
			known: KnownAs {
				issuer: address,
				subject: "42".into(),
			},
			user_name: "ana".into(),
			display_name: "Ana Example".into(),
			belongs_to: vec!["dba".into()],
		}
	);
	let asked = fake.asked.lock().expect("lock").remove(0);
	assert_eq!((asked["redirect_uri"].as_str(), asked["code"].as_str()), (BACK, "code"));
	let header = base64::engine::general_purpose::STANDARD.encode("ssmw:p%2Bw+d");
	assert_eq!(asked["header"], format!("Basic {header}"));
	assert!(!asked.contains_key("client_secret"));
	assert_eq!(*fake.described.lock().expect("lock"), 1, "asked once an hour");
}

#[tokio::test]
async fn the_secret_goes_where_the_service_takes_it() {
	let (fake, address) = service().await;
	*fake.about.lock().expect("lock") = json!({ "token_endpoint_auth_methods_supported": ["client_secret_post"] });
	whole(&fake, &client(&address)).await.expect("in");
	let asked = fake.asked.lock().expect("lock").remove(0);
	assert_eq!(asked["client_secret"], "p+w d");
	assert!(!asked.contains_key("header"));
	let public = OidcClient::new(OidcOptions {
		client_secret: None,
		..options(&address)
	});
	whole(&fake, &public.expect("client")).await.expect("in");
	let asked = fake.asked.lock().expect("lock").remove(0);
	assert_eq!(asked["client_id"], "ssmw");
	assert!(!asked.contains_key("client_secret") && !asked.contains_key("header"));
	*fake.about.lock().expect("lock") = json!({ "token_endpoint_auth_methods_supported": ["private_key_jwt"] });
	assert!(whole(&fake, &client(&address)).await.is_err());
}

#[tokio::test]
async fn tokens_that_are_not_ours_are_refused() {
	let (fake, address) = service().await;
	let client = client(&address);
	for wrong in [
		json!({ "iss": "https://other.example.com" }),
		json!({ "aud": "other" }),
		json!({ "aud": ["other", "another"] }),
		json!({ "aud": ["ssmw", "other"] }),
		json!({ "azp": "other" }),
		json!({ "exp": now_s() - 120 }),
		json!({ "exp": null }),
		json!({ "iat": now_s() + 600 }),
		json!({ "iat": null }),
		json!({ "nonce": "other" }),
		json!({ "nonce": null }),
		json!({ "sub": null }),
		json!({ "sub": "" }),
	] {
		*fake.claims.lock().expect("lock") = wrong.clone();
		let result = whole(&fake, &client).await;
		assert!(matches!(result, Err(Error::Connection(_))), "{wrong}: {result:?}");
	}
	for right in [
		json!({ "aud": ["ssmw", "other"], "azp": "ssmw" }),
		json!({ "exp": now_s() - 30 }),
		json!({ "exp": 4_102_444_800.5 }),
	] {
		*fake.claims.lock().expect("lock") = right.clone();
		assert!(whole(&fake, &client).await.is_ok(), "{right}");
	}
	let begun = client.begin(BACK).await.expect("begun");
	let refused = client.finish(BACK, &Secret("wrong".into()), &begun).await;
	let text = refused.expect_err("refused").to_string();
	assert!(text.contains("invalid_grant Code not valid"), "{text}");
}

#[tokio::test]
async fn what_the_token_leaves_out_is_asked_for() {
	let (fake, address) = service().await;
	let client = client(&address);
	*fake.claims.lock().expect("lock") = json!({ "groups": null, "name": null });
	*fake.userinfo.lock().expect("lock") =
		json!({ "sub": "42", "groups": "ops", "name": "Ana", "preferred_username": "other", "nonce": "x" });
	let person = whole(&fake, &client).await.expect("in");
	assert_eq!(
		(
			person.user_name.as_str(),
			person.display_name.as_str(),
			person.belongs_to
		),
		("ana", "Ana", vec!["ops".to_owned()])
	);
	*fake.userinfo.lock().expect("lock") = json!({ "sub": "43", "groups": ["dba"] });
	assert!(whole(&fake, &client).await.is_err(), "somebody else");
	// A service without that page: what the token says has to do.
	*fake.about.lock().expect("lock") = json!({ "userinfo_endpoint": null });
	*fake.claims.lock().expect("lock") = json!({ "groups": null, "preferred_username": null, "email": "a@example.com" });
	let person = whole(&fake, &OidcClient::new(options(&address)).expect("client"))
		.await
		.expect("in");
	assert_eq!(
		(person.user_name.as_str(), person.belongs_to.len()),
		("a@example.com", 0)
	);
}

#[tokio::test]
async fn a_service_that_is_another_one_is_refused() {
	let (fake, address) = service().await;
	*fake.about.lock().expect("lock") = json!({ "issuer": "https://other.example.com" });
	let text = client(&address).check().await.expect_err("another").to_string();
	assert!(text.contains("https://other.example.com"), "{text}");
	*fake.about.lock().expect("lock") = json!({ "token_endpoint": "javascript:alert(1)" });
	assert!(client(&address).check().await.is_err());
	*fake.about.lock().expect("lock") = json!({});
	client(&address).check().await.expect("it answers");
	assert!(client("http://127.0.0.1:1").check().await.is_err());
	for wrong in [
		"",
		"id.example.com",
		"ftp://id.example.com",
		"https://id.example.com/?a=1",
	] {
		assert!(OidcClient::new(options(wrong)).is_err(), "{wrong}");
	}
}

#[test]
fn groups_are_found_in_a_claim_or_on_a_path() {
	let claims = json!({
		"https://example.com/roles": ["a"], "realm_access": { "roles": ["b", 1, "c"] }, "one": "d", "none": 5,
	});
	let claims = claims.as_object().expect("object");
	let found = |name: &str| belongs_to(claims, name);
	assert_eq!(found("https://example.com/roles"), Some(vec!["a".into()]));
	assert_eq!(found("realm_access.roles"), Some(vec!["b".into(), "c".into()]));
	assert_eq!(found("one"), Some(vec!["d".into()]));
	assert_eq!(found("none"), Some(vec![]));
	assert_eq!((found("groups"), found("one.two")), (None, None));
}
