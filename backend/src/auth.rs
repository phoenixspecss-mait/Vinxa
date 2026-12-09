use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::Client;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

#[derive(Clone)]
pub struct Auth {
    project: String,
    key: String,
    client: Client,
}

#[derive(Clone)]
pub struct Account(pub Option<String>);

#[derive(Deserialize)]
struct Claims {
    aud: String,
    iss: String,
    sub: String,
}

#[derive(Deserialize)]
struct Lookup {
    users: Vec<User>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    local_id: String,
    #[serde(default)]
    disabled: bool,
}

impl Auth {
    pub fn new(project: String, key: String) -> anyhow::Result<Self> {
        Ok(Self {
            project,
            key,
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(8))
                .build()?,
        })
    }

    pub async fn verify(&self, token: &str) -> Option<String> {
        if token.len() > 8192 {
            return None;
        }
        let body = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
        let claims: Claims = serde_json::from_slice(&body).ok()?;
        if claims.aud != self.project
            || claims.iss != format!("https://securetoken.google.com/{}", self.project)
            || claims.sub.is_empty()
            || claims.sub.len() > 128
        {
            return None;
        }
        // Identity Toolkit validates the supplied ID token before returning the account.
        let response = self.client
            .post("https://identitytoolkit.googleapis.com/v1/accounts:lookup")
            .query(&[("key", &self.key)])
            .json(&json!({ "idToken": token }))
            .send().await.ok()?.error_for_status().ok()?;
        let lookup: Lookup = response.json().await.ok()?;
        lookup.users.into_iter()
            .find(|user| !user.disabled && user.local_id == claims.sub)
            .map(|user| user.local_id)
    }
}
