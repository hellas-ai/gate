//! Verified people and explicitly confirmed device handoff; grants stay in Auth.
use crate::{
    control::{self, LocalNode},
    credentials::PreparedIssue,
    dto::*,
    identity, vault,
};
use anyhow::{Context, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use hellas_auth::{Digest, authority::*};
use hellas_authority::model::grant::{admin::*, budget::*};
use hellas_sdk::access_bundle::AccessBundle;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    num::{NonZeroU16, NonZeroU64},
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contact {
    card: ContactCard,
    label: String,
    devices: BTreeSet<NodeKey>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shared {
    pub intent: Digest,
    pub issue: PreparedIssue,
    pub contact: String,
    pub holder: NodeKey,
    pub allowances: Vec<GrantId>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Imported {
    pub authority: AuthorityId,
    pub authorization: GrantId,
    pub subject: PrincipalId,
    pub holder: NodeKey,
    pub credential_id: CredentialId,
    pub offers: Vec<String>,
    pub expires: UnixMillis,
    pub label: String,
}
impl Imported {
    pub fn id(&self) -> String {
        hex::encode(
            hellas_auth::hash_tuple(
                "hellas.gate.imported-access.v1",
                &[self.authority.0.as_bytes(), &self.credential_id.0],
            )
            .as_bytes(),
        )
    }
    pub fn vault_key(&self) -> String {
        format!(
            "imported-credential-{}-{}",
            self.authority, self.credential_id
        )
    }
}
fn named(directory: &Path, category: &str, id: &str) -> anyhow::Result<PathBuf> {
    let id = id.strip_prefix("p256:").unwrap_or(id);
    ensure!(
        !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid record identifier"
    );
    Ok(directory.join(category).join(format!("{id}.json")))
}
fn list<T: serde::de::DeserializeOwned>(
    directory: &Path,
    category: &str,
) -> anyhow::Result<Vec<T>> {
    let dir = directory.join(category);
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    ensure!(entries.len() <= 512, "too many local records");
    entries
        .into_iter()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .map(|e| vault::read(&e.path())?.context("record disappeared"))
        .collect()
}
pub fn validate(input: &ContactInput) -> anyhow::Result<()> {
    ensure!(
        input.confirmed_holder,
        "explicitly confirm the recipient device key"
    );
    ensure!(input.label.len() <= 64, "contact label is too long");
    ensure!(input.card.len() <= 8192, "contact card is too large");
    let _card = hellas_authority::model::grant::records::decode_contact_card(
        &STANDARD.decode(&input.card)?,
    )?;
    let _holder = crate::credentials::decode_node_key(&input.holder)?;
    Ok(())
}
fn decode_contact(encoded: &str) -> anyhow::Result<hellas_sdk::contact::Contact> {
    ensure!(encoded.len() <= 8192, "Contact string is too large");
    hellas_sdk::contact::Contact::decode(encoded)
        .context("Paste a valid hellas-contact: string from the recipient")
}

pub fn preview_encoded(encoded: &str) -> anyhow::Result<ContactView> {
    let contact = decode_contact(encoded)?;
    Ok(view(Contact {
        card: contact.card,
        label: String::new(),
        devices: BTreeSet::from([contact.holder]),
    }))
}

pub fn add_encoded(
    directory: &Path,
    encoded: &str,
    label: String,
    confirmed_holder: bool,
) -> anyhow::Result<ContactView> {
    let contact = decode_contact(encoded)?;
    add(
        directory,
        ContactInput {
            card: STANDARD.encode(
                hellas_authority::model::grant::records::encode_contact_card(&contact.card)?,
            ),
            holder: hex::encode(contact.holder.as_bytes()),
            label,
            confirmed_holder,
        },
    )
}
pub fn add(directory: &Path, input: ContactInput) -> anyhow::Result<ContactView> {
    ensure!(
        input.confirmed_holder,
        "explicitly confirm the recipient device key"
    );
    ensure!(input.label.len() <= 64, "contact label is too long");
    ensure!(input.card.len() <= 8192, "contact card is too large");
    let card = hellas_authority::model::grant::records::decode_contact_card(
        &STANDARD.decode(&input.card)?,
    )?;
    let holder = crate::credentials::decode_node_key(&input.holder)?;
    let id = card.principal().to_string();
    let path = named(directory, "contacts", &id)?;
    let mut contact = vault::read::<Contact>(&path)?.unwrap_or(Contact {
        card: card.clone(),
        label: input.label.clone(),
        devices: BTreeSet::new(),
    });
    ensure!(
        contact.card.principal() == card.principal(),
        "contact identity differs"
    );
    contact.card = card;
    contact.label = input.label;
    contact.devices.insert(holder);
    vault::write(&path, &contact)?;
    Ok(view(contact))
}
fn view(c: Contact) -> ContactView {
    ContactView {
        id: c.card.principal().to_string(),
        fingerprint: c.card.principal().fingerprint(),
        name: c.card.name().into(),
        label: c.label,
        devices: c
            .devices
            .iter()
            .map(|h| hex::encode(h.as_bytes()))
            .collect(),
    }
}
pub fn contacts(directory: &Path) -> anyhow::Result<Vec<ContactView>> {
    Ok(list::<Contact>(directory, "contacts")?
        .into_iter()
        .map(view)
        .collect())
}
pub fn shares(directory: &Path) -> anyhow::Result<Vec<ShareView>> {
    Ok(list::<Shared>(directory, "shares")?
        .into_iter()
        .map(|s| ShareView {
            id: s.issue.id.to_string(),
            contact: s.contact,
            holder: hex::encode(s.holder.as_bytes()),
            label: s.issue.label,
            expires: s.issue.credential.scope().expires.0,
            allowances: s.allowances.iter().map(ToString::to_string).collect(),
            credential: s.issue.credential.id().to_string(),
        })
        .collect())
}
pub fn accesses(directory: &Path) -> anyhow::Result<Vec<AccessView>> {
    Ok(list::<Imported>(directory, "access")?
        .into_iter()
        .map(|i| AccessView {
            id: i.id(),
            label: i.label,
            expires: i.expires.0,
            allowances: i
                .offers
                .iter()
                .filter_map(|s| STANDARD.decode(s).ok())
                .filter_map(|b| {
                    hellas_authority::model::grant::records::SignedOffer::decode(&b, UnixMillis(0))
                        .ok()
                })
                .map(|o| o.offer().grant.id.to_string())
                .collect(),
        })
        .collect())
}
pub fn imported(directory: &Path, id: &str) -> anyhow::Result<Imported> {
    vault::read(&named(directory, "access", id)?)?.context("imported access not found")
}
pub async fn share(
    directory: &Path,
    local: &LocalNode,
    input: ShareInput,
) -> anyhow::Result<ShareView> {
    let session = local.session(true).await?;
    share_session(directory, local, input, &session).await
}
pub async fn share_session(
    directory: &Path,
    local: &LocalNode,
    mut input: ShareInput,
    session: &control::Session,
) -> anyhow::Result<ShareView> {
    ensure!(
        !input.allowances.is_empty() && input.allowances.len() <= 16,
        "select 1 to 16 explicit upstream allowances"
    );
    ensure!(input.label.len() <= 64, "share label too long");
    let id: GrantId = input.request_id.parse()?;
    input.request_id = id.to_string();
    let path = named(directory, "shares", &id.to_string())?;
    let intent = Digest::hash(&serde_json::to_vec(&input)?);
    if let Some(held) = vault::read::<Shared>(&path)? {
        ensure!(
            held.intent == intent,
            "prepared request ID conflicts with this sharing intent"
        );
        held.issue.reconcile_session(session, &local.vault).await?;
        return shares(directory)?
            .into_iter()
            .find(|s| s.id == id.to_string())
            .context("share metadata missing");
    }
    let contact = vault::read::<Contact>(&named(directory, "contacts", &input.contact)?)?
        .context("verify the contact first")?;
    let holder = crate::credentials::decode_node_key(&input.holder)?;
    ensure!(
        contact.devices.contains(&holder),
        "confirm this recipient device before sharing"
    );
    let document = session.view().await?.document;
    let resources = input
        .allowances
        .into_iter()
        .map(|allowance| resource_grant(&document, allowance))
        .collect::<anyhow::Result<_>>()?;
    let generation = session.status().await?.generation;
    let prepared = session
        .track(
            format!("Reconcile budgets, allowances and grant for share {id}"),
            false,
            hellas_share::prepare_grant(
                &session.client,
                GrantId(session.authorization.as_slice().try_into()?),
                generation,
                local.now(),
                hellas_share::FriendGrant {
                    id: Some(id),
                    contact: hellas_sdk::contact::Contact {
                        card: contact.card,
                        holder,
                    },
                    resources,
                    allow_any_program: false,
                    lifetime: std::time::Duration::from_millis(input.period.millis()),
                    label: Some(input.label.clone()),
                },
            ),
        )
        .await?;
    let allowances = prepared
        .bundle
        .offers
        .iter()
        .map(|offer| offer.offer().grant.id)
        .collect();
    let issue = PreparedIssue {
        id,
        intent,
        credential: prepared.credential,
        generation,
        label: input.label,
    };
    session
        .track(
            format!("Save share credential {id}"),
            false,
            identity::save_credential(
                &local.vault,
                &PreparedIssue::key(issue.credential.id()),
                &prepared.bundle.credential,
            ),
        )
        .await?;
    let shared = Shared {
        intent,
        issue,
        contact: input.contact,
        holder,
        allowances,
    };
    // Publish the exact verifier before issuing its credential.
    session.track_local(format!("Publish share intent {id}"), || {
        vault::write(&path, &shared)
    })?;
    shared
        .issue
        .reconcile_session(session, &local.vault)
        .await?;
    shares(directory)?
        .into_iter()
        .find(|s| s.id == id.to_string())
        .context("share metadata missing")
}
pub async fn export(directory: &Path, local: &LocalNode, id: &str) -> anyhow::Result<String> {
    let shared =
        vault::read::<Shared>(&named(directory, "shares", id)?)?.context("share not found")?;
    let session = local.session(true).await?;
    shared
        .issue
        .reconcile_session(&session, &local.vault)
        .await?;
    encode_bundle(local, shared).await
}

pub async fn share_and_export(
    directory: &Path,
    local: &LocalNode,
    input: ShareInput,
) -> anyhow::Result<(ShareView, anyhow::Result<String>)> {
    let session = local.session(true).await?;
    let share = share_session(directory, local, input, &session).await?;
    let bundle = async {
        let shared = vault::read::<Shared>(&named(directory, "shares", &share.id)?)?
            .context("share metadata missing")?;
        encode_bundle(local, shared).await
    }
    .await;
    Ok((share, bundle))
}

async fn encode_bundle(local: &LocalNode, shared: Shared) -> anyhow::Result<String> {
    let client = local.client(false).await?;
    let mut offers = Vec::new();
    for id in &shared.allowances {
        let WorkControlReply::Offers(mut held) = control::work(
            &client,
            local.authorization(),
            WorkControlCommand::Offers { id: Some(*id) },
        )
        .await?
        else {
            anyhow::bail!("invalid offers reply");
        };
        ensure!(held.len() == 1, "shared allowance is paused or absent");
        offers.append(&mut held);
    }
    ensure!(
        offers.len() == shared.issue.credential.scope().permissions.len(),
        "offer/permission count mismatch"
    );
    let bundle = AccessBundle {
        offers,
        authority: local.identity.public.authority,
        authorization: shared.issue.id,
        subject: shared.issue.credential.scope().subject,
        holder: shared.holder,
        credential: shared.issue.secret(&local.vault).await?,
        expires: shared.issue.credential.scope().expires,
        label: Some(shared.issue.label),
    };
    Ok(STANDARD.encode(bundle.encode()?))
}
#[cfg(any(feature = "desktop", test))]
pub(crate) fn write_access_file(path: &Path, encoded: &str) -> anyhow::Result<()> {
    ensure!(
        path.extension().and_then(|extension| extension.to_str()) == Some("access"),
        "Choose a filename ending in .access."
    );
    let bytes = decode_access_file(encoded)?;
    hellas_private::write_secret_file(path, ".access-writing", &bytes)
        .context("Could not save a private device access file")
}

#[cfg(any(feature = "desktop", test))]
pub(crate) fn decode_access_file(encoded: &str) -> anyhow::Result<zeroize::Zeroizing<Vec<u8>>> {
    let limit = hellas_sdk::access_bundle::MAX_ACCESS_BUNDLE_BYTES;
    ensure!(
        encoded.len() <= limit.div_ceil(3) * 4,
        "The access file is too large."
    );
    let bytes = zeroize::Zeroizing::new(
        STANDARD
            .decode(encoded)
            .context("The access file is invalid")?,
    );
    ensure!(bytes.len() <= limit, "The access file is too large.");
    Ok(bytes)
}

pub async fn import(
    directory: &Path,
    local: &LocalNode,
    encoded: &str,
) -> anyhow::Result<AccessView> {
    ensure!(
        encoded.len() <= hellas_sdk::access_bundle::MAX_ACCESS_BUNDLE_BYTES * 2,
        "access bundle too large"
    );
    let holder = NodeKey::from_public_key(local.identity.node.node_key().public_key())?;
    let bundle = AccessBundle::decode(
        &STANDARD.decode(encoded)?,
        &local.identity.public.owner,
        &holder,
    )?;
    ensure!(bundle.expires > local.now(), "access bundle expired");
    let imported = Imported {
        authority: bundle.authority,
        authorization: bundle.authorization,
        subject: bundle.subject,
        holder: bundle.holder,
        credential_id: bundle.credential.id(),
        offers: bundle
            .offers
            .iter()
            .map(|o| Ok(STANDARD.encode(o.encode()?)))
            .collect::<anyhow::Result<_>>()?,
        expires: bundle.expires,
        label: bundle.label.unwrap_or_default(),
    };
    let path = named(directory, "access", &imported.id())?;
    if let Some(previous) = vault::read::<Imported>(&path)? {
        ensure!(
            previous.authority == imported.authority
                && previous.authorization == imported.authorization
                && previous.subject == imported.subject
                && previous.holder == imported.holder,
            "imported credential ID conflicts with its existing authority binding"
        );
    }
    if let Some(previous) = local.vault.get(&imported.vault_key()).await? {
        let previous = identity::decode_credential(&previous)?;
        ensure!(
            previous.id() == bundle.credential.id()
                && previous.expose_secret() == bundle.credential.expose_secret(),
            "imported credential ID conflicts with its persisted secret"
        );
    } else {
        identity::save_credential(&local.vault, &imported.vault_key(), &bundle.credential).await?;
    }
    vault::write(&path, &imported)?;
    accesses(directory)?
        .into_iter()
        .find(|a| a.id == imported.id())
        .context("imported access metadata missing")
}
pub async fn revoke(directory: &Path, local: &LocalNode, id: &str) -> anyhow::Result<()> {
    let session = local.session(true).await?;
    revoke_session(directory, local, id, &session).await
}
pub async fn revoke_session(
    directory: &Path,
    _local: &LocalNode,
    id: &str,
    session: &control::Session,
) -> anyhow::Result<()> {
    let shared =
        vault::read::<Shared>(&named(directory, "shares", id)?)?.context("share not found")?;
    let view = session
        .inspect(InspectionQuery::Grant {
            id: shared.issue.id,
        })
        .await?;
    let InspectionRecords::Grants { records, .. } = view.records else {
        anyhow::bail!("invalid grant inspection");
    };
    let record = records.first().context("grant missing")?;
    if !record.revoked() {
        session
            .grant(GrantCommand::Revoke {
                authorization: GrantId(session.authorization.as_slice().try_into()?),
                id: shared.issue.id,
                expected: record.revision(),
            })
            .await?;
    }
    let view = session
        .inspect(InspectionQuery::Credential {
            id: shared.issue.credential.id(),
        })
        .await?;
    let InspectionRecords::Credentials { records, .. } = view.records else {
        anyhow::bail!("invalid credential inspection");
    };
    let record = records.first().context("credential missing")?;
    if !record.revoked && record.generation == view.generation {
        session.revoke(record.id, record.revision).await?;
    }
    Ok(())
}
pub async fn pause(local: &LocalNode, id: &str, paused: bool) -> anyhow::Result<()> {
    let session = local.session(false).await?;
    pause_session(id, paused, &session).await
}
pub async fn pause_session(
    id: &str,
    paused: bool,
    session: &control::Session,
) -> anyhow::Result<()> {
    let id: GrantId = id.parse()?;
    let WorkControlReply::Status { allowance, .. } =
        session.work(WorkControlCommand::Inspect { id }).await?
    else {
        anyhow::bail!("invalid allowance status");
    };
    if allowance.enabled != paused {
        return Ok(());
    }
    session
        .work(WorkControlCommand::Revise {
            id,
            expected_revision: allowance.revision,
            terms: AllowanceTerms {
                policies: allowance.policies,
                budget: allowance.budget,
                max_job_millis: NonZeroU64::new(300_000).context("invalid job duration")?,
                enabled: !paused,
                allow_account_backed: true,
            },
        })
        .await?;
    Ok(())
}

pub async fn quota(local: &LocalNode, id: &str) -> anyhow::Result<QuotaView> {
    let session = local.session(false).await?;
    let WorkControlReply::Status { allowance, .. } = control::work(
        &session.client,
        local.authorization(),
        WorkControlCommand::Inspect { id: id.parse()? },
    )
    .await?
    else {
        anyhow::bail!("invalid allowance status");
    };
    let WorkControlReply::Budget { definition, .. } = control::work(
        &session.client,
        local.authorization(),
        WorkControlCommand::InspectBudget {
            node: allowance.budget,
        },
    )
    .await?
    else {
        anyhow::bail!("invalid budget status");
    };
    Ok(QuotaView {
        revision: definition.revision.0,
        requests_per_day: daily(&definition.limits, Meter::Requests),
        input_tokens_per_day: daily(&definition.limits, Meter::InputTokens),
        cached_input_tokens_per_day: daily(&definition.limits, Meter::CachedInputTokens),
        max_in_flight: definition.max_in_flight.get(),
    })
}

pub async fn set_quota(
    _local: &LocalNode,
    session: &control::Session,
    input: QuotaInput,
) -> anyhow::Result<()> {
    let id: GrantId = input.allowance.parse()?;
    let concurrency = concurrency(input.max_in_flight)?;
    let WorkControlReply::Status { allowance, .. } =
        session.work(WorkControlCommand::Inspect { id }).await?
    else {
        anyhow::bail!("invalid allowance status");
    };
    let WorkControlReply::Budget { mut definition, .. } = session
        .work(WorkControlCommand::InspectBudget {
            node: allowance.budget,
        })
        .await?
    else {
        anyhow::bail!("invalid budget status");
    };
    // A metered share keeps all three daily limits; an unmetered one takes no tokens.
    let metered = daily(&definition.limits, Meter::InputTokens).is_some();
    let tokens = match (
        input.input_tokens_per_day,
        input.cached_input_tokens_per_day,
    ) {
        (Some(uncached), Some(cached)) if metered => Some((uncached, cached)),
        (None, None) if !metered => None,
        _ if metered => {
            anyhow::bail!("this share is metered: keep its uncached and cached input-token quotas")
        }
        _ => anyhow::bail!("this share reports no token usage, so it takes no input-token quota"),
    };
    let limits = daily_limits(input.requests_per_day, tokens)?;
    if daily(&definition.limits, Meter::Requests) == Some(input.requests_per_day)
        && daily(&definition.limits, Meter::InputTokens) == input.input_tokens_per_day
        && daily(&definition.limits, Meter::CachedInputTokens) == input.cached_input_tokens_per_day
        && definition.max_in_flight == concurrency
    {
        return Ok(());
    }
    ensure!(
        definition.revision.0 == input.expected_revision,
        "quota revision conflict: expected {}, current {}",
        input.expected_revision,
        definition.revision.0
    );
    definition.limits.retain(|l| {
        l.window != Window::Day
            || !matches!(
                l.meter,
                Meter::Requests | Meter::InputTokens | Meter::CachedInputTokens
            )
    });
    definition.limits.extend(limits);
    definition.max_in_flight = concurrency;
    definition.revision = definition
        .revision
        .next()
        .context("budget revision overflow")?;
    session
        .work(WorkControlCommand::ConfigureBudget { definition })
        .await?;
    Ok(())
}

/// The most jobs at once Gate offers a share. Each job that fails without
/// verified usage can cost the owner up to one context window, and Hellas
/// allows at most max(N, 3) such jobs per grant per day. Gate-managed
/// accounts run at least this many jobs, so a share's limit is never
/// silently capped by its account.
pub const MAX_SHARE_IN_FLIGHT: u16 = 16;

fn concurrency(max_in_flight: u16) -> anyhow::Result<NonZeroU16> {
    ensure!(
        (1..=MAX_SHARE_IN_FLIGHT).contains(&max_in_flight),
        "jobs at once must be 1 to {MAX_SHARE_IN_FLIGHT}"
    );
    NonZeroU16::new(max_in_flight).context("concurrency must be positive")
}

/// A metered resource reports usage (Responses, or HTTP with accounting) and
/// is shared with requests, uncached and cached input tokens per day; any
/// other with requests only.
pub(crate) fn resource_grant(
    document: &hellas_sdk::daemon_config::Document,
    allowance: AllowanceInput,
) -> anyhow::Result<hellas_share::ResourceGrant> {
    let resource = document
        .resources
        .iter()
        .find(|r| r.name == allowance.resource)
        .with_context(|| format!("resource {} is not configured", allowance.resource))?;
    let metered = crate::provider_setup::meters_input(&resource.kind);
    let requests =
        NonZeroU64::new(allowance.requests_per_day).context("requests per day must be positive")?;
    let tokens = (
        allowance.input_tokens_per_day,
        allowance.cached_input_tokens_per_day,
    );
    let (limits, quota) = match (metered, tokens) {
        (true, (Some(uncached), Some(cached))) => {
            let uncached =
                NonZeroU64::new(uncached).context("input tokens per day must be positive")?;
            let cached =
                NonZeroU64::new(cached).context("cached input tokens per day must be positive")?;
            (
                vec![],
                Some(hellas_share::MeteredQuota {
                    requests_per_day: requests,
                    input_tokens_per_day: uncached,
                    cached_input_tokens_per_day: cached,
                    cache_write_tokens_per_day: uncached,
                }),
            )
        }
        (true, _) => anyhow::bail!(
            "resource {} is metered: share it with requests, uncached input tokens and cached input tokens per day",
            allowance.resource
        ),
        (false, (None, None)) => (daily_limits(requests.get(), None)?, None),
        (false, _) => anyhow::bail!(
            "resource {} reports no token usage, so it takes no input-token quotas; leave them blank",
            allowance.resource
        ),
    };
    Ok(hellas_share::ResourceGrant {
        limits,
        quota,
        name: Some(allowance.resource),
        max_in_flight: concurrency(allowance.max_in_flight)?,
        // Pause and resume rewrite the allowance with this same ceiling.
        max_job: Some(std::time::Duration::from_secs(300)),
    })
}

/// The daily limits a quota edit sets: requests, and for a metered share
/// uncached and cached input tokens, charged after each request from the
/// reported usage.
fn daily_limits(requests: u64, input_tokens: Option<(u64, u64)>) -> anyhow::Result<Vec<Limit>> {
    ensure!(requests > 0, "requests per day must be positive");
    ensure!(
        input_tokens.is_none_or(|(uncached, cached)| uncached > 0 && cached > 0),
        "input tokens per day must be positive"
    );
    Ok(std::iter::once((Meter::Requests, requests))
        .chain(input_tokens.into_iter().flat_map(|(uncached, cached)| {
            [
                (Meter::InputTokens, uncached),
                (Meter::CachedInputTokens, cached),
            ]
        }))
        .map(|(meter, amount)| Limit::new(meter, Window::Day, amount))
        .collect())
}
fn daily(limits: &[Limit], meter: Meter) -> Option<u64> {
    limits
        .iter()
        .find(|limit| limit.meter == meter && limit.window == Window::Day)
        .map(|limit| limit.amount)
}

#[cfg(test)]
mod tests {
    #[test]
    fn typed_principal_keeps_hex_filename_and_rejects_path_traversal() {
        let directory = std::path::Path::new("/tmp/gate-test");
        assert_eq!(
            super::named(directory, "contacts", "p256:abcd").unwrap(),
            super::named(directory, "contacts", "abcd").unwrap()
        );
        assert!(super::named(directory, "contacts", "p256:../abcd").is_err());
    }
    use super::*;
    use crate::{state::AppState, vault::Vault};

    #[test]
    fn a_metered_share_needs_three_daily_quotas_and_at_most_sixteen_jobs_at_once() {
        let mut document = hellas_sdk::daemon_config::Document::default();
        for change in [
            ProviderChange::Codex {
                service: "codex".into(),
                method: "responses".into(),
            },
            ProviderChange::Endpoint {
                service: "web".into(),
                method: "get".into(),
                hosts: vec!["example.org".into()],
                plain_http_hosts: vec![],
                allow_private_addresses: false,
                keys: vec![],
            },
        ] {
            crate::provider_setup::change(&mut document, change, None).unwrap();
        }
        crate::provider_setup::resources(
            &mut document,
            vec![
                ResourceInput {
                    name: "chat".into(),
                    service: "codex".into(),
                    method: "responses".into(),
                    resource: ResourceKind::OpenAi {
                        model: "m".into(),
                        max_output_tokens: 64,
                        limits: Default::default(),
                        allow_fee_bearing_tools: false,
                    },
                },
                ResourceInput {
                    name: "page".into(),
                    service: "web".into(),
                    method: "get".into(),
                    resource: ResourceKind::Http {
                        origin: "https://example.org".into(),
                        paths: vec!["/".into()],
                        methods: vec!["GET".into()],
                        account_backed: false,
                        max_response_bytes: 4096,
                        tls_roots: vec![],
                    },
                },
            ],
        )
        .unwrap();
        let allowance =
            |resource: &str, tokens: Option<(u64, u64)>, max_in_flight| AllowanceInput {
                resource: resource.into(),
                requests_per_day: 100,
                input_tokens_per_day: tokens.map(|(uncached, _)| uncached),
                cached_input_tokens_per_day: tokens.map(|(_, cached)| cached),
                max_in_flight,
            };
        let chat = resource_grant(&document, allowance("chat", Some((1_000, 10_000)), 9)).unwrap();
        assert_eq!(
            chat.quota,
            Some(hellas_share::MeteredQuota {
                requests_per_day: 100.try_into().unwrap(),
                input_tokens_per_day: 1_000.try_into().unwrap(),
                cached_input_tokens_per_day: 10_000.try_into().unwrap(),
                cache_write_tokens_per_day: 1_000.try_into().unwrap(),
            })
        );
        assert_eq!(chat.max_in_flight.get(), 9);
        // The account runs as many jobs as the largest share, so none is capped by it.
        assert_eq!(document.backends["codex/responses"].max_in_flight.get(), 16);
        assert!(chat.limits.is_empty());
        let mut uncached_only = allowance("chat", Some((1_000, 10_000)), 1);
        uncached_only.cached_input_tokens_per_day = None;
        for missing in [allowance("chat", None, 1), uncached_only] {
            assert_eq!(
                resource_grant(&document, missing)
                    .err()
                    .unwrap()
                    .to_string(),
                "resource chat is metered: share it with requests, uncached input tokens and cached input tokens per day"
            );
        }
        assert_eq!(
            resource_grant(&document, allowance("chat", Some((1_000, 10_000)), 17))
                .err()
                .unwrap()
                .to_string(),
            "jobs at once must be 1 to 16"
        );
        let page = resource_grant(&document, allowance("page", None, 1)).unwrap();
        assert_eq!(page.quota, None);
        assert_eq!(page.limits, [Limit::new(Meter::Requests, Window::Day, 100)]);
        assert!(resource_grant(&document, allowance("page", Some((10, 10)), 1)).is_err());
    }
    use hellas_authority::node::SessionKey;
    #[tokio::test(flavor = "multi_thread")]
    async fn per_upstream_bundles_use_exact_prepared_ids_and_refuse_wrong_person_holder_and_revocation()
     {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let sa = tempfile::tempdir().unwrap();
        let sb = tempfile::tempdir().unwrap();
        let alice = AppState::with_vault(a.path(), Vault::fixture(sa.path()))
            .await
            .unwrap();
        let bob = AppState::with_vault(b.path(), Vault::fixture(sb.path()))
            .await
            .unwrap();
        alice.initialize_software("Alice".into()).await.unwrap();
        bob.initialize_software("Bob".into()).await.unwrap();
        let bob_status = bob.export_contact_card().await.unwrap();
        alice.bind_provider(true).await.unwrap();
        for name in ["a", "b"] {
            alice
                .configure_provider(
                    alice.provider_view().await.unwrap().revision,
                    ProviderChange::Endpoint {
                        service: name.into(),
                        method: "fetch".into(),
                        hosts: vec!["example.com".into()],
                        plain_http_hosts: vec![],
                        allow_private_addresses: false,
                        keys: vec![],
                    },
                )
                .await
                .unwrap();
        }
        alice.set_provider(true).await.unwrap();
        for name in ["a", "b"] {
            alice
                .configure_resource(
                    alice.provider_view().await.unwrap().revision,
                    ResourceInput {
                        name: name.into(),
                        service: name.into(),
                        method: "fetch".into(),
                        resource: ResourceKind::Http {
                            tls_roots: vec![],
                            origin: "https://example.com".into(),
                            paths: vec!["/".into()],
                            methods: vec!["GET".into()],
                            account_backed: false,
                            max_response_bytes: 4096,
                        },
                    },
                )
                .await
                .unwrap();
        }
        let local = alice.local().await.unwrap();
        let recipient = bob.local().await.unwrap();
        let holder =
            NodeKey::from_public_key(recipient.identity.node.node_key().public_key()).unwrap();
        let contact_string = hellas_sdk::contact::Contact {
            card: recipient.identity.contact_card(b.path()).unwrap().unwrap(),
            holder,
        }
        .encode()
        .unwrap();
        let preview = preview_encoded(&contact_string).unwrap();
        assert_eq!(preview.fingerprint, bob_status.identity.fingerprint);
        assert_eq!(preview.devices, vec![bob_status.identity.node_key.clone()]);
        assert!(alice.contacts().await.unwrap().is_empty());
        assert!(add_encoded(a.path(), &contact_string, String::new(), false).is_err());
        let contact = alice
            .add_encoded_contact(
                &format!("{contact_string}\n"),
                "Bob local label".into(),
                true,
            )
            .await
            .unwrap();
        assert_eq!(contact.fingerprint, bob_status.identity.fingerprint);
        assert_eq!(contact.devices, vec![bob_status.identity.node_key.clone()]);
        let input = ShareInput {
            request_id: hex::encode([25; 16]),
            contact: contact.id.clone(),
            holder: bob_status.identity.node_key,
            allowances: vec![AllowanceInput {
                resource: "a".into(),
                requests_per_day: 2,
                input_tokens_per_day: None,
                cached_input_tokens_per_day: None,
                max_in_flight: 1,
            }],
            period: crate::period::Period::Week,
            label: "Only A".into(),
        };
        let (first, bundle) = alice.share_and_export(input.clone()).await.unwrap();
        let encoded = bundle.unwrap();
        let again = share(a.path(), &local, input.clone()).await.unwrap();
        assert_eq!(first.credential, again.credential);
        assert_eq!(first.expires, again.expires);
        let reconciled = export(a.path(), &local, &first.id).await.unwrap();
        assert!(import(a.path(), &local, &encoded).await.is_err());
        let received = import(b.path(), &recipient, &encoded).await.unwrap();
        assert_eq!(received.allowances.len(), 1);
        let holder =
            NodeKey::from_public_key(recipient.identity.node.node_key().public_key()).unwrap();
        let bundle = AccessBundle::decode(
            &STANDARD.decode(&encoded).unwrap(),
            &recipient.identity.public.owner,
            &holder,
        )
        .unwrap();
        assert_eq!(bundle.offers[0].offer().grant.policies[0].name, "a");
        let reexported = AccessBundle::decode(
            &STANDARD.decode(&reconciled).unwrap(),
            &recipient.identity.public.owner,
            &holder,
        )
        .unwrap();
        // Offers can be re-signed at a different instant. The same grant and
        // exact prepared credential must survive a separate reconciliation.
        assert_eq!(reexported.authorization, bundle.authorization);
        assert_eq!(reexported.credential.id(), bundle.credential.id());
        assert!(reexported.credential.expose_secret() == bundle.credential.expose_secret());
        let path = b.path().join("friend.access");
        write_access_file(&path, &encoded).unwrap();
        assert!(
            AccessBundle::load(&path, &recipient.identity.public.owner, &holder)
                .unwrap()
                .encode()
                .unwrap()
                .as_slice()
                == STANDARD.decode(&encoded).unwrap(),
        );
        let shared = vault::read::<Shared>(&named(a.path(), "shares", &first.id).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            shared.issue.credential.scope().permissions.len(),
            bundle.offers.len()
        );
        assert!(
            local
                .coordinator
                .authenticate(&bundle.credential)
                .await
                .is_err()
        );
        assert!(
            local
                .coordinator
                .authenticate_session(
                    &bundle.credential,
                    SessionKey::Node(local.identity.node.node_key())
                )
                .await
                .is_err()
        );
        assert!(
            local
                .coordinator
                .authenticate_session(
                    &bundle.credential,
                    SessionKey::Node(recipient.identity.node.node_key())
                )
                .await
                .is_ok()
        );
        pause(&local, &first.allowances[0], true).await.unwrap();
        assert!(export(a.path(), &local, &first.id).await.is_err());
        pause(&local, &first.allowances[0], false).await.unwrap();
        let wrong =
            NodeKey::from_public_key(hellas_sdk::NodeIdentity::generate().node_key().public_key())
                .unwrap();
        assert!(
            AccessBundle::decode(
                &STANDARD.decode(&encoded).unwrap(),
                &recipient.identity.public.owner,
                &wrong
            )
            .is_err()
        );
        revoke(a.path(), &local, &first.id).await.unwrap();
        assert!(
            local
                .coordinator
                .authenticate_session(
                    &bundle.credential,
                    SessionKey::Node(recipient.identity.node.node_key())
                )
                .await
                .is_err()
        );
        assert!(share(a.path(), &local, input).await.is_err());
        let metadata =
            std::fs::read_to_string(named(b.path(), "access", &received.id).unwrap()).unwrap();
        assert!(!metadata.contains(&hex::encode(bundle.credential.expose_secret())));
        alice.shutdown().await.unwrap();
        bob.shutdown().await.unwrap();
    }
}
