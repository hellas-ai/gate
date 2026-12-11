//! Run and HTTP targets are declared through the daemon's Configure/Watch surface.
use crate::{contacts, control::LocalNode, dto::*, identity, paid, vault};
use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hellas_auth::authority::*;
use hellas_gateway::{WorkExecutionBackend, WorkFetchRequest};
use hellas_sdk::ExecutorGateway;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Target {
    pub id: String,
    pub backend: Arc<ExecutorGateway>,
    pub service: String,
    pub method: String,
}
pub(crate) struct ConfiguredTarget {
    pub id: String,
    pub backend: hellas_sdk::daemon_config::Backend,
    pub service: String,
    pub method: String,
    pub presentation: FetchPresentation,
    pub policy: Option<hellas_rpc::protocol::invocation::InvocationPolicy>,
}
fn backend_id(channel: &str) -> String {
    format!(
        "client-{}",
        hex::encode(&hellas_auth::Digest::hash(channel.as_bytes()).as_bytes()[..24])
    )
}
fn route(
    policy: &hellas_rpc::protocol::invocation::InvocationPolicy,
) -> anyhow::Result<(String, String, FetchPresentation)> {
    use hellas_rpc::protocol::invocation::{Admission, fetch::FetchRoutePolicy};
    let [Admission::Fetch { admission }] = policy.admissions.as_slice() else {
        anyhow::bail!("select a resource with one named Fetch route");
    };
    let FetchRoutePolicy::SealedRoute { service, method } = &admission.route else {
        anyhow::bail!("select a named Fetch resource");
    };
    let presentation = if admission.resource.as_ref().is_some_and(|resource| {
        resource
            .terms
            .operations
            .iter()
            .any(|op| !op.formats.is_empty())
    }) {
        FetchPresentation::Responses
    } else {
        FetchPresentation::Http
    };
    Ok((service.clone(), method.clone(), presentation))
}

/// If a retained, unsettled paid channel for this backend's provider already exists in the
/// client's journal store, return its signed invocation policy without asking the provider
/// to quote a new channel.
async fn retained_paid_policy(
    paid: &hellas_sdk::PaidBackend,
) -> anyhow::Result<Option<hellas_rpc::protocol::invocation::InvocationPolicy>> {
    use hellas_channel::work_store::{
        ChannelStore, JournalError, SetupEnd, SetupStore, WorkStoreError, discover_setups,
    };
    use hellas_sdk::kernel::{Secp256k1Verifier, Side};

    let root = paid.options.journal_root();
    let network = paid.options.config.network();
    let found = discover_setups(&root, network).await?;
    ensure!(
        found.unidentified.is_empty(),
        "unidentified paid client journal in store"
    );
    let verifier = Secp256k1Verifier::new();
    for entry in found
        .setups
        .into_iter()
        .filter(|entry| entry.side == Side::A)
    {
        let store = match Box::pin(SetupStore::open_existing(
            &root,
            network,
            entry.setup_id,
            Side::A,
            &verifier,
        ))
        .await
        {
            Ok(store) => store,
            Err(WorkStoreError::Journal(JournalError::Locked { .. })) => continue,
            Err(error) => return Err(error.into()),
        };
        let state = store.into_state().await;
        if matches!(
            state.end(),
            Some(SetupEnd::Aborted(_) | SetupEnd::Faulted(_))
        ) {
            continue;
        }
        let Some(descriptor) = state.close_descriptor() else {
            continue;
        };
        let Some((_, signed)) = state.offer() else {
            continue;
        };
        signed.check()?;
        let address = hellas_sdk::client::ProviderAddress::of(&signed.offer().provider)?;
        if address != paid.options.provider {
            continue;
        }
        let unsettled = match state.origin() {
            Some(origin) => match Box::pin(ChannelStore::open_existing(
                &root,
                descriptor.channel().clone(),
                Side::A,
                origin,
                paid.options.content.clone(),
                &verifier,
            ))
            .await
            {
                // The daemon observer holds open only unsettled funded channels.
                Err(WorkStoreError::Journal(JournalError::Locked { .. }))
                | Err(WorkStoreError::Journal(JournalError::Missing { .. })) => true,
                Ok(mut journal) => {
                    let settled = journal.state().is_settled();
                    journal.close().await?;
                    !settled
                }
                Err(error) => return Err(error.into()),
            },
            None => true,
        };
        if unsettled {
            return Ok(Some(signed.offer().policy.invocation_policy.clone()));
        }
    }
    Ok(None)
}

