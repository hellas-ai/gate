use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures::StreamExt;
use hellas_adaptors::{OutputEvent, StopReason, TextChannel};
use hellas_executor::{FetchProjector, ProjectedFetch};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

fn sse() -> String {
    [
        json!({"type":"response.created","response":{"id":"r","model":"fixture"}}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":"hel"}),
        json!({"type":"response.output_text.delta","output_index":0,"delta":"lo"}),
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hello"}]}}),
        json!({"type":"response.completed","response":{"id":"r","model":"fixture","usage":{"input_tokens":1,"output_tokens":3,"total_tokens":4}}}),
    ]
    .into_iter()
    .map(|v| format!("event: {}\ndata: {v}\n\n", v["type"].as_str().unwrap()))
    .collect()
}

#[tokio::test]
async fn signed_request_uses_the_signed_in_account_and_projects_the_stream() {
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
    // Fresh well beyond the refresh skew; expired long ago.
    let fresh = jwt(now + 10_000);
    let expired = jwt(1);
    let fresh_at_server = fresh.clone();
    let server = tokio::spawn(async move {
        for step in 0..6 {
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
                4 => {
                    assert!(body.contains("refresh_token=rotating-1"));
                    json_reply(json!({"access_token":fresh_at_server,"refresh_token":"rotating-2"}))
                }
                _ => {
                    assert!(headers.starts_with("post /backend-api/codex/responses "));
                    assert!(headers.contains("chatgpt-account-id: account-1"));
                    assert!(headers.contains(&format!(
                        "authorization: bearer {}",
                        fresh_at_server.to_lowercase()
                    )));
                    let body: Value = serde_json::from_str(&body).unwrap();
                    assert_eq!(body["model"], "fixture");
                    assert_eq!(body["max_output_tokens"], 3);
                    assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
                    assert_eq!(body["store"], false);
                    assert_eq!(body["stream"], true);
                    assert!(body.get("stream_options").is_none());
                    ("200 OK", "text/event-stream", sse())
                }
            };
            stream.get_mut().write_all(format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).as_bytes()).await.unwrap();
        }
    });
    let login = Arc::new(Login::with_issuer(vault.clone(), origin.clone(), clock.clone()).unwrap());
    let code = login.begin(route.clone()).await.unwrap();
    assert_eq!(code, "AB-CD");
    let other = FetchRoute::new("other", "responses");
    assert!(login.finish(&other, &code).await.is_err());
    assert!(!login.finish(&route, &code).await.unwrap());
    assert!(login.finish(&route, &code).await.unwrap());
    let platform = hellas_adaptors::openai::responses::fetch::responses_contract().unwrap();
    assert!(open(&login, &route, &platform).is_err());
    let environment = contract().unwrap().manifest_id();
    assert_eq!(
        open(&login, &route, &contract().unwrap())
            .unwrap()
            .execution_environment(),
        environment
    );
    let previous = contract_for_adaptor("gate-codex-responses-6").unwrap();
    assert_ne!(previous.manifest_id(), environment);
    assert_eq!(
        open(&login, &route, &previous)
            .unwrap()
            .execution_environment(),
        previous.manifest_id()
    );
    let driver = Driver {
        login,
        route: route.clone(),
        environment,
        endpoint: origin.join("backend-api/codex/responses").unwrap(),
    };
    let adaptor = Adaptor {
        environment,
        platform: OpenAiResponsesAdaptorFactory::new().unwrap(),
        preserve_function_call_namespaces: true,
    };
    let signed = FetchCall::new(
        "my-account",
        "responses",
        JsonBytes::new(br#"{"model":"fixture","max_output_tokens":3,"input":"hello"}"#.to_vec()),
        hellas_rpc::InputCommitment::from_digest(hellas_auth::Digest::hash(b"fixture")),
    );
    let mut session = adaptor.create(&signed).unwrap();
    let mut result = driver.run(session.provider_request).await.unwrap();
    session.projector.begin(result.head).unwrap();
    let mut deltas = Vec::new();
    while let Some(chunk) = result.stream.next().await {
        for event in session.projector.project(&chunk.unwrap()).unwrap() {
            let ProjectedFetch::Event(bytes) = event else {
                panic!("terminal before the end of the stream")
            };
            match hellas_rpc::fetch::decode_fetch_event_payload(&bytes).unwrap() {
                OutputEvent::TextDelta {
                    channel: TextChannel::Output,
                    delta,
                    ..
                } => deltas.push(delta),
                other => panic!("unexpected event {other:?}"),
            }
        }
    }
    // The done item repeats streamed text; it must not be sent twice.
    assert_eq!(deltas, ["hel", "lo"]);
    let finished = session.projector.finish().unwrap();
    let [ProjectedFetch::Terminal(terminal)] = finished.as_slice() else {
        panic!("expected one terminal")
    };
    assert!(matches!(
        hellas_rpc::fetch::decode_fetch_terminal_payload(terminal).unwrap(),
        hellas_rpc::fetch::FetchTerminalPayload::Finished { stop_reason: StopReason::EndOfText, usage: Some(usage), .. }
            if usage.output_tokens == Some(3)
    ));
    server.await.unwrap();
    let restored = Login::with_issuer(vault, origin, clock).unwrap();
    assert_eq!(restored.tokens(&route).await.unwrap().access_token, fresh);
    assert!(restored.tokens(&other).await.is_err());
    restored.forget(&route).await.unwrap();
    assert!(restored.tokens(&route).await.is_err());
}

