use crate::{
    control::{LocalNode, Session},
    dto::*,
    vault::Vault,
};
use anyhow::{Context, ensure};
use hellas_fetch::{
    HttpResource, HttpTls, HttpTrustRoots,
    dialect::Dialect,
    http::{MAX_HTTP_REQUEST_BODY_BYTES, MAX_HTTP_RESPONSE_BYTES, PUBLIC_RESPONSE_HEADERS},
    profile::Profile,
    resource::{ModelPolicy, Operation},
};
use hellas_providers::HttpSecretConfig;
use hellas_sdk::daemon_config::{
    Backend, BackendKind, Credential, Document, Listener, Resource,
    ResourceKind as DaemonResourceKind, Upstream,
};
use std::collections::BTreeSet;

const OPENAI_HOST: &str = "api.openai.com";
const OPENAI_ORIGIN: &str = "https://api.openai.com";
const OPENAI_RESPONSES_PATH: &str = "/v1/responses";

pub fn route_id(service: &str, method: &str) -> String {
    format!("{service}/{method}")
}
pub async fn view(local: &LocalNode) -> anyhow::Result<ProviderView> {
    let snapshot = local.session(false).await?.view().await?;
    view_document(&snapshot.document, snapshot.revision.0)
}
pub fn view_document(document: &Document, revision: u64) -> anyhow::Result<ProviderView> {
    let upstreams = document
        .backends
        .values()
        .filter_map(|backend| {
            let BackendKind::Fetch {
                service,
                method,
                upstream,
            } = &backend.kind
            else {
                return None;
            };
            let Upstream::Http {
                allowed_hosts,
                plain_http_hosts,
                credentials,
                ..
            } = upstream;
            let keys = credentials
                .iter()
                .map(|key| DesiredKey {
                    origins: vec![key.origin.clone()],
                    paths: vec![],
                    methods: vec![],
                    header: key.header_name.clone(),
                    secret: None,
                })
                .collect();
            Some(UpstreamView {
                service: service.clone(),
                method: method.clone(),
                hosts: allowed_hosts.clone(),
                plain_http_hosts: plain_http_hosts.clone(),
                keys,
            })
        })
        .collect();
    let resources = document
        .resources
        .iter()
        .map(|resource| input(document, resource))
        .collect::<anyhow::Result<_>>()?;
    let default_response_limits = ResponsesLimits::default();
    Ok(ProviderView {
        revision,
        default_response_limits,
        default_max_output_tokens: ResponsesLimits::max_output_cap(
            default_response_limits.max_output_events.get(),
        ),
        upstreams,
        resources,
        metered_resources: document
            .resources
            .iter()
            .filter(|resource| meters_input(&resource.kind))
            .map(|resource| resource.name.clone())
            .collect(),
    })
}
pub(crate) fn meters_input(kind: &DaemonResourceKind) -> bool {
    match kind {
        DaemonResourceKind::Http { http } => http.metered(),
        DaemonResourceKind::Model { .. } => false,
    }
}
fn input(document: &Document, resource: &Resource) -> anyhow::Result<ResourceInput> {
    let BackendKind::Fetch {
        service, method, ..
    } = &document
        .backends
        .get(&resource.backend)
        .context("resource backend is missing")?
        .kind
    else {
        anyhow::bail!("resource backend is not Fetch")
    };
    let kind = match &resource.kind {
        DaemonResourceKind::Model { .. } => anyhow::bail!("Gate edits Fetch resources"),
        DaemonResourceKind::Http { http } => match http.operations.as_slice() {
            [op] if matches!(op.profile, Some(Profile::OpenaiResponsesV1 { .. }))
                && matches!(op.models.as_ref(), Some(ModelPolicy::Only(models)) if models.len() == 1) =>
            {
                let Some(Profile::OpenaiResponsesV1 { max_output_tokens }) = op.profile else {
                    unreachable!()
                };
                let Some(ModelPolicy::Only(models)) = &op.models else {
                    unreachable!()
                };
                let max_request_body_bytes = std::num::NonZeroU32::new(op.max_request_body_bytes)
                    .unwrap_or(ResponsesLimits::default().max_request_body_bytes);
                let max_output_tokens = u32::try_from(max_output_tokens)
                    .context("Responses max_output_tokens exceeds u32")?;
                let default_events = ResponsesLimits::default().max_output_events;
                ResourceKind::OpenAi {
                    model: models[0].clone(),
                    max_output_tokens,
                    limits: ResponsesLimits {
                        max_request_body_bytes,
                        max_output_events: default_events,
                    },
                    allow_fee_bearing_tools: false,
                }
            }
            ops => {
                let mut paths = Vec::new();
                let mut methods = Vec::new();
                let mut max_response_bytes = 0u32;
                for op in ops {
                    if !paths.contains(&op.path) {
                        paths.push(op.path.clone());
                    }
                    if !methods.contains(&op.method) {
                        methods.push(op.method.clone());
                    }
                    max_response_bytes = max_response_bytes.max(op.max_response_bytes);
                }
                ResourceKind::Http {
                    origin: http.origin.clone(),
                    paths,
                    methods,
                    account_backed: http.account_backed(),
                    max_response_bytes,
                    tls_roots: match http.tls.as_ref().map(|tls| &tls.roots) {
                        None | Some(HttpTrustRoots::WebPki) => vec![],
                        Some(HttpTrustRoots::Certificates { der_base64 }) => der_base64.clone(),
                    },
                }
            }
        },
    };
    Ok(ResourceInput {
        name: resource.name.clone(),
        service: service.clone(),
        method: method.clone(),
        resource: kind,
    })
}

