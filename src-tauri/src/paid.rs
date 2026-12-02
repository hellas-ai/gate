//! Standing paid terms and requester settings use the SDK's authority and funding owner.
use crate::{dto::*, vault};
use anyhow::{Context, ensure};
use hellas_channel::model::{
    paid_policy::{OfferPolicy, OfferTiming, PaidPolicy},
    work::PaidChannelPolicy,
};
use hellas_rpc::protocol::invocation::{
    Admission, InvocationPolicy, Limits,
    fetch::{FetchAdmission, FetchLimits, FetchRoutePolicy},
};
use hellas_sdk::{
    daemon_config::Document,
    kernel::{Penalty, PenaltyRoute, Side, SideTerms},
    work_config::WorkConfig,
};
use std::{path::Path, time::Duration};

fn terms(input: &PaidPolicyInput) -> anyhow::Result<hellas_share::PaidTerms> {
    let capacity = input
        .fixed_price
        .checked_mul(input.jobs_per_channel)
        .context("paid channel capacity overflow")?;
    Ok(hellas_share::PaidTerms {
        channel_policy: PaidChannelPolicy::one_way(
            input.compute_credit_limit,
            input.delivery_credit_limit,
        ),
        fixed_price: input.fixed_price,
        timing: OfferTiming {
            admission: input.admission_blocks,
            dispatch: input.dispatch_blocks,
            delivery: input.delivery_blocks,
            grace: input.grace_blocks,
            response: input.response_blocks,
            filing: input.filing_blocks,
            evidence: input.evidence_blocks,
        },
        offers: OfferPolicy {
            channel_lifetime_blocks: input.channel_lifetime_blocks,
            max_open_offers: input.max_open_offers,
            min_response_wait_ms: input.min_response_wait_ms,
            fee_payer: Side::A,
            a: SideTerms {
                cap: capacity,
                deposit: input.client_deposit,
                penalty: Penalty {
                    understate: input.client_understatement_penalty,
                    miss: input.client_missed_turn_penalty,
                    violation: 0,
                },
                route: PenaltyRoute {
                    award: input.client_deposit,
                    remainder: None,
                },
                job_price_max: 0,
            },
            b: SideTerms {
                cap: 0,
                deposit: input.provider_deposit,
                penalty: Penalty {
                    understate: input.provider_understatement_penalty,
                    violation: input.provider_violation_penalty,
                    miss: input.provider_missed_turn_penalty,
                },
                route: PenaltyRoute {
                    award: input.provider_deposit,
                    remainder: None,
                },
                job_price_max: input.fixed_price,
            },
            redelegate_payout: input.redelegate_payout,
        },
    })
}

/// A Responses offer takes its execution terms from the named shared resource;
/// an HTTP offer states its own Fetch limits.
pub fn standing_policy(input: &PaidPolicyInput, document: &Document) -> anyhow::Result<PaidPolicy> {
    let terms = terms(input)?;
    let (service, method, limits) = match &input.target {
        PaidOfferTarget::Responses { resource } => {
            let resource = document
                .resources
                .iter()
                .find(|r| &r.name == resource)
                .context("select a configured Responses resource")?;
            let backend = document
                .backends
                .get(&resource.backend)
                .context("shared resource backend is missing")?;
            return terms.for_resource(
                &resource
                    .fetch_policy(backend)
                    .map_err(anyhow::Error::from_boxed)?,
            );
        }
        PaidOfferTarget::Http {
            service,
            method,
            limits,
        } => (service, method, limits),
    };
    let policy = PaidPolicy {
        channel_policy: terms.channel_policy,
        invocation_policy: InvocationPolicy {
            admissions: vec![Admission::Fetch {
                admission: FetchAdmission {
                    contract: hellas_rpc::FetchContract::http()?,
                    route: FetchRoutePolicy::sealed_route(service, method)?,
                    responses: None,
                    limits: FetchLimits {
                        max_request_body_bytes: limits.max_request_body_bytes,
                        max_output_events: limits.max_output_events,
                        max_spool_bytes: limits.max_spool_bytes,
                        max_encoded_result_frame: limits.max_encoded_result_frame,
                        max_encoded_prepared_input: limits.max_encoded_prepared_input,
                    },
                },
            }],
            limits: Limits {
                max_upload_bytes: u64::from(limits.max_encoded_prepared_input),
                max_output_bytes: limits.max_output_bytes,
                max_steps: 1,
                execution_timeout_ms: limits.execution_timeout_ms,
            },
        },
        fixed_price: terms.fixed_price,
        timing: terms.timing,
        offers: terms.offers,
    };
    policy.check()?;
    Ok(policy)
}

pub fn profile(input: &ChainInput) -> anyhow::Result<hellas_genesis::ChainProfile> {
    Ok(match input {
        ChainInput::Devnet => hellas_genesis::ChainProfile::known(hellas_genesis::Chain::Devnet),
        ChainInput::Custom(file) => hellas_genesis::ChainProfile::custom(file.clone())?,
    })
}

pub fn config(chain: &ChainInput, directory: &Path) -> anyhow::Result<WorkConfig> {
    Ok(WorkConfig::for_chain(
        profile(chain)?,
        &crate::control::home(directory),
    )?)
}

