//! Against a token service of our own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde_json::{Value, json};
use sha2::Digest as _;

use super::*;

type Fields = HashMap<String, String>;

/// What was asked, and the answers still to give.
#[derive(Default)]
struct Service {
	asked: Mutex<Vec<Fields>>,
	answers: Mutex<Vec<(u16, Value)>>,
}

impl Service {
	fn answer(&self, fields: Fields) -> (StatusCode, Json<Value>) {
		self.asked.lock().expect("lock").push(fields);
		let mut answers = self.answers.lock().expect("lock");
		let (status, body) = if answers.is_empty() {
			(500, json!({}))
		} else {
			answers.remove(0)
		};
		(StatusCode::from_u16(status).expect("status"), Json(body))
	}

	fn asked(&self) -> Vec<Fields> {
		self.asked.lock().expect("lock").clone()
	}
}

async fn form(
	State(service): State<Arc<Service>>,
	Path((directory, what)): Path<(String, String)>,
	Form(mut fields): Form<Fields>,
) -> (StatusCode, Json<Value>) {
	fields.insert("path".into(), format!("{directory} {what}"));
	service.answer(fields)
}

async fn machine_asks(
	State(service): State<Arc<Service>>,
	headers: HeaderMap,
	Query(mut fields): Query<Fields>,
) -> (StatusCode, Json<Value>) {
	for name in ["metadata", "x-identity-header"] {
		if let Some(value) = headers.get(name) {
			fields.insert(name.into(), value.to_str().expect("text").into());
		}
	}
	service.answer(fields)
}

/// The service with these answers, and a client that asks it.
async fn service(answers: Vec<(u16, Value)>) -> (Arc<Service>, EntraClient, String) {
	let service = Arc::new(Service {
		answers: Mutex::new(answers),
		..Service::default()
	});
	let app = Router::new()
		.route("/{directory}/oauth2/v2.0/{what}", post(form))
		.route("/machine", get(machine_asks))
		.with_state(Arc::clone(&service));
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("port");
	let address = format!("http://{}", listener.local_addr().expect("address"));
	tokio::spawn(async move { axum::serve(listener, app).await });
	let client = EntraClient::new(EntraOptions {
		client_id: None,
		authority: Some(address.clone()),
	})
	.expect("client");
	(service, client, address)
}

fn place() -> EntraPlace {
	EntraPlace {
		cloud: Cloud::Public,
		directory: "contoso.com".into(),
	}
}

fn token(access: &str) -> Value {
	json!({ "token_type": "Bearer", "access_token": access, "expires_in": 3599, "refresh_token": "again" })
}

const ID: &str = "11111111-2222-3333-4444-555555555555";

#[tokio::test]
async fn a_program_gives_its_secret() {
	let refusal = json!({
		"error": "invalid_client",
		"error_description": "AADSTS7000215: Invalid client secret provided. Trace ID: 1 Correlation ID: 2",
	});
	let (service, client, _) = service(vec![(200, token("t")), (401, refusal), (500, json!([]))]).await;
	let ask = async || client.program(&place(), ID, &Secret("s3cret".into())).await;
	let given = ask().await.expect("token");
	assert_eq!((given.access.expose(), given.lasts.as_secs()), ("t", 3599));
	let asked = &service.asked()[0];
	assert_eq!(asked["path"], "contoso.com token");
	assert_eq!(asked["grant_type"], "client_credentials");
	assert_eq!(asked["client_secret"], "s3cret");
	assert_eq!(asked["scope"], "https://database.windows.net/.default");
	let err = ask().await.expect_err("refused").to_string();
	assert_eq!(err, "AADSTS7000215: Invalid client secret provided.");
	assert!(ask().await.expect_err("odd").to_string().contains("doesn't understand"));
}

#[tokio::test]
async fn nobody_answers() {
	let client = EntraClient::new(EntraOptions {
		authority: Some("http://127.0.0.1:1".into()),
		..EntraOptions::default()
	})
	.expect("client");
	let err = client
		.program(&place(), ID, &Secret("s3cret".into()))
		.await
		.expect_err("nobody");
	assert!(err.to_string().starts_with("Microsoft Entra can't be reached"), "{err}");
	for wrong in ["ftp://x", "nothing"] {
		let options = EntraOptions {
			authority: Some(wrong.into()),
			..EntraOptions::default()
		};
		assert!(EntraClient::new(options).is_err(), "{wrong}");
	}
}