/// Centralized upstream credential builder (no `secret_file` references).
/// Kept in one place so a future `hellas upstreams login` migration replaces only this function.
fn build_upstream_credentials(
    change: &ProviderChange,
    vault: Option<&Vault>,
) -> anyhow::Result<Vec<Credential>> {
    match change {
        ProviderChange::Codex { service, method } => {
            if let Some(vault) = vault {
                Ok(crate::codex::credentials(vault, service, method))
            } else {
                Ok(vec![
                    Credential {
                        trust_roots: HttpTrustRoots::WebPki,
                        origin: crate::codex::ORIGIN.into(),
                        header_name: "authorization".into(),
                        source: HttpSecretConfig {
                            prefix: "Bearer ".into(),
                            ..Default::default()
                        },
                    },
                    Credential {
                        trust_roots: HttpTrustRoots::WebPki,
                        origin: crate::codex::ORIGIN.into(),
                        header_name: "chatgpt-account-id".into(),
                        source: HttpSecretConfig::default(),
                    },
                ])
            }
        }
        ProviderChange::OpenAi { secret, .. } => Ok(vec![Credential {
            trust_roots: HttpTrustRoots::WebPki,
            origin: OPENAI_ORIGIN.into(),
            header_name: "authorization".into(),
            source: HttpSecretConfig {
                secret: secret.clone(),
                prefix: "Bearer ".into(),
                ..Default::default()
            },
        }]),
        ProviderChange::Endpoint { keys, .. } => {
            let mut credentials = Vec::new();
            for key in keys {
                ensure!(
                    !key.origins.is_empty(),
                    "credential header {} needs at least one origin",
                    key.header
                );
                for origin in &key.origins {
                    credentials.push(Credential {
                        trust_roots: HttpTrustRoots::WebPki,
                        origin: origin.clone(),
                        header_name: key.header.to_ascii_lowercase(),
                        source: HttpSecretConfig {
                            secret: key.secret.clone(),
                            ..Default::default()
                        },
                    });
                }
            }
            Ok(credentials)
        }
        ProviderChange::RemoveEndpoint { .. } => Ok(vec![]),
    }
}