pub struct Clients {
    directory: PathBuf,
}
impl Clients {
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.into(),
        }
    }
    pub(crate) async fn configuration(
        &self,
        local: &LocalNode,
        input: &WorkTarget,
    ) -> anyhow::Result<ConfiguredTarget> {
        use hellas_sdk::daemon_config::{Backend, BackendKind};
        let (id, kind, service, method, presentation, offered_policy) = match input {
            WorkTarget::Authorized {
                access_id,
                allowance,
                resource,
                assurance,
            } => {
                let access = contacts::imported(&self.directory, access_id)?;
                ensure!(
                    access.subject == local.identity.public.owner
                        && access.holder
                            == NodeKey::from_public_key(
                                local.identity.node.node_key().public_key()
                            )?,
                    "imported access belongs to another person or device"
                );
                ensure!(access.expires > local.now(), "imported access expired");
                let offer = access
                    .offers
                    .iter()
                    .map(|s| {
                        Ok(
                            hellas_authority::model::grant::records::SignedOffer::decode(
                                &STANDARD.decode(s)?,
                                local.now(),
                            )?,
                        )
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?
                    .into_iter()
                    .find(|o| o.offer().grant.id.to_string() == *allowance)
                    .context("allowance is absent from this access bundle")?;
                let policy = offer
                    .offer()
                    .grant
                    .policies
                    .iter()
                    .find(|p| p.name == *resource)
                    .context("selected resource is absent from this allowance")?;
                let resource = policy.resource;
                let (service, method, presentation) = route(&policy.invocation_policy)?;
                let invocation_policy = policy.invocation_policy.clone();
                let assurance = (*assurance).into();
                let enrollment = &offer.offer().provider;
                let provider = hellas_sdk::client::ProviderAddress::of(enrollment)?;
                provider
                    .trust(
                        assurance,
                        hellas_attestation::ApplePolicy::default(),
                        hellas_sdk::identity::assertion_counters(&self.directory),
                    )
                    .verify_enrollment(enrollment)?;
                let bundle = hellas_sdk::access_bundle::AccessBundle {
                    offers: vec![offer],
                    authority: access.authority,
                    authorization: access.authorization,
                    subject: access.subject,
                    holder: access.holder,
                    credential: identity::decode_credential(
                        &local.vault.required(&access.vault_key()).await?,
                    )?,
                    expires: access.expires,
                    label: None,
                };
                (
                    backend_id(&format!(
                        "grant:{}:{}",
                        access.authority,
                        bundle.offers[0].offer().grant.id
                    )),
                    BackendKind::Grant {
                        access: Some(STANDARD.encode(bundle.encode()?)),
                        resource: Some(resource),
                        evaluator: None,
                        assurance,
                        require_apple_app_id: None,
                        require_apple_cdhash: None,
                    },
                    service,
                    method,
                    presentation,
                    Some(invocation_policy),
                )
            }
            WorkTarget::Paid {
                pool_id,
                provider,
                service,
                method,
            } => {
                let pool: PaidPoolInput = vault::read(&paid::pool_path(&self.directory, pool_id)?)?
                    .context("configure a typed paid pool first")?;
                let snapshot = paid::pool_snapshot(&self.directory, &pool)?
                    .into_iter()
                    .find(|p| p.input.provider == *provider)
                    .context("provider is absent from paid pool")?;
                let selected = snapshot.input;
                ensure!(
                    *service == selected.policy.service && *method == selected.policy.method,
                    "paid route differs from selected policy"
                );
                (
                    backend_id(&format!(
                        "paid:{}:{}",
                        snapshot.profile.state_key(),
                        selected.provider
                    )),
                    BackendKind::Paid {
                        addresses: selected
                            .addresses
                            .iter()
                            .map(|address| address.parse())
                            .collect::<Result<_, _>>()?,
                        acceptance: Box::new(selected.acceptance),
                        timeout_seconds: Some(selected.timeout_seconds),
                        provider: selected.provider,
                        chain: Some(snapshot.profile.to_file()),
                        max_price: selected.policy.fixed_price,
                        evaluator: None,
                        assurance: selected.assurance.into(),
                        require_apple_app_id: None,
                        require_apple_cdhash: None,
                    },
                    selected.policy.service,
                    selected.policy.method,
                    selected.policy.presentation,
                    None,
                )
            }
        };
        Ok(ConfiguredTarget {
            id,
            backend: Backend {
                max_in_flight: 4.try_into()?,
                kind,
            },
            service,
            method,
            presentation,
            policy: offered_policy,
        })
    }
    pub async fn target(&self, local: &LocalNode, input: &WorkTarget) -> anyhow::Result<Target> {
        // Keep the quote and journal replay futures on the heap so callers stay small on the stack.
        Box::pin(self.target_inner(local, input)).await
    }
    async fn target_inner(&self, local: &LocalNode, input: &WorkTarget) -> anyhow::Result<Target> {
        let selected = self.configuration(local, input).await?;
        let session = local.session(true).await?;
        let view = session
            .edit(None, |document| {
                document
                    .backends
                    .insert(selected.id.clone(), selected.backend);
                Ok(())
            })
            .await?;
        ensure!(
            view.document.backends.contains_key(&selected.id),
            "configured backend is absent from Watch"
        );
        let backend = local.core().execution();
        let active = backend
            .backend(&selected.id)
            .context("configured backend is unavailable")?;
        let routes = if let hellas_sdk::BackendState::Paid(paid) = &active.state
            && let Some(policy) = Box::pin(retained_paid_policy(paid)).await?
        {
            policy
                .admissions
                .into_iter()
                .filter_map(|admission| match admission {
                    hellas_rpc::protocol::invocation::Admission::Fetch { admission } => {
                        Some(admission.route)
                    }
                    _ => None,
                })
                .collect()
        } else {
            let mut quoted = active.clone();
            // The SDK bounds the quote with the paid client's own timeout.
            Box::pin(quoted.quote(None)).await?;
            quoted.fetch_routes()
        };
        ensure!(
            routes.iter().any(|route| {
                matches!(route, hellas_rpc::protocol::invocation::fetch::FetchRoutePolicy::SealedRoute { service, method }
                    if *service == selected.service && *method == selected.method)
            }),
            "quoted route differs from selected policy"
        );
        Ok(Target {
            id: selected.id,
            backend,
            service: selected.service,
            method: selected.method,
        })
    }
    pub async fn save_pool(&self, input: PaidPoolInput) -> anyhow::Result<()> {
        paid::save_pool(&self.directory, input)
    }
    pub async fn fetch(
        &self,
        local: &LocalNode,
        input: &RunRequest,
    ) -> anyhow::Result<hellas_gateway::WorkOutputStream<hellas_rpc::output::OutputEvent>> {
        let target = self.target(local, &input.client).await?;
        Ok(target.backend.fetch(
            &target.id,
            target.backend.jobs.admit(&hellas_gateway::jobs::Request {
                origin: hellas_gateway::jobs::Origin::Local,
                method: "POST".into(),
                path: "/run".into(),
            })?,
            WorkFetchRequest {
                service: target.service.clone(),
                method: target.method.clone(),
                body: input.input.as_bytes().to_vec(),
            },
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hellas_rpc::protocol::invocation::{
        Admission, InvocationPolicy, Limits,
        fetch::{FetchAdmission, FetchLimits, FetchRoutePolicy},
    };

    fn policy(contract: hellas_rpc::FetchContract) -> InvocationPolicy {
        InvocationPolicy {
            admissions: vec![Admission::Fetch {
                admission: FetchAdmission {
                    resource: None,
                    contract,
                    route: FetchRoutePolicy::sealed_route("service", "method").unwrap(),
                    limits: FetchLimits {
                        max_request_body_bytes: 64 << 10,
                        max_output_events: 4096,
                        max_spool_bytes: 8 << 20,
                        max_encoded_result_frame: 4 << 20,
                        max_encoded_prepared_input: 128 << 10,
                    },
                },
            }],
            limits: Limits {
                max_upload_bytes: 128 << 10,
                max_output_bytes: 4 << 20,
                max_steps: 1,
                execution_timeout_ms: 300_000,
            },
        }
    }

    #[test]
    fn presentation_follows_the_offered_operations_and_refuses_ambiguous_admissions() {
        let http = hellas_rpc::FetchContract::http().unwrap();
        let plain = policy(http.clone());
        plain.validate().unwrap();
        assert_eq!(route(&plain).unwrap().2, FetchPresentation::Http);

        let mut dialect = policy(http.clone());
        let profile = hellas_fetch::profile::Profile::OpenaiResponsesV1 {
            max_output_tokens: 64,
        };
        let mut op = hellas_fetch::resource::Operation::plain("POST", "/v1/responses", 4096, &[]);
        op.max_response_bytes = 64 << 10;
        op.headers = profile.default_headers();
        op.formats
            .insert(hellas_fetch::dialect::Dialect::OpenaiResponses);
        op.models = Some(hellas_fetch::resource::ModelPolicy::Only(vec!["m".into()]));
        op.profile = Some(profile);
        let Admission::Fetch { admission } = &mut dialect.admissions[0] else {
            unreachable!();
        };
        admission.resource = Some(Box::new(
            hellas_rpc::protocol::invocation::fetch::SharedResource {
                resource: ResourceId(hellas_auth::Digest::hash(b"dialect-test")),
                terms: hellas_fetch::HttpResource {
                    origin: "https://api.openai.com".into(),
                    tls: Some(hellas_fetch::HttpTls {
                        roots: hellas_fetch::HttpTrustRoots::WebPki,
                        spki_sha256: vec![],
                    }),
                    operations: vec![op],
                },
            },
        ));
        dialect.validate().unwrap();
        assert_eq!(route(&dialect).unwrap().2, FetchPresentation::Responses);

        let mut ambiguous = policy(http);
        ambiguous.admissions.push(Admission::evaluator(
            hellas_rpc::protocol::invocation::compute::evaluator("cuda", "sm_80"),
        ));
        ambiguous.validate().unwrap();
        assert!(route(&ambiguous).is_err());
    }
}
