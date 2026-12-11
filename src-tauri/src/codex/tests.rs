use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
async fn device_sign_in_refreshes_and_populates_vault_credentials() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let vault = crate::vault::Vault::fixture(temp.path());
    let clock: login::Clock = Arc::new(crate::test_support::context());
    let now = crate::control::now(&clock).0 / 1000;
    let route = FetchRoute::new("my-account", "responses");
    let jwt = |exp| {
        format!(
            "e30.{}.x",
            URL_SAFE_NO_PAD.encode(
                json!({"exp":exp,"https://api.openai.com/auth":{"chatgpt_account_id":"account-1"}})
                    .to_string()
            )
        )
    };
    let fresh = jwt(now + 10_000);
    let expired = jwt(1);
    let fresh_at_server = fresh.clone();
    let server = tokio::spawn(async move {
        for step in 0..5 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut headers = String::new();
            loop {
                let mut line = String::new();
                assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                headers.push_str(&line);
            }
            let headers = headers.to_ascii_lowercase();
            let size: usize = headers
                .lines()
                .find_map(|h| h.strip_prefix("content-length: "))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            let mut body = vec![0; size];
            stream.read_exact(&mut body).await.unwrap();
            let body = String::from_utf8(body).unwrap();
            let json_reply = |value: Value| ("200 OK", "application/json", value.to_string());
            let (status, kind, response) = match step {
                0 => {
                    assert!(headers.starts_with("post /api/accounts/deviceauth/usercode "));
                    json_reply(json!({"user_code":"AB-CD","device_auth_id":"private-device"}))
                }
                1 | 2 => {
                    assert!(headers.starts_with("post /api/accounts/deviceauth/token "));
                    assert_eq!(
                        serde_json::from_str::<Value>(&body).unwrap()["device_auth_id"],
                        "private-device"
                    );
                    if step == 1 {
                        ("403 Forbidden", "application/json", "{}".into())
                    } else {
                        json_reply(json!({"authorization_code":"once","code_verifier":"verify"}))
                    }
                }
                3 => {
                    assert!(headers.starts_with("post /oauth/token "));
                    assert!(body.contains("code_verifier=verify"));
                    json_reply(json!({"access_token":expired,"refresh_token":"rotating-1"}))
                }
                _ => {
                    assert!(body.contains("refresh_token=rotating-1"));
                    json_reply(json!({"access_token":fresh_at_server,"refresh_token":"rotating-2"}))
                }
            };
            stream
                .get_mut()
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                        response.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let login = Arc::new(Login::with_issuer(vault.clone(), origin.clone(), clock.clone()).unwrap());
    let code = login.begin(route.clone()).await.unwrap();
    assert_eq!(code, "AB-CD");
    let other = FetchRoute::new("other", "responses");
    assert!(login.finish(&other, &code).await.is_err());
    assert!(!login.finish(&route, &code).await.unwrap());
    assert!(login.finish(&route, &code).await.unwrap());

    // First tokens() call sees the expired JWT and refreshes it, updating vault store entries.
    assert_eq!(login.tokens(&route).await.unwrap().access_token, fresh);
    server.await.unwrap();

    // Vault-backed HttpSecretStore credentials resolve without any secret_file on disk.
    let creds = credentials(&vault, &route.service, &route.method);
    assert_eq!(creds.len(), 2);
    assert!(creds.iter().all(|c| c.source.secret_file.is_none()));
    assert_eq!(
        creds[0]
            .source
            .clone()
            .into_secret()
            .unwrap()
            .resolve(&clock)
            .await
            .unwrap(),
        format!("Bearer {fresh}")
    );
    assert_eq!(
        creds[1]
            .source
            .clone()
            .into_secret()
            .unwrap()
            .resolve(&clock)
            .await
            .unwrap(),
        "account-1"
    );

    let restored = Login::with_issuer(vault, origin, clock.clone()).unwrap();
    assert_eq!(restored.tokens(&route).await.unwrap().access_token, fresh);
    assert!(restored.tokens(&other).await.is_err());
    restored.forget(&route).await.unwrap();
    assert!(restored.tokens(&route).await.is_err());
    assert!(
        creds[0]
            .source
            .clone()
            .into_secret()
            .unwrap()
            .resolve(&clock)
            .await
            .is_err()
    );
}