#[test]
fn projector_accepts_unrecognised_vendor_events_and_keeps_the_terminal_strict() {
    // Shapes seen live on 2026-12-03 plus invented future ones.
    let stream: String = [
        json!({"type":"response.created","safety_buffering":false,"response":{"id":"r"}}),
        json!({"type":"response.metadata","metadata":{"anything":1}}),
        json!({"type":"response.output_item.done","output_index":0,"item":{"type":"reasoning","encrypted_content":"opaque","summary":[]}}),
        json!({"type":"response.output_item.done","output_index":1,"item":{"type":"future_item"}}),
        json!({"type":"response.output_item.done","output_index":2,"item":{"type":"message","content":[{"type":"future_part"},{"type":"output_text","text":"hi"}]}}),
        json!({"type":"response.completed","response":{"usage":{"input_tokens":1,"output_tokens":2,"total_tokens":3}}}),
        json!({"type":"response.metadata","after":"completion"}),
    ]
    .into_iter()
    .map(|v| format!("data: {v}\n\n"))
    .collect();
    let mut projector = ResponsesProjector::default();
    let events: Vec<OutputEvent> = projector
        .project(stream.as_bytes())
        .unwrap()
        .iter()
        .map(|event| {
            let ProjectedFetch::Event(bytes) = event else {
                panic!("terminal before the end of the stream")
            };
            hellas_rpc::fetch::decode_fetch_event_payload(bytes).unwrap()
        })
        .collect();
    // The message text arrives once, and an item it does not decompose is
    // forwarded to the recipient rather than dropped.
    let texts: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            OutputEvent::TextDelta {
                channel: TextChannel::Output,
                delta,
                ..
            } => Some(delta.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["hi"]);
    assert!(events.iter().any(|event| matches!(
        event,
        OutputEvent::ProviderItem(hellas_rpc::output::ProviderItem::Done(item))
            if item["type"] == "future_item"
    )));
    let finished = projector.finish().unwrap();
    let [ProjectedFetch::Terminal(terminal)] = finished.as_slice() else {
        panic!("expected one terminal")
    };
    assert!(matches!(
        hellas_rpc::fetch::decode_fetch_terminal_payload(&terminal[..]).unwrap(),
        hellas_rpc::fetch::FetchTerminalPayload::Finished { stop_reason: StopReason::EndOfText, usage: Some(usage), .. }
            if usage.output_tokens == Some(2)
    ));
    // The terminal state stays strict: no completion, or a failure, still fails.
    let mut unfinished = ResponsesProjector::default();
    unfinished
        .project(b"data: {\"type\":\"response.metadata\"}\n\n")
        .unwrap();
    assert!(unfinished.finish().is_err());
    let mut failed = ResponsesProjector::default();
    assert!(
        failed
            .project(b"data: {\"type\":\"response.failed\"}\n\n")
            .is_err()
    );
}
