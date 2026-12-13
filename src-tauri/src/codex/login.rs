//! ChatGPT device sign-in and bearer refresh. Only the short user code leaves
//! Rust; the account and its rotating tokens stay in the native vault.
use crate::vault::Vault;
use anyhow::{Context, anyhow, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hellas_sdk::FetchRoute;
use reqwest::{Client, RequestBuilder, Url};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

fn auth_http_client(https_only: bool) -> anyhow::Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .https_only(https_only)
        .build()?)
}

const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const ISSUER: &str = "https://auth.openai.com";
/// Refresh a bearer this long before it expires.
#[cfg(test)]
const REFRESH_SKEW_SECONDS: u64 = 120;

/// A context of the node's runtime: its clock is the authority's, and its
/// timers bound the Codex stream.
pub(crate) type Clock = Arc<commonware_runtime::tokio::Context>;

pub(crate) struct Login {
    vault: Vault,
    issuer: Url,
    http: Client,
    #[cfg_attr(not(test), expect(dead_code))]
    clock: Clock,
    // Sign-in, refresh and forgetting must not overwrite each other's vault writes.
    pending: Mutex<Option<(FetchRoute, DeviceCode)>>,
}

#[derive(Serialize, Deserialize)]
struct DeviceCode {
    user_code: String,
    device_auth_id: String,
}
#[derive(Deserialize)]
struct Exchange {
    authorization_code: String,
    code_verifier: String,
}
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub(super) struct Tokens {
    pub(super) account_id: String,
    pub(super) access_token: String,
    refresh_token: String,
}

impl Login {
    pub(crate) fn new(vault: Vault, clock: Clock) -> anyhow::Result<Self> {
        Self::with_client(vault, Url::parse(ISSUER)?, auth_http_client(true)?, clock)
    }
    #[cfg(test)]
    pub(super) fn with_issuer(vault: Vault, issuer: Url, clock: Clock) -> anyhow::Result<Self> {
        Self::with_client(
            vault,
            issuer.clone(),
            auth_http_client(issuer.scheme() == "https")?,
            clock,
        )
    }
    fn with_client(vault: Vault, issuer: Url, http: Client, clock: Clock) -> anyhow::Result<Self> {
        Ok(Self {
            vault,
            issuer,
            http,
            clock,
            pending: Mutex::default(),
        })
    }

    /// Start device sign-in for a route and return the code the owner enters.
    pub(crate) async fn begin(&self, route: FetchRoute) -> anyhow::Result<String> {
        let mut pending = self.pending.lock().await;
        let device: DeviceCode = json(
            self.http
                .post(self.issuer.join("api/accounts/deviceauth/usercode")?)
                .json(&serde_json::json!({ "client_id": CLIENT_ID })),
        )
        .await?;
        let code = device.user_code.clone();
        *pending = Some((route, device));
        Ok(code)
    }

    /// Returns false while the owner has not yet approved the code.
    pub(crate) async fn finish(&self, route: &FetchRoute, code: &str) -> anyhow::Result<bool> {
        let mut pending = self.pending.lock().await;
        let (started, device) = pending.as_ref().context("start device sign-in first")?;
        ensure!(
            started == route && device.user_code == code,
            "device sign-in changed; start again"
        );
        let response = self
            .http
            .post(self.issuer.join("api/accounts/deviceauth/token")?)
            .json(device)
            .send()
            .await
            .map_err(|_| anyhow!("ChatGPT sign-in request failed"))?;
        if matches!(response.status().as_u16(), 403 | 404) {
            return Ok(false);
        }
        let exchange: Exchange = parse(response).await?;
        // The exchange is single use; a failure from here on needs a new code.
        *pending = None;
        let issued: TokenResponse = json(self.http.post(self.issuer.join("oauth/token")?).form(&[
            ("grant_type", "authorization_code"),
            ("code", &exchange.authorization_code),
            ("client_id", CLIENT_ID),
            (
                "redirect_uri",
                "https://auth.openai.com/deviceauth/callback",
            ),
            ("code_verifier", &exchange.code_verifier),
        ]))
        .await?;
        ensure!(
            issued.refresh_token.is_some(),
            "ChatGPT sign-in returned no refresh token"
        );
        let tokens = issued.into_tokens(self.read(route).await?.as_ref())?;
        self.save(route, &tokens).await?;
        Ok(true)
    }

