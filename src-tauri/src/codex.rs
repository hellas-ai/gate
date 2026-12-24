//! A ChatGPT subscription served as a signed HTTP Responses upstream.
//! Device sign-in keeps rotating tokens in Gate's native vault; the upstream
//! references them via `HttpSecretStore` with no credential files on disk.
mod login;
#[cfg(test)]
mod tests;

pub(crate) use login::Login;

use crate::vault::Vault;
use hellas_fetch::HttpTrustRoots;
use hellas_providers::HttpSecretConfig;
use hellas_sdk::{FetchRoute, daemon_config::Credential};

pub(crate) const HOST: &str = "chatgpt.com";
pub(crate) const ORIGIN: &str = "https://chatgpt.com";
pub(crate) const PATH: &str = "/backend-api/codex/responses";

/// Vault-backed header credentials for a signed-in ChatGPT Codex route.
pub(crate) fn credentials(vault: &Vault, service: &str, method: &str) -> Vec<Credential> {
    let route = FetchRoute::new(service, method);
    vec![
        Credential {
            trust_roots: HttpTrustRoots::WebPki,
            origin: ORIGIN.into(),
            header_name: "authorization".into(),
            source: HttpSecretConfig {
                secret_store: Some(vault.http_secret_store(&login::access_key(&route))),
                prefix: "Bearer ".into(),
                ..Default::default()
            },
        },
        Credential {
            trust_roots: HttpTrustRoots::WebPki,
            origin: ORIGIN.into(),
            header_name: "chatgpt-account-id".into(),
            source: HttpSecretConfig {
                secret_store: Some(vault.http_secret_store(&login::account_key(&route))),
                prefix: String::new(),
                ..Default::default()
            },
        },
    ]
}
