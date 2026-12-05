//! A ChatGPT subscription served as a Responses upstream through Hellas's
//! host-supplied upstream seam. Hellas checks every signed limit on the request
//! and the output transcript; this module supplies the credential, the endpoint
//! and the request and stream shapes that endpoint uses.
mod login;
#[cfg(test)]
mod tests;

pub(crate) use login::Login;

use anyhow::{Context, ensure};
use hellas_adaptors::openai::responses::fetch::{
    OpenAiResponsesAdaptorFactory, ResponsesProjector,
};
use hellas_executor::{
    FetchAdaptorError, FetchAdaptorFactory, FetchAdaptorSession, FetchCall, FetchProvider,
    FetchProviderError, FetchProviderFuture, PreparedFetchRequest,
};
use hellas_providers::{execute_responses_request, responses_http_client};
use hellas_rpc::{ContentId, FetchContract, FetchEgress, FetchSchema, JsonBytes};
use hellas_sdk::{FetchRoute, FetchRouteEntry};
use reqwest::{
    Url,
    header::{ACCEPT, HeaderMap, HeaderName, HeaderValue},
};
use serde_json::{Value, json};
use std::sync::Arc;

pub(crate) const HOST: &str = "chatgpt.com";
const ENDPOINT: &str = "https://chatgpt.com/backend-api/codex/responses";

pub(crate) fn contract() -> anyhow::Result<FetchContract> {
    contract_for_adaptor("gate-codex-responses-7")
}

fn contract_for_adaptor(adaptor: &str) -> anyhow::Result<FetchContract> {
    Ok(FetchContract::new(
        adaptor,
        FetchSchema::StatelessResponsesV1,
        "gate-codex-driver-2",
        FetchEgress::FixedHttps(ENDPOINT.into()),
    )?)
}

/// Bind a configured route to the account signed in for it.
pub(crate) fn open(
    login: &Arc<Login>,
    route: &FetchRoute,
    configured: &FetchContract,
) -> anyhow::Result<FetchRouteEntry> {
    let preserve_function_call_namespaces = configured == &contract()?;
    if !preserve_function_call_namespaces {
        ensure!(
            configured == &contract_for_adaptor("gate-codex-responses-6")?,
            "unrecognized external Responses contract"
        );
    }
    let environment = configured.manifest_id();
    Ok(FetchRouteEntry::new(
        Arc::new(Driver {
            login: login.clone(),
            route: route.clone(),
            environment,
            endpoint: Url::parse(ENDPOINT)?,
        }),
        Arc::new(Adaptor {
            environment,
            platform: OpenAiResponsesAdaptorFactory::new()?,
            preserve_function_call_namespaces,
        }),
        Default::default(),
    )?)
}

struct Driver {
    login: Arc<Login>,
    route: FetchRoute,
    environment: ContentId,
    endpoint: Url,
}
impl FetchProvider for Driver {
    fn execution_environment(&self) -> ContentId {
        self.environment
    }
    fn run(&self, request: PreparedFetchRequest) -> FetchProviderFuture<'_> {
        Box::pin(async move {
            let tokens = self.login.tokens(&self.route).await.map_err(|_| {
                FetchProviderError::failed("ChatGPT sign-in unavailable; sign in again in Gate")
            })?;
            let mut account = HeaderValue::from_str(&tokens.account_id)
                .map_err(|_| FetchProviderError::failed("invalid ChatGPT account"))?;
            account.set_sensitive(true);
            let headers = HeaderMap::from_iter([
                (HeaderName::from_static("chatgpt-account-id"), account),
                (
                    HeaderName::from_static("originator"),
                    HeaderValue::from_static("codex_cli_rs"),
                ),
                (ACCEPT, HeaderValue::from_static("text/event-stream")),
            ]);
            execute_responses_request(
                &responses_http_client(headers)?,
                self.endpoint.clone(),
                &tokens.access_token,
                request.body.as_bytes().to_vec(),
                &request.idempotency_key(),
                "Codex Responses",
                self.login.clock(),
            )
            .await
        })
    }
}

struct Adaptor {
    environment: ContentId,
    platform: OpenAiResponsesAdaptorFactory,
    preserve_function_call_namespaces: bool,
}
impl FetchAdaptorFactory for Adaptor {
    fn execution_environment(&self) -> ContentId {
        self.environment
    }
    fn create(&self, call: &FetchCall) -> Result<FetchAdaptorSession, FetchAdaptorError> {
        // The Platform lens checks the signed request and forces stream and store.
        let session = self.platform.create(call)?;
        let body = prepare(session.provider_request.body.as_bytes())
            .map_err(|_| FetchAdaptorError::failed("malformed Codex request"))?;
        let projector = if self.preserve_function_call_namespaces {
            ResponsesProjector::with_function_call_namespaces()
        } else {
            ResponsesProjector::default()
        };
        Ok(FetchAdaptorSession {
            request_view: session.request_view,
            provider_request: PreparedFetchRequest::new(call, JsonBytes::new(body)),
            projector: Box::new(projector),
        })
    }
}

/// Reshape a checked Platform request into the body the Codex endpoint takes:
/// typed input items, the fields the Codex CLI always sends, and no Platform
/// stream options. Other fields pass through; the endpoint decides what it takes.
fn prepare(platform: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut body: serde_json::Map<String, Value> = serde_json::from_slice(platform)?;
    body.remove("stream_options");
    let input = body.get_mut("input").context("missing input")?;
    if let Some(text) = input.as_str() {
        *input = json!([{"type": "message", "role": "user", "content": text}]);
    }
    for item in input.as_array_mut().context("invalid input")? {
        if let Some(text) = item["content"].as_str() {
            let kind = if item["role"] == "assistant" {
                "output_text"
            } else {
                "input_text"
            };
            item["content"] = json!([{"type": kind, "text": text}]);
        }
    }
    body.entry("instructions").or_insert(json!(""));
    body.entry("tools").or_insert(json!([]));
    body.entry("tool_choice").or_insert(json!("auto"));
    body.entry("parallel_tool_calls").or_insert(json!(false));
    body.entry("include")
        .or_insert(json!(["reasoning.encrypted_content"]));
    Ok(serde_json::to_vec(&body)?)
}
