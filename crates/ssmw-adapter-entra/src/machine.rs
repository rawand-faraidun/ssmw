//! The managed identity of the computer SSMW runs on: Azure gives its programs a token without a secret of theirs.

use reqwest::Url;
use ssmw_application::Result;
use ssmw_application::ports::{EntraPlace, EntraToken};
use ssmw_domain::Secret;
use ssmw_domain::entra::{Cloud, is_client_id, is_directory};

use crate::{Answer, EntraClient, answer, refused, scope};

/// The service every virtual machine of Azure can ask.
const VIRTUAL_MACHINE: &str = "http://169.254.169.254/metadata/identity/oauth2/token";

/// How long it may take: it is on the same computer.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);

/// What Azure tells the programs it runs, in their environment.
#[derive(Debug, Default)]
pub(crate) struct Surroundings {
	/// App Service, Functions and Container Apps: whom to ask, and the word that shows it is a program of theirs.
	pub(crate) endpoint: Option<(String, Secret)>,
	/// Kubernetes: a file with a token of the cluster, the directory and the identity it stands for.
	pub(crate) cluster: Option<(std::path::PathBuf, String, String)>,
	pub(crate) virtual_machine: Option<String>,
}

impl Surroundings {
	pub(crate) fn read() -> Self {
		let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
		Self {
			endpoint: var("IDENTITY_ENDPOINT").zip(var("IDENTITY_HEADER").map(Secret)),
			cluster: var("AZURE_FEDERATED_TOKEN_FILE")
				.zip(var("AZURE_TENANT_ID"))
				.zip(var("AZURE_CLIENT_ID"))
				.map(|((file, directory), client)| (file.into(), directory, client)),
			virtual_machine: None,
		}
	}
}

pub(crate) async fn token(
	client: &EntraClient,
	cloud: Cloud,
	client_id: Option<&str>,
	around: &Surroundings,
) -> Result<EntraToken> {
	if let Some((file, directory, own)) = &around.cluster {
		return cluster(client, cloud, file, directory, client_id.unwrap_or(own)).await;
	}
	let (address, version, word) = match &around.endpoint {
		Some((address, word)) => (address.as_str(), "2019-08-01", Some(word)),
		None => (
			around.virtual_machine.as_deref().unwrap_or(VIRTUAL_MACHINE),
			"2018-02-01",
			None,
		),
	};
	let mut url = Url::parse(address).map_err(|_| refused("IDENTITY_ENDPOINT is not an address".into()))?;
	url
		.query_pairs_mut()
		.append_pair("api-version", version)
		.append_pair("resource", cloud.resource());
	if let Some(id) = client_id {
		url.query_pairs_mut().append_pair("client_id", id);
	}
	let ask = client.near.get(url).timeout(PATIENCE);
	let ask = match word {
		Some(word) => ask.header("X-IDENTITY-HEADER", word.expose()),
		None => ask.header("Metadata", "true"),
	};
	let sent = ask.send().await;
	if word.is_none() && sent.is_err() {
		return Err(refused(
			"This computer has no managed identity: SSMW has to run in Azure for that".into(),
		));
	}
	match answer(sent).await? {
		Answer::Token(token) => Ok(token),
		Answer::Refused(error, why) if error == why => Err(refused(format!("The managed identity gave no token: {why}"))),
		Answer::Refused(_, why) => Err(refused(why)),
	}
}

/// The cluster's token, for one of Entra.
async fn cluster(
	client: &EntraClient,
	cloud: Cloud,
	file: &std::path::Path,
	directory: &str,
	client_id: &str,
) -> Result<EntraToken> {
	if !is_directory(directory) || !is_client_id(client_id) {
		return Err(refused("AZURE_TENANT_ID or AZURE_CLIENT_ID is not an id".into()));
	}
	let word = tokio::fs::read_to_string(file)
		.await
		.map(Secret)
		.map_err(|e| refused(format!("AZURE_FEDERATED_TOKEN_FILE: {e}")))?;
	let place = EntraPlace {
		cloud,
		directory: directory.to_owned(),
	};
	let scope = scope(cloud, false);
	let form = [
		("grant_type", "client_credentials"),
		("client_id", client_id),
		(
			"client_assertion_type",
			"urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
		),
		("client_assertion", word.expose().trim()),
		("scope", scope.as_str()),
	];
	client.token(&place, &form).await?.into_token()
}
