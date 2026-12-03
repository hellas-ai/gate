use crate::{
    control::{LocalNode, Session},
    dto::*,
};
use anyhow::{Context, ensure};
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
            let (hosts, keys) = match upstream {
                Upstream::Http {
                    allowed_hosts,
                    credentials,
                    ..
                } => (
                    allowed_hosts.clone(),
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
                Upstream::OpenaiResponses { .. } => (vec!["api.openai.com".into()], vec![]),
                Upstream::ExternalResponses { .. } => (vec![crate::codex::HOST.into()], vec![]),
            };
            Some(UpstreamView {
                service: service.clone(),
                method: method.clone(),
                hosts,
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
        upstreams,
        resources,
    })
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
        },
        DaemonResourceKind::Https { https } => ResourceKind::Https {
            origin: https.origin.clone(),
            paths: https.paths.clone(),
            methods: https.methods.clone(),
            account_backed: https.account_backed,
            max_response_bytes: https.max_response_bytes,
            tls_roots: match &https.tls.roots {
                hellas_rpc::http_fetch::HttpTrustRoots::WebPki => vec![],
                hellas_rpc::http_fetch::HttpTrustRoots::Certificates { der_base64 } => {
                    der_base64.clone()
                }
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
            allow_private_addresses,
            keys,
        } => {
            put(
                document,
                service,
                method,
                Upstream::Http {
                    allowed_hosts: hosts,
                    plain_http_hosts: vec![],
                    allow_private_addresses,
                    credentials: keys
                        .into_iter()
                        .map(|key| Credential {
                            trust_roots: hellas_rpc::http_fetch::HttpTrustRoots::WebPki,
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
    let max_in_flight = document
        .backends
        .get(&name)
        .map_or(8.try_into()?, |b| b.max_in_flight);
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
        ensure!(
            document.backends.contains_key(&backend),
            "resource backend is missing"
        );
        let kind = match input.resource {
            ResourceKind::OpenAi {
                model,
                max_output_tokens,
                limits,
            } => DaemonResourceKind::Responses {
                responses: hellas_rpc::protocol::invocation::responses::ResponsesResource {
                    model,
                    max_output_tokens,
                    settings:
                        hellas_rpc::protocol::invocation::responses::ResponsesSettings::Unrestricted,
                },
                limits,
            },
            ResourceKind::Https {
                origin,
                paths,
                methods,
                account_backed,
                max_response_bytes,
                tls_roots,
            } => DaemonResourceKind::Https {
                https: hellas_authority::model::grant::resource::HttpsResource {
                    origin,
                    paths,
                    queries: Default::default(),
                    methods,
                    account_backed,
                    max_response_bytes,
                    tls: hellas_rpc::http_fetch::HttpTls {
                        roots: if tls_roots.is_empty() {
                            hellas_rpc::http_fetch::HttpTrustRoots::WebPki
                        } else {
                            hellas_rpc::http_fetch::HttpTrustRoots::Certificates {
                                der_base64: tls_roots,
                            }
                        },
                        spki_sha256: vec![],
                    },
                    accounting: hellas_authority::model::http_usage::AccountingProfile::None,
                    max_output_tokens: 0,
                    model_policy: None,
                },
            },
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
            *limits = edited_limits;
        }
        (DaemonResourceKind::Https { https }, DaemonResourceKind::Https { https: edited }) => {
            https.origin = edited.origin;
            https.paths = edited.paths;
            https.methods = edited.methods;
            https.account_backed = edited.account_backed;
            https.max_response_bytes = edited.max_response_bytes;
            https.tls.roots = edited.tls.roots;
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
    fn a_new_responses_resource_restricts_only_the_model_and_cap() {
        use hellas_rpc::protocol::invocation::responses::ResponsesSettings;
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
            },
        };
        resources(&mut document, vec![resource]).unwrap();
        let DaemonResourceKind::Responses { responses, .. } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(responses.settings, ResponsesSettings::Unrestricted);
        // Admission still enforces the model and the cap; everything else is the caller's.
        let request = br#"{"model":"m","max_output_tokens":64,"input":"hi","tools":[{"type":"web_search"}],"reasoning":{"effort":"high"},"include":["reasoning.encrypted_content"]}"#;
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
                allow_private_addresses: false,
                keys: vec![],
            },
        )
        .unwrap();
        let mut resource = ResourceInput {
            name: "chat".into(),
            service: "proxy".into(),
            method: "fetch".into(),
            resource: ResourceKind::Https {
                origin: "https://example.org".into(),
                paths: vec!["/chat".into()],
                methods: vec!["POST".into()],
                account_backed: false,
                max_response_bytes: 4096,
                tls_roots: vec![],
            },
        };
        resources(&mut document, vec![resource.clone()]).unwrap();
        let DaemonResourceKind::Https { https } = &mut document.resources[0].kind else {
            unreachable!()
        };
        https
            .queries
            .insert("/chat".into(), vec!["region=eu".into()]);
        https.tls.spki_sha256 = vec![hex::encode([5; 32])];
        https.accounting = AccountingProfile::OpenaiChat;
        https.max_output_tokens = 128;
        https.model_policy = Some(vec![PathModelPolicy {
            path: "/chat".into(),
            models: vec!["chosen".into()],
        }]);
        https.validate().unwrap();
        let mut expected = https.clone();
        expected.max_response_bytes = 2048;
        let ResourceKind::Https {
            max_response_bytes, ..
        } = &mut resource.resource
        else {
            unreachable!()
        };
        *max_response_bytes = expected.max_response_bytes;
        resources(&mut document, vec![resource]).unwrap();
        let DaemonResourceKind::Https { https } = &document.resources[0].kind else {
            unreachable!()
        };
        assert_eq!(*https, expected);
    }
}
