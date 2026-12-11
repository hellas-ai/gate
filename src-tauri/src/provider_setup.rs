use crate::{
    control::{LocalNode, Session},
    dto::*,
};
use anyhow::{Context, ensure};
use hellas_authority::model::grant::resource::HttpResource;
use hellas_rpc::protocol::invocation::responses::{
    FeeBearingTools, ResponsesSettings, UnrestrictedSettings, max_output_cap,
};
use hellas_rpc::{HttpTls, HttpTrustRoots};
use hellas_sdk::daemon_config::{
    Backend, BackendKind, Credential, Document, Listener, Resource,
    ResourceKind as DaemonResourceKind, Upstream,
};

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
            let (hosts, plain_http_hosts, keys) = match upstream {
                Upstream::Http {
                    allowed_hosts,
                    plain_http_hosts,
                    credentials,
                    ..
                } => (
                    allowed_hosts.clone(),
                    plain_http_hosts.clone(),
                    credentials
                        .iter()
                        .map(|key| DesiredKey {
                            origins: key.allowed_origins.clone(),
                            paths: key.allowed_paths.clone(),
                            methods: key.allowed_methods.clone(),
                            header: key.header_name.clone(),
                            secret: None,
                        })
                        .collect(),
                ),
                Upstream::OpenaiResponses { .. } => (vec!["api.openai.com".into()], vec![], vec![]),
                Upstream::ExternalResponses { .. } => {
                    (vec![crate::codex::HOST.into()], vec![], vec![])
                }
            };
            Some(UpstreamView {
                responses: !matches!(upstream, Upstream::Http { .. }),
                service: service.clone(),
                method: method.clone(),
                hosts,
                plain_http_hosts,
                keys,
            })
        })
        .collect();
    let resources = document
        .resources
        .iter()
        .map(|resource| input(document, resource))
        .collect::<anyhow::Result<_>>()?;
    Ok(ProviderView {
        revision,
        default_response_limits: Default::default(),
        default_max_output_tokens: max_output_cap(
            hellas_sdk::daemon_config::ResponsesLimits::default()
                .max_output_events
                .get(),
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
        DaemonResourceKind::Responses { .. } => true,
        DaemonResourceKind::Http { http } => {
            http.accounting != hellas_authority::model::http_usage::AccountingProfile::None
        }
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
        DaemonResourceKind::Responses { responses, limits } => ResourceKind::OpenAi {
            model: responses.model.clone(),
            max_output_tokens: responses.max_output_tokens,
            limits: *limits,
            allow_fee_bearing_tools: matches!(
                responses.settings,
                ResponsesSettings::Unrestricted(UnrestrictedSettings {
                    fee_bearing_tools: FeeBearingTools::Allowed
                })
            ),
        },
        DaemonResourceKind::Http { http } => ResourceKind::Http {
            origin: http.origin.clone(),
            paths: http.paths.clone(),
            methods: http.methods.clone(),
            account_backed: http.account_backed,
            max_response_bytes: http.max_response_bytes,
            tls_roots: match http.tls.as_ref().map(|tls| &tls.roots) {
                None | Some(HttpTrustRoots::WebPki) => vec![],
                Some(HttpTrustRoots::Certificates { der_base64 }) => der_base64.clone(),
            },
        },
    };
    Ok(ResourceInput {
        name: resource.name.clone(),
        service: service.clone(),
        method: method.clone(),
        resource: kind,
    })
}
pub fn change(document: &mut Document, change: ProviderChange) -> anyhow::Result<()> {
    match change {
        ProviderChange::Codex { service, method } => {
            put(
                document,
                service,
                method,
                Upstream::ExternalResponses {
                    contract: crate::codex::contract()?,
                },
            )?;
        }
        ProviderChange::OpenAi {
            service,
            method,
            secret,
        } => {
            put(
                document,
                service,
                method,
                Upstream::OpenaiResponses { secret },
            )?;
        }
        ProviderChange::Endpoint {
            service,
            method,
            hosts,
            plain_http_hosts,
            allow_private_addresses,
            keys,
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
                    credentials: keys
                        .into_iter()
                        .map(|key| Credential {
                            trust_roots: HttpTrustRoots::WebPki,
                            allowed_origins: key.origins,
                            allowed_paths: key.paths,
                            allowed_methods: key.methods,
                            header_name: key.header,
                            secret: key.secret,
                        })
                        .collect(),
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
    let mut names = std::collections::BTreeSet::new();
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
                let most = max_output_cap(limits.max_output_events.get());
                ensure!(
                    max_output_tokens <= most,
                    "resource {}: maximum output tokens ({max_output_tokens}) must not exceed {most}, 31/32 of the maximum streamed events ({}), which leaves room for tool calls and the end of the answer",
                    input.name,
                    limits.max_output_events
                );
                DaemonResourceKind::Responses {
                    responses: hellas_rpc::protocol::invocation::responses::ResponsesResource {
                        model,
                        max_output_tokens,
                        // Any request settings; built-in tools that bill more than
                        // tokens only when the owner allows them.
                        settings: ResponsesSettings::Unrestricted(UnrestrictedSettings {
                            fee_bearing_tools: if allow_fee_bearing_tools {
                                FeeBearingTools::Allowed
                            } else {
                                FeeBearingTools::Refused
                            },
                        }),
                    },
                    limits,
                }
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
                            matches!(upstream, Upstream::Http { plain_http_hosts, .. }
                                if plain_http_hosts.iter().any(|h| h == host)),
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
                DaemonResourceKind::Http {
                    http: HttpResource {
                        origin,
                        paths,
                        queries: Default::default(),
                        methods,
                        account_backed,
                        max_response_bytes,
                        tls,
                        accounting: hellas_authority::model::http_usage::AccountingProfile::None,
                        max_output_tokens: 0,
                        model_policy: None,
                    },
                }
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
        (
            DaemonResourceKind::Responses { responses, limits },
            DaemonResourceKind::Responses {
                responses: edited,
                limits: edited_limits,
            },
        ) => {
            responses.model = edited.model;
            responses.max_output_tokens = edited.max_output_tokens;
            // Restricted settings set elsewhere stay; the form edits only the
            // fee-bearing tools choice of an unrestricted resource.
            if matches!(responses.settings, ResponsesSettings::Unrestricted(_)) {
                responses.settings = edited.settings;
            }
            *limits = edited_limits;
        }
        (DaemonResourceKind::Http { http }, DaemonResourceKind::Http { http: edited }) => {
            http.origin = edited.origin;
            http.paths = edited.paths;
            http.methods = edited.methods;
            http.account_backed = edited.account_backed;
            http.max_response_bytes = edited.max_response_bytes;
            // Pins set elsewhere survive while the origin stays HTTPS.
            http.tls = match (http.tls.take(), edited.tls) {
                (Some(mut tls), Some(edited)) => {
                    tls.roots = edited.roots;
                    Some(tls)
                }
                (_, edited) => edited,
            };
        }
        (current, edited) => *current = edited,
    }
}
pub async fn configure(
    session: &Session,
    expected: u64,
    edit: ProviderChange,
) -> anyhow::Result<ProviderView> {
    let view = session
        .edit(Some(expected), |document| change(document, edit))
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

    #[test]
    fn a_responses_resource_enforces_model_cap_and_fee_tool_opt_in() {
        let mut document = Document::default();
        change(
            &mut document,
            ProviderChange::Codex {
                service: "codex".into(),
                method: "responses".into(),
            },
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
        resources(&mut document, vec![resource.clone()]).unwrap();
        let DaemonResourceKind::Responses { responses, .. } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(
            responses.settings,
            ResponsesSettings::Unrestricted(Default::default())
        );
        let image = br#"{"model":"m","max_output_tokens":64,"input":"hi","tools":[{"type":"image_generation"}]}"#;
        let search =
            br#"{"model":"m","max_output_tokens":64,"input":"hi","tools":[{"type":"web_search"}]}"#;
        assert!(responses.matches(image).is_err());
        assert!(responses.matches(search).is_err());
        // The owner's checkbox allows fee-bearing tools, and an edit can take it back.
        let mut allowed = resource.clone();
        let ResourceKind::OpenAi {
            allow_fee_bearing_tools,
            ..
        } = &mut allowed.resource
        else {
            unreachable!()
        };
        *allow_fee_bearing_tools = true;
        resources(&mut document, vec![allowed.clone()]).unwrap();
        let DaemonResourceKind::Responses { responses, .. } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(responses.matches(image).unwrap(), 64);
        assert_eq!(responses.matches(search).unwrap(), 64);
        assert_eq!(view_document(&document, 0).unwrap().resources, [allowed]);
        resources(&mut document, vec![resource]).unwrap();
        let DaemonResourceKind::Responses { responses, .. } = &document.resources[0].kind else {
            unreachable!()
        };
        assert!(responses.matches(image).is_err());
        assert!(responses.matches(search).is_err());
        // A local shell and reasoning settings are available without the fee opt-in.
        let request = br#"{"model":"m","max_output_tokens":64,"input":"hi","tools":[{"type":"shell","environment":{"type":"local"}}],"reasoning":{"effort":"high"},"include":["reasoning.encrypted_content"]}"#;
        assert_eq!(responses.matches(request).unwrap(), 64);
        assert!(
            responses
                .matches(br#"{"model":"other","max_output_tokens":64,"input":"hi"}"#)
                .is_err()
        );
        assert!(
            responses
                .matches(br#"{"model":"m","max_output_tokens":65,"input":"hi"}"#)
                .is_err()
        );
    }

    #[test]
    fn editing_a_resource_keeps_https_terms_the_form_does_not_show() {
        use hellas_authority::model::grant::resource::{AccountingProfile, PathModelPolicy};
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
        http.queries
            .insert("/chat".into(), vec!["region=eu".into()]);
        http.tls.as_mut().unwrap().spki_sha256 = vec![hex::encode([5; 32])];
        http.accounting = AccountingProfile::OpenaiChat;
        http.max_output_tokens = 128;
        http.model_policy = Some(vec![PathModelPolicy {
            path: "/chat".into(),
            models: vec!["chosen".into()],
        }]);
        http.validate().unwrap();
        let mut expected = http.clone();
        expected.max_response_bytes = 2048;
        let ResourceKind::Http {
            max_response_bytes, ..
        } = &mut resource.resource
        else {
            unreachable!()
        };
        *max_response_bytes = expected.max_response_bytes;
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
        change(&mut document, endpoint(vec![])).unwrap();
        assert_eq!(
            resources(&mut document, vec![resource.clone()])
                .unwrap_err()
                .to_string(),
            "resource box: plain HTTP to 192.168.1.20 needs the endpoint to allow plain HTTP for that host"
        );
        assert!(change(&mut document, endpoint(vec!["10.0.0.1".into()])).is_err());
        change(&mut document, endpoint(vec!["192.168.1.20".into()])).unwrap();
        resources(&mut document, vec![resource.clone()]).unwrap();
        let DaemonResourceKind::Http { http } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(http.tls, None);
        let backend = &document.backends[&document.resources[0].backend];
        let policy = document.resources[0].fetch_policy(backend).unwrap();
        assert_eq!(
            policy.http.as_ref().unwrap().origin,
            "http://192.168.1.20:8080"
        );
        let view = view_document(&document, 0).unwrap();
        assert_eq!(view.upstreams[0].plain_http_hosts, ["192.168.1.20"]);
        assert_eq!(view.resources, [resource]);
    }
}