pub fn pool_path(directory: &Path, id: &str) -> anyhow::Result<std::path::PathBuf> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid paid pool name"
    );
    Ok(directory.join("paid-pools").join(format!("{id}.json")))
}
pub(crate) struct ProviderSnapshot {
    pub input: PaidProviderInput,
    pub profile: hellas_genesis::ChainProfile,
}
pub(crate) fn pool_snapshot(
    directory: &Path,
    pool: &PaidPoolInput,
) -> anyhow::Result<Vec<ProviderSnapshot>> {
    pool_path(directory, &pool.id)?;
    ensure!(
        !pool.providers.is_empty() && pool.providers.len() <= 16,
        "select 1 to 16 paid providers"
    );
    let nodes = pool
        .providers
        .iter()
        .map(|input| {
            input
                .provider
                .parse::<hellas_sdk::client::ProviderAddress>()
                .map(|address| address.node)
        })
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    ensure!(
        nodes.len() == pool.providers.len(),
        "duplicate paid provider"
    );
    validate_assignments(directory, &pool.id, &nodes)?;
    let mut providers = Vec::new();
    for input in &pool.providers {
        FetchRoutePolicy::sealed_route(&input.policy.service, &input.policy.method)?;
        let profile = profile(&input.policy.chain)?;
        WorkConfig::validate_profile(&profile)?;
        hellas_sdk::paid_client::validate_terms(
            input.policy.fixed_price,
            Some(Duration::from_secs(input.timeout_seconds)),
        )?;
        let _: Vec<std::net::SocketAddr> = input
            .addresses
            .iter()
            .map(|address| address.parse())
            .collect::<Result<_, _>>()?;
        providers.push(ProviderSnapshot {
            input: input.clone(),
            profile,
        });
    }
    Ok(providers)
}
fn validate_assignments(
    directory: &Path,
    id: &str,
    providers: &std::collections::BTreeSet<hellas_sdk::iroh::EndpointId>,
) -> anyhow::Result<()> {
    let pools = directory.join("paid-pools");
    if pools.try_exists()? {
        for entry in std::fs::read_dir(pools)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "json") || path == pool_path(directory, id)?
            {
                continue;
            }
            let other: PaidPoolInput = vault::read(&path)?.context("paid pool disappeared")?;
            for provider in other.providers {
                ensure!(
                    !providers.contains(
                        &provider
                            .provider
                            .parse::<hellas_sdk::client::ProviderAddress>()?
                            .node
                    ),
                    "provider is already assigned to paid pool {}; use that pool",
                    other.id
                );
            }
        }
    }
    Ok(())
}
pub fn validate_pool(directory: &Path, input: &PaidPoolInput) -> anyhow::Result<()> {
    pool_snapshot(directory, input)?;
    Ok(())
}
pub fn save_pool(directory: &Path, input: PaidPoolInput) -> anyhow::Result<()> {
    validate_pool(directory, &input)?;
    vault::write(&pool_path(directory, &input.id)?, &input)
}

pub(crate) fn pool(directory: &Path, id: &str) -> anyhow::Result<PaidPoolInput> {
    Ok(
        vault::read(&pool_path(directory, id)?)?.unwrap_or_else(|| PaidPoolInput {
            id: id.to_owned(),
            providers: vec![],
        }),
    )
}

/// Adds the provider to the pool, or replaces its saved settings.
pub(crate) fn save_provider(
    directory: &Path,
    id: &str,
    input: PaidProviderInput,
) -> anyhow::Result<()> {
    let mut pool = pool(directory, id)?;
    match pool
        .providers
        .iter_mut()
        .find(|p| p.provider == input.provider)
    {
        Some(slot) => *slot = input,
        None => pool.providers.push(input),
    }
    save_pool(directory, pool)
}

pub fn validate_serve(input: &PaidServeInput, document: &Document) -> anyhow::Result<PaidPolicy> {
    let policy = standing_policy(&input.policy, document)?;
    WorkConfig::validate_profile(&profile(&input.policy.chain)?)?;
    Ok(policy)
}

/// Standing terms are owner-authorized Work policy; listener configuration stays in Configure.
pub async fn configure_serve(
    local: &crate::control::LocalNode,
    session: &crate::control::Session,
    input: PaidServeInput,
) -> anyhow::Result<()> {
    use hellas_auth::authority::{GrantId, Revision};
    use hellas_authority::model::grant::admin::WorkControlCommand;
    use hellas_sdk::daemon_config::Listener;
    let snapshot = session.view().await?;
    let policy = validate_serve(&input, &snapshot.document)?;
    session
        .edit(Some(snapshot.revision.0), |document| {
            let Listener::Iroh { chain, .. } = document
                .listeners
                .get_mut("work")
                .context("start the provider before approving paid terms")?
            else {
                anyhow::bail!("provider listener is not iroh")
            };
            *chain = match &input.policy.chain {
                ChainInput::Devnet => None,
                ChainInput::Custom(file) => Some(file.clone()),
            };
            Ok(())
        })
        .await?;
    let current = local.coordinator.paid_policy().await?;
    if current.as_ref().is_some_and(|p| p.policy == policy) {
        return Ok(());
    }
    let expected_revision = current.map_or(Revision(0), |p| p.revision);
    match &input.policy.target {
        PaidOfferTarget::Responses { resource } => {
            session
                .track(
                    format!("Publish paid offer for shared resource {resource}"),
                    true,
                    hellas_share::publish_paid(
                        &session.client,
                        GrantId(session.authorization.as_slice().try_into()?),
                        resource,
                        terms(&input.policy)?,
                        expected_revision,
                    ),
                )
                .await?;
        }
        PaidOfferTarget::Http { .. } => {
            session
                .work(WorkControlCommand::SetPaidPolicy {
                    expected_revision,
                    policy: Box::new(policy),
                })
                .await?;
        }
    }
    Ok(())
}