pub fn change(
    document: &mut Document,
    change: ProviderChange,
    vault: Option<&Vault>,
) -> anyhow::Result<()> {
    let credentials = build_upstream_credentials(&change, vault)?;
    match change {
        ProviderChange::Codex { service, method } => {
            put(
                document,
                service,
                method,
                Upstream::Http {
                    allowed_hosts: vec![crate::codex::HOST.into()],
                    plain_http_hosts: vec![],
                    allow_private_addresses: false,
                    credentials,
                    silence_timeout_seconds: None,
                    resource: None,
                },
            )?;
        }
        ProviderChange::OpenAi {
            service, method, ..
        } => {
            put(
                document,
                service,
                method,
                Upstream::Http {
                    allowed_hosts: vec![OPENAI_HOST.into()],
                    plain_http_hosts: vec![],
                    allow_private_addresses: false,
                    credentials,
                    silence_timeout_seconds: None,
                    resource: None,
                },
            )?;
        }
        ProviderChange::Endpoint {
            service,
            method,
            hosts,
            plain_http_hosts,
            allow_private_addresses,
            ..
        } => {
            // Plain HTTP is the owner's choice per host, and only for a host
            // the endpoint already reaches.
            ensure!(
                plain_http_hosts.iter().all(|host| hosts.contains(host)),
                "a plain HTTP host must also be one of the endpoint's exact hosts"
            );
            put(
                document,
                service,
                method,
                Upstream::Http {
                    allowed_hosts: hosts,
                    plain_http_hosts,
                    allow_private_addresses,
                    credentials,
                    silence_timeout_seconds: None,
                    resource: None,
                },
            )?;
        }
        ProviderChange::RemoveEndpoint { service, method } => {
            document
                .remove_backend(&route_id(&service, &method))
                .map_err(anyhow::Error::from_boxed)?;
        }
    }
    Ok(())
}
fn put(
    document: &mut Document,
    service: String,
    method: String,
    upstream: Upstream,
) -> anyhow::Result<()> {
    hellas_rpc::protocol::invocation::fetch::FetchRoutePolicy::sealed_route(&service, &method)?;
    let name = route_id(&service, &method);
    // The account's jobs at once bound every share of it, so it runs at
    // least as many as the largest share Gate offers; a larger value set
    // elsewhere stays.
    let least = std::num::NonZeroUsize::from(
        std::num::NonZeroU16::new(crate::contacts::MAX_SHARE_IN_FLIGHT)
            .context("share concurrency bound")?,
    );
    let max_in_flight = document
        .backends
        .get(&name)
        .map_or(least, |b| b.max_in_flight.max(least));
    document.backends.insert(
        name,
        Backend {
            max_in_flight,
            kind: BackendKind::Fetch {
                service,
                method,
                upstream,
            },
        },
    );
    Ok(())
}
pub fn sync_listener(document: &mut Document) {
    if let Some(Listener::Iroh { backends, .. }) = document.listeners.get_mut("work") {
        *backends = document
            .backends
            .iter()
            .filter(|(_, b)| {
                matches!(
                    b.kind,
                    BackendKind::Fetch { .. } | BackendKind::Local { .. }
                )
            })
            .map(|(id, _)| id.clone())
            .collect();
    }
}
pub fn resources(document: &mut Document, inputs: Vec<ResourceInput>) -> anyhow::Result<()> {
    let mut names = BTreeSet::new();
    let mut resources = vec![];
    for input in inputs {
        ensure!(names.insert(input.name.clone()), "duplicate resource name");
        let backend = route_id(&input.service, &input.method);
        let upstream = match &document
            .backends
            .get(&backend)
            .context("resource backend is missing")?
            .kind
        {
            BackendKind::Fetch { upstream, .. } => upstream,
            _ => anyhow::bail!("resource backend is not Fetch"),
        };
        let Upstream::Http {
            allowed_hosts,
            plain_http_hosts,
            credentials,
            ..
        } = upstream;
        let kind = match input.resource {
            ResourceKind::OpenAi {
                model,
                max_output_tokens,
                limits,
                allow_fee_bearing_tools,
            } => {
                // Each output token can stream as one event, and tool calls and
                // the end of the answer need events too, so Hellas refuses a cap
                // above 31/32 of the event limit; say so before it does.
                let most = ResponsesLimits::max_output_cap(limits.max_output_events.get());
                ensure!(
                    max_output_tokens <= most,
                    "resource {}: maximum output tokens ({max_output_tokens}) must not exceed {most}, 31/32 of the maximum streamed events ({}), which leaves room for tool calls and the end of the answer",
                    input.name,
                    limits.max_output_events
                );
                ensure!(
                    !allow_fee_bearing_tools,
                    "resource {}: signed HTTP generation profiles always refuse fee-bearing built-in tools",
                    input.name
                );
                ensure!(
                    limits.max_request_body_bytes.get() as usize <= MAX_HTTP_REQUEST_BODY_BYTES,
                    "resource {}: maximum request body bytes exceeds HTTP Fetch limit ({MAX_HTTP_REQUEST_BODY_BYTES})",
                    input.name
                );
                let is_codex = allowed_hosts.iter().any(|h| h == crate::codex::HOST);
                let (origin, path) = if is_codex {
                    (
                        crate::codex::ORIGIN.to_owned(),
                        crate::codex::PATH.to_owned(),
                    )
                } else {
                    let host = allowed_hosts
                        .first()
                        .map(String::as_str)
                        .unwrap_or(OPENAI_HOST);
                    (format!("https://{host}"), OPENAI_RESPONSES_PATH.to_owned())
                };
                let replace: Vec<String> = credentials
                    .iter()
                    .filter(|c| c.origin == origin)
                    .map(|c| c.header_name.clone())
                    .collect();
                let profile = Profile::OpenaiResponsesV1 {
                    max_output_tokens: u64::from(max_output_tokens),
                };
                let operation = Operation {
                    method: "POST".into(),
                    path,
                    queries: vec![],
                    max_request_body_bytes: limits.max_request_body_bytes.get(),
                    max_response_bytes: MAX_HTTP_RESPONSE_BYTES,
                    headers: profile.default_headers(),
                    response_headers: PUBLIC_RESPONSE_HEADERS
                        .iter()
                        .map(|h| (*h).into())
                        .collect(),
                    replace,
                    formats: BTreeSet::from([Dialect::OpenaiResponses]),
                    quirks: BTreeSet::new(),
                    models: Some(ModelPolicy::Only(vec![model])),
                    profile: Some(profile),
                };
                let http = HttpResource {
                    origin,
                    tls: Some(HttpTls {
                        roots: HttpTrustRoots::WebPki,
                        spki_sha256: vec![],
                    }),
                    operations: vec![operation],
                };
                http.validate()?;
                DaemonResourceKind::Http { http }
            }
            ResourceKind::Http {
                origin,
                paths,
                methods,
                account_backed,
                max_response_bytes,
                tls_roots,
            } => {
                let url =
                    reqwest::Url::parse(&origin).context("enter an http:// or https:// origin")?;
                let tls = match url.scheme() {
                    "https" => Some(HttpTls {
                        roots: if tls_roots.is_empty() {
                            HttpTrustRoots::WebPki
                        } else {
                            HttpTrustRoots::Certificates {
                                der_base64: tls_roots,
                            }
                        },
                        spki_sha256: vec![],
                    }),
                    "http" => {
                        let host = url.host_str().unwrap_or_default();
                        ensure!(
                            plain_http_hosts.iter().any(|h| h == host),
                            "resource {}: plain HTTP to {host} needs the endpoint to allow plain HTTP for that host",
                            input.name
                        );
                        ensure!(
                            tls_roots.is_empty(),
                            "resource {}: trust roots apply only to an https:// origin",
                            input.name
                        );
                        None
                    }
                    _ => anyhow::bail!(
                        "resource {}: enter an http:// or https:// origin",
                        input.name
                    ),
                };
                let replace: Vec<String> = if account_backed {
                    let headers: Vec<String> = credentials
                        .iter()
                        .filter(|c| c.origin == origin)
                        .map(|c| c.header_name.clone())
                        .collect();
                    ensure!(
                        !headers.is_empty(),
                        "resource {}: account-backed HTTP resource needs a backend credential for {origin}",
                        input.name
                    );
                    headers
                } else {
                    vec![]
                };
                let mut operations = Vec::new();
                for method in &methods {
                    for path in &paths {
                        let body_cap = if matches!(method.as_str(), "GET" | "HEAD") {
                            0
                        } else {
                            MAX_HTTP_REQUEST_BODY_BYTES as u32
                        };
                        let mut op =
                            Operation::plain(method, path, body_cap, &["content-type", "accept"]);
                        op.max_response_bytes = max_response_bytes;
                        op.replace = replace.clone();
                        operations.push(op);
                    }
                }
                let http = HttpResource {
                    origin,
                    tls,
                    operations,
                };
                http.validate()?;
                DaemonResourceKind::Http { http }
            }
        };
        let mut resource = document
            .resources
            .iter()
            .find(|r| r.name == input.name)
            .cloned()
            .unwrap_or_else(|| Resource::new(input.name, backend.clone(), kind.clone()));
        ensure!(
            resource.backend == backend,
            "a resource cannot move to another account"
        );
        edit(&mut resource.kind, kind);
        resources.push(resource);
    }
    document.resources = resources;
    Ok(())
}
/// Change only the fields Gate's form shows, so terms set elsewhere survive an edit.
fn edit(current: &mut DaemonResourceKind, edited: DaemonResourceKind) {
    match (current, edited) {
        (DaemonResourceKind::Http { http }, DaemonResourceKind::Http { http: mut edited }) => {
            // Pins set elsewhere survive while the origin stays HTTPS.
            edited.tls = match (http.tls.take(), edited.tls) {
                (Some(mut tls), Some(next)) => {
                    tls.roots = next.roots;
                    Some(tls)
                }
                (_, next) => next,
            };
            // Preserve advanced per-operation terms (queries, profiles, quirks, models)
            // when the form edits a plain HTTP operation's response cap or credentials.
            for next_op in &mut edited.operations {
                if next_op.profile.is_none()
                    && let Some(prev) = http
                        .operations
                        .iter()
                        .find(|op| op.method == next_op.method && op.path == next_op.path)
                {
                    let max_response_bytes = next_op.max_response_bytes;
                    let replace = next_op.replace.clone();
                    *next_op = prev.clone();
                    next_op.max_response_bytes = max_response_bytes;
                    next_op.replace = replace;
                }
            }
            *http = edited;
        }
        (current, edited) => *current = edited,
    }
}
pub async fn configure(
    session: &Session,
    expected: u64,
    edit: ProviderChange,
    vault: Option<&Vault>,
) -> anyhow::Result<ProviderView> {
    let view = session
        .edit(Some(expected), |document| change(document, edit, vault))
        .await?;
    view_document(&view.document, view.revision.0)
}
pub async fn configure_resource(
    session: &Session,
    expected: u64,
    resource: ResourceInput,
) -> anyhow::Result<ProviderView> {
    let view = session
        .edit(Some(expected), |document| {
            let mut all = view_document(document, expected)?.resources;
            all.retain(|r| r.name != resource.name);
            all.push(resource);
            resources(document, all)
        })
        .await?;
    view_document(&view.document, view.revision.0)
}
pub fn enabled(document: &mut Document, enabled: bool) {
    if enabled {
        document
            .listeners
            .entry("work".into())
            .or_insert(Listener::Iroh {
                port: 0,
                chain: None,
                backends: vec![],
            });
    } else {
        document.listeners.remove("work");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use hellas_fetch::http::HttpFetchRequest;

    fn responses_request(body: &[u8]) -> HttpFetchRequest {
        HttpFetchRequest {
            url: format!("{}{}", crate::codex::ORIGIN, crate::codex::PATH),
            method: "POST".into(),
            headers: vec![
                ("content-type".into(), "application/json".into()),
                ("accept-encoding".into(), "identity".into()),
            ],
            body_base64: STANDARD.encode(body),
            tls: Some(HttpTls {
                roots: HttpTrustRoots::WebPki,
                spki_sha256: vec![],
            }),
            max_response_bytes: MAX_HTTP_RESPONSE_BYTES,
        }
    }

    #[test]
    fn a_responses_resource_enforces_model_cap_and_refuses_fee_tools() {
        let mut document = Document::default();
        change(
            &mut document,
            ProviderChange::Codex {
                service: "codex".into(),
                method: "responses".into(),
            },
            None,
        )
        .unwrap();
        let resource = ResourceInput {
            name: "chat".into(),
            service: "codex".into(),
            method: "responses".into(),
            resource: ResourceKind::OpenAi {
                model: "m".into(),
                max_output_tokens: 64,
                limits: Default::default(),
                allow_fee_bearing_tools: false,
            },
        };
        let mut too_long = resource.clone();
        let ResourceKind::OpenAi {
            max_output_tokens, ..
        } = &mut too_long.resource
        else {
            unreachable!()
        };
        *max_output_tokens = 31_745;
        assert_eq!(
            resources(&mut document, vec![too_long])
                .unwrap_err()
                .to_string(),
            "resource chat: maximum output tokens (31745) must not exceed 31744, 31/32 of the maximum streamed events (32768), which leaves room for tool calls and the end of the answer"
        );
        let mut fee_tools = resource.clone();
        let ResourceKind::OpenAi {
            allow_fee_bearing_tools,
            ..
        } = &mut fee_tools.resource
        else {
            unreachable!()
        };
        *allow_fee_bearing_tools = true;
        assert!(resources(&mut document, vec![fee_tools]).is_err());

        resources(&mut document, vec![resource.clone()]).unwrap();
        let DaemonResourceKind::Http { http } = &document.resources[0].kind else {
            unreachable!()
        };
        assert!(http.metered());
        let image = br#"{"model":"m","max_output_tokens":64,"store":false,"input":"hi","tools":[{"type":"image_generation"}]}"#;
        let search =
            br#"{"model":"m","max_output_tokens":64,"store":false,"input":"hi","tools":[{"type":"web_search"}]}"#;
        assert!(http.select(&responses_request(image)).is_err());
        assert!(http.select(&responses_request(search)).is_err());
        let request = br#"{"model":"m","max_output_tokens":64,"store":false,"input":"hi","tools":[{"type":"shell","environment":{"type":"local"}}],"reasoning":{"effort":"high"},"include":["reasoning.encrypted_content"]}"#;
        assert_eq!(
            http.select(&responses_request(request)).unwrap().output_cap,
            64
        );
        assert!(
            http.select(&responses_request(
                br#"{"model":"other","max_output_tokens":64,"store":false,"input":"hi"}"#
            ))
            .is_err()
        );
        assert!(
            http.select(&responses_request(
                br#"{"model":"m","max_output_tokens":65,"store":false,"input":"hi"}"#
            ))
            .is_err()
        );
        assert_eq!(view_document(&document, 0).unwrap().resources, [resource]);
    }

    #[test]
    fn editing_a_resource_keeps_https_terms_the_form_does_not_show() {
        let mut document = Document::default();
        change(
            &mut document,
            ProviderChange::Endpoint {
                service: "proxy".into(),
                method: "fetch".into(),
                hosts: vec!["example.org".into()],
                plain_http_hosts: vec![],
                allow_private_addresses: false,
                keys: vec![],
            },
            None,
        )
        .unwrap();
        let mut resource = ResourceInput {
            name: "chat".into(),
            service: "proxy".into(),
            method: "fetch".into(),
            resource: ResourceKind::Http {
                origin: "https://example.org".into(),
                paths: vec!["/chat".into()],
                methods: vec!["POST".into()],
                account_backed: false,
                max_response_bytes: 4096,
                tls_roots: vec![],
            },
        };
        resources(&mut document, vec![resource.clone()]).unwrap();
        assert!(
            view_document(&document, 0)
                .unwrap()
                .metered_resources
                .is_empty()
        );
        let DaemonResourceKind::Http { http } = &mut document.resources[0].kind else {
            unreachable!()
        };
        let profile = Profile::OpenaiChatV1 {
            max_output_tokens: 128,
        };
        http.tls.as_mut().unwrap().spki_sha256 = vec![hex::encode([5; 32])];
        http.operations[0].queries = vec!["region=eu".into()];
        http.operations[0].headers = profile.default_headers();
        http.operations[0].formats.insert(Dialect::OpenaiChat);
        http.operations[0].profile = Some(profile);
        http.operations[0].models = Some(ModelPolicy::Only(vec!["chosen".into()]));
        http.validate().unwrap();
        let mut expected = http.clone();
        expected.operations[0].max_response_bytes = 2048;
        let ResourceKind::Http {
            max_response_bytes, ..
        } = &mut resource.resource
        else {
            unreachable!()
        };
        *max_response_bytes = expected.operations[0].max_response_bytes;
        resources(&mut document, vec![resource]).unwrap();
        let DaemonResourceKind::Http { http } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(*http, expected);
        assert_eq!(
            view_document(&document, 0).unwrap().metered_resources,
            ["chat"]
        );
    }

    #[test]
    fn a_plain_http_resource_needs_its_host_allowed_plain_http() {
        let endpoint = |plain_http_hosts: Vec<String>| ProviderChange::Endpoint {
            service: "lan".into(),
            method: "fetch".into(),
            hosts: vec!["192.168.1.20".into()],
            plain_http_hosts,
            allow_private_addresses: true,
            keys: vec![],
        };
        let resource = ResourceInput {
            name: "box".into(),
            service: "lan".into(),
            method: "fetch".into(),
            resource: ResourceKind::Http {
                origin: "http://192.168.1.20:8080".into(),
                paths: vec!["/v1/chat/completions".into()],
                methods: vec!["POST".into()],
                account_backed: false,
                max_response_bytes: 4096,
                tls_roots: vec![],
            },
        };
        let mut document = Document::default();
        change(&mut document, endpoint(vec![]), None).unwrap();
        assert_eq!(
            resources(&mut document, vec![resource.clone()])
                .unwrap_err()
                .to_string(),
            "resource box: plain HTTP to 192.168.1.20 needs the endpoint to allow plain HTTP for that host"
        );
        assert!(change(&mut document, endpoint(vec!["10.0.0.1".into()]), None).is_err());
        change(&mut document, endpoint(vec!["192.168.1.20".into()]), None).unwrap();
        resources(&mut document, vec![resource.clone()]).unwrap();
        let DaemonResourceKind::Http { http } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(http.tls, None);
        let backend = &document.backends[&document.resources[0].backend];
        let policy = document.resources[0].fetch_policy(backend).unwrap();
        assert_eq!(policy.http().unwrap().origin, "http://192.168.1.20:8080");
        let view = view_document(&document, 0).unwrap();
        assert_eq!(view.upstreams[0].plain_http_hosts, ["192.168.1.20"]);
        assert_eq!(view.resources, [resource]);
    }
}