    /// The route's bearer, refreshed first if it expires within the skew.
    #[cfg(test)]
    pub(super) async fn tokens(&self, route: &FetchRoute) -> anyhow::Result<Tokens> {
        let _pending = self.pending.lock().await;
        let current = self
            .read(route)
            .await?
            .context("sign in to ChatGPT for this route in Gate")?;
        let now = crate::control::now(&self.clock).0 / 1000;
        if claims(&current.access_token)
            .and_then(|claims| claims["exp"].as_u64())
            .is_some_and(|expires| expires > now.saturating_add(REFRESH_SKEW_SECONDS))
        {
            return Ok(current);
        }
        let issued: TokenResponse = json(self.http.post(self.issuer.join("oauth/token")?).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", &current.refresh_token),
        ]))
        .await?;
        let next = issued.into_tokens(Some(&current))?;
        self.save(route, &next).await?;
        Ok(next)
    }

    pub(crate) async fn cancel(&self, route: &FetchRoute, code: &str) {
        let mut pending = self.pending.lock().await;
        if pending
            .as_ref()
            .is_some_and(|(started, device)| started == route && device.user_code == code)
        {
            *pending = None;
        }
    }

    pub(crate) async fn forget(&self, route: &FetchRoute) -> anyhow::Result<()> {
        let mut pending = self.pending.lock().await;
        if pending
            .as_ref()
            .is_some_and(|(started, _)| started == route)
        {
            *pending = None;
        }
        self.vault.delete(&key(route)).await?;
        self.vault.delete(&access_key(route)).await?;
        self.vault.delete(&account_key(route)).await
    }

    async fn read(&self, route: &FetchRoute) -> anyhow::Result<Option<Tokens>> {
        self.vault
            .get(&key(route))
            .await?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|_| anyhow!("invalid ChatGPT credential in vault"))
            })
            .transpose()
    }
    async fn save(&self, route: &FetchRoute, tokens: &Tokens) -> anyhow::Result<()> {
        let encoded = Zeroizing::new(serde_json::to_vec(tokens)?);
        self.vault.set(&key(route), &encoded).await?;
        self.vault
            .set(&access_key(route), tokens.access_token.as_bytes())
            .await?;
        self.vault
            .set(&account_key(route), tokens.account_id.as_bytes())
            .await
    }
}

impl TokenResponse {
    /// A refresh may omit the account and refresh token, but may not change the account.
    fn into_tokens(self, previous: Option<&Tokens>) -> anyhow::Result<Tokens> {
        let account = |token: &str| {
            claims(token)?["https://api.openai.com/auth"]["chatgpt_account_id"]
                .as_str()
                .map(str::to_owned)
        };
        let account_id = self
            .id_token
            .as_deref()
            .and_then(account)
            .or_else(|| account(&self.access_token))
            .or_else(|| previous.map(|p| p.account_id.clone()))
            .context("ChatGPT token names no account")?;
        ensure!(
            previous.is_none_or(|p| p.account_id == account_id),
            "ChatGPT account differs from the one saved for this route; forget it first"
        );
        let refresh_token = self
            .refresh_token
            .or_else(|| previous.map(|p| p.refresh_token.clone()))
            .context("ChatGPT returned no refresh token")?;
        Ok(Tokens {
            account_id,
            access_token: self.access_token,
            refresh_token,
        })
    }
}

fn key(route: &FetchRoute) -> String {
    let hash = hellas_auth::hash_tuple(
        "gate.codex-account.v1",
        &[route.service.as_bytes(), route.method.as_bytes()],
    );
    format!("codex-{}", hex::encode(hash.as_bytes()))
}

pub(crate) fn access_key(route: &FetchRoute) -> String {
    format!("{}-access", key(route))
}

pub(crate) fn account_key(route: &FetchRoute) -> String {
    format!("{}-account", key(route))
}

/// The unverified payload of a JWT from the fixed issuer: the vendor checks
/// the bearer, and Gate reads only its expiry and account.
fn claims(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()
}

async fn json<T: DeserializeOwned>(request: RequestBuilder) -> anyhow::Result<T> {
    let response = request
        .send()
        .await
        .map_err(|_| anyhow!("ChatGPT sign-in request failed"))?;
    parse(response).await
}
async fn parse<T: DeserializeOwned>(response: reqwest::Response) -> anyhow::Result<T> {
    ensure!(
        response.status().is_success(),
        "ChatGPT sign-in refused (HTTP {})",
        response.status().as_u16()
    );
    response
        .json()
        .await
        .map_err(|_| anyhow!("invalid ChatGPT sign-in response"))
}