#[tokio::test]
async fn a_code_until_it_was_typed() {
	let waiting = || {
		(
			400,
			json!({ "error": "authorization_pending", "error_description": "wait" }),
		)
	};
	let code = json!({
		"device_code": "device", "user_code": "ABCD-EFGH", "expires_in": 900, "interval": 1,
		"verification_uri": "https://microsoft.com/devicelogin", "message": "…",
	});
	let (service, client, _) = service(vec![(200, code), waiting(), waiting(), (200, token("t"))]).await;
	let started = client.start(&place(), "", EntraWay::Code).await.expect("start");
	assert_eq!(
		started.prompt,
		Prompt::Code {
			code: "ABCD-EFGH".into(),
			url: "https://microsoft.com/devicelogin".into(),
			minutes: 15,
		}
	);
	let token = started.token.await.expect("token");
	assert_eq!(token.refresh, Some(Secret("again".into())));
	let asked = service.asked();
	assert_eq!(asked.len(), 4);
	assert_eq!(
		asked[0]["scope"],
		"https://database.windows.net/.default offline_access openid profile"
	);
	assert_eq!(asked[3]["device_code"], "device");
}

#[tokio::test]
async fn a_page_that_is_no_page() {
	let code = json!({
		"device_code": "device", "user_code": "A", "expires_in": "900", "verification_uri": "javascript:alert(1)",
	});
	let (_, client, _) = service(vec![(200, code)]).await;
	assert!(client.start(&place(), "", EntraWay::Code).await.is_err());
}

#[tokio::test]
async fn a_sign_in_that_is_over() {
	let gone = json!({ "error": "invalid_grant", "error_description": "AADSTS70043: expired" });
	let (service, client, _) = service(vec![(200, token("t2")), (400, gone)]).await;
	let refresh = async || client.refresh(&place(), &Secret("again".into())).await;
	assert_eq!(refresh().await.expect("token").access.expose(), "t2");
	assert_eq!(service.asked()[0]["refresh_token"], "again");
	assert!(matches!(refresh().await, Err(Error::EntraSignIn)));
}

#[tokio::test]
async fn in_the_browser_and_back() {
	let (service, client, address) = service(vec![(200, token("t"))]).await;
	let started = client
		.start(&place(), "alice@contoso.com", EntraWay::Browser)
		.await
		.expect("start");
	let page = reqwest::Url::parse(started.prompt.url()).expect("url");
	assert!(
		page
			.as_str()
			.starts_with(&format!("{address}/contoso.com/oauth2/v2.0/authorize?"))
	);
	let sent: Fields = page.query_pairs().into_owned().collect();
	assert_eq!(sent["login_hint"], "alice@contoso.com");
	assert_eq!(sent["code_challenge_method"], "S256");
	let back = sent["redirect_uri"].clone();
	let signed_in = tokio::spawn(started.token);
	let browser = super::client(true).expect("browser");
	let visit = async |path: String| browser.get(format!("{back}{path}")).send().await.expect("answer");
	// Somebody else's page doesn't end it.
	assert_eq!(visit("/?code=evil&state=guess".into()).await.status(), 404);
	let answer = visit(format!("/?code=good&state={}", sent["state"])).await;
	assert_eq!(answer.status(), 200);
	assert!(answer.text().await.expect("page").contains("You are signed in"));
	assert_eq!(signed_in.await.expect("task").expect("token").access.expose(), "t");
	let asked = &service.asked()[0];
	assert_eq!((asked["code"].as_str(), &asked["redirect_uri"]), ("good", &back));
	// The number behind the challenge.
	let challenge =
		base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha2::Sha256::digest(&asked["code_verifier"]));
	assert_eq!(challenge, sent["code_challenge"]);
	// The port is closed again.
	assert!(browser.get(&back).send().await.is_err());
}

#[tokio::test]
async fn the_computer_itself() {
	use crate::machine::{Surroundings, token as ask};
	// Some give the end as text, and no duration.
	let until = json!({ "access_token": "t", "expires_on": "4102444800" });
	let (service, client, address) = service(vec![(200, token("t")), (200, until), (200, token("t"))]).await;
	let machine = Some(format!("{address}/machine"));
	let around = Surroundings {
		virtual_machine: machine.clone(),
		..Surroundings::default()
	};
	ask(&client, Cloud::Public, None, &around).await.expect("token");
	let app = Surroundings {
		endpoint: machine.zip(Some(Secret("word".into()))),
		..Surroundings::default()
	};
	let token = ask(&client, Cloud::Public, Some(ID), &app).await.expect("token");
	assert_eq!(token.lasts.as_secs(), 86_400);
	let file = std::env::temp_dir().join(format!("ssmw-entra-{}", std::process::id()));
	std::fs::write(&file, "jwt\n").expect("file");
	let cluster = Surroundings {
		cluster: Some((file.clone(), "contoso.com".into(), ID.into())),
		..Surroundings::default()
	};
	ask(&client, Cloud::Public, None, &cluster).await.expect("token");
	std::fs::remove_file(file).expect("gone");
	let asked = service.asked();
	assert_eq!(asked[0]["metadata"], "true");
	assert_eq!(asked[0]["resource"], "https://database.windows.net/");
	assert_eq!(
		(asked[1]["x-identity-header"].as_str(), asked[1]["client_id"].as_str()),
		("word", ID)
	);
	assert_eq!(
		(asked[2]["client_assertion"].as_str(), asked[2]["client_id"].as_str()),
		("jwt", ID)
	);
}
