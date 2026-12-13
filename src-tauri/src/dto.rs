use serde::{Deserialize, Serialize};
#[cfg(feature = "desktop")]
use ts_rs::TS;

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct IdentityStatus {
    pub initialized: bool,
    pub recovery_available: bool,
    pub journal_error: bool,
    pub principal: String,
    pub fingerprint: String,
    pub node_key: String,
    pub transport_id: String,
    pub provider_address: String,
    pub authority: String,
    pub generation: u64,
    pub attestation: String,
    pub detail: String,
    pub contact_card: String,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatus {
    pub state: String,
    pub detail: String,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    pub version: String,
    pub identity: IdentityStatus,
    pub provider: ServiceStatus,
    pub gateway: ServiceStatus,
    pub endpoint: String,
    pub socket_path: String,
    pub listen_port: Option<u16>,
    pub bound_addresses: Vec<String>,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub enum RunKind {
    Fetch,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(
    tag = "funding",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WorkTarget {
    Authorized {
        access_id: String,
        allowance: String,
        resource: String,
        assurance: RequiredAssurance,
    },
    Paid {
        pool_id: String,
        provider: String,
        service: String,
        method: String,
    },
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunRequest {
    pub kind: RunKind,
    pub input: String,
    pub client: WorkTarget,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub created_at_ms: i64,
    pub kind: String,
    pub target: String,
    pub status: String,
    pub request: String,
    pub result: String,
    pub verification: String,
    pub error: String,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(
    tag = "type",
    content = "data",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ExecutionEvent {
    Started { run_id: String },
    Output { text: String },
    Verification { summary: String },
    Finished { run_id: String },
    Failed { run_id: String, message: String },
    Cancelled { run_id: String },
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "kebab-case")]
pub enum RequiredAssurance {
    ProducerSigned,
    AppleAppAttest,
}

impl From<RequiredAssurance> for hellas_rpc::Assurance {
    fn from(value: RequiredAssurance) -> Self {
        match value {
            RequiredAssurance::ProducerSigned => Self::ProducerSigned,
            RequiredAssurance::AppleAppAttest => Self::AppleAppAttest,
        }
    }
}

// Responses request/stream bounds carried in Gate's DTO and UI form.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export, rename = "ResponsesLimitsInput"))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResponsesLimits {
    pub max_request_body_bytes: std::num::NonZeroU32,
    pub max_output_events: std::num::NonZeroU32,
}
const DEFAULT_MAX_REQUEST_BODY_BYTES: std::num::NonZeroU32 =
    match std::num::NonZeroU32::new(hellas_fetch::http::MAX_HTTP_REQUEST_BODY_BYTES as u32) {
        Some(value) => value,
        None => panic!("MAX_HTTP_REQUEST_BODY_BYTES must be non-zero"),
    };
const DEFAULT_MAX_OUTPUT_EVENTS: std::num::NonZeroU32 = match std::num::NonZeroU32::new(32_768) {
    Some(value) => value,
    None => panic!("DEFAULT_MAX_OUTPUT_EVENTS must be non-zero"),
};

impl Default for ResponsesLimits {
    fn default() -> Self {
        Self {
            max_request_body_bytes: DEFAULT_MAX_REQUEST_BODY_BYTES,
            max_output_events: DEFAULT_MAX_OUTPUT_EVENTS,
        }
    }
}
impl ResponsesLimits {
    pub const fn max_output_cap(events: u32) -> u32 {
        ((events as u64 * 31) / 32) as u32
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ResourceKind {
    OpenAi {
        model: String,
        max_output_tokens: u32,
        #[serde(default)]
        limits: ResponsesLimits,
        /// Admit built-in tools that bill the owner more than tokens (image
        /// generation, code containers). Off unless the owner ticks it.
        #[serde(default)]
        allow_fee_bearing_tools: bool,
    },
    /// An HTTP(S) upstream. An `http://` origin carries no TLS and must name a
    /// host its endpoint allows over plain HTTP; `tls_roots` apply only to HTTPS.
    Http {
        origin: String,
        paths: Vec<String>,
        methods: Vec<String>,
        account_backed: bool,
        max_response_bytes: u32,
        tls_roots: Vec<String>,
    },
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceInput {
    pub name: String,
    pub service: String,
    pub method: String,
    pub resource: ResourceKind,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ProviderChange {
    Codex {
        service: String,
        method: String,
    },
    OpenAi {
        service: String,
        method: String,
        secret: Option<String>,
    },
    Endpoint {
        service: String,
        method: String,
        hosts: Vec<String>,
        /// Hosts, among `hosts`, the owner allows over plain HTTP. Empty by default.
        plain_http_hosts: Vec<String>,
        allow_private_addresses: bool,
        keys: Vec<DesiredKey>,
    },
    RemoveEndpoint {
        service: String,
        method: String,
    },
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct UpstreamView {
    pub responses: bool,
    pub service: String,
    pub method: String,
    pub hosts: Vec<String>,
    pub plain_http_hosts: Vec<String>,
    pub keys: Vec<DesiredKey>,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    pub revision: u64,
    // A new Responses resource starts from the SDK's limits.
    pub default_response_limits: ResponsesLimits,
    /// The largest output cap those limits allow (31/32 of the event limit).
    pub default_max_output_tokens: u32,
    pub upstreams: Vec<UpstreamView>,
    pub resources: Vec<ResourceInput>,
    pub metered_resources: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContactInput {
    pub card: String,
    pub holder: String,
    pub confirmed_holder: bool,
    pub label: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContactView {
    pub id: String,
    pub fingerprint: String,
    pub name: String,
    pub label: String,
    pub devices: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AllowanceInput {
    pub resource: String,
    pub requests_per_day: u64,
    /// Uncached input tokens, charged after each request from the vendor's
    /// reported usage. Required for a metered resource (Responses, or HTTP
    /// with accounting), absent for any other.
    pub input_tokens_per_day: Option<u64>,
    /// Input the vendor served from its prompt cache; required exactly when
    /// `input_tokens_per_day` is.
    pub cached_input_tokens_per_day: Option<u64>,
    /// Jobs at once, 1 to 16.
    pub max_in_flight: u16,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ShareInput {
    pub request_id: String,
    pub contact: String,
    pub holder: String,
    pub allowances: Vec<AllowanceInput>,
    pub period: crate::period::Period,
    pub label: String,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ShareView {
    pub id: String,
    pub contact: String,
    pub holder: String,
    pub label: String,
    pub expires: u64,
    pub allowances: Vec<String>,
    pub credential: String,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AccessView {
    pub id: String,
    pub label: String,
    pub expires: u64,
    pub allowances: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum ChainInput {
    Devnet,
    Custom(
        #[cfg_attr(
            feature = "desktop",
            ts(type = "{ trust: unknown, validators: Array<string>, genesis_json: string }")
        )]
        hellas_genesis::CustomChainFile,
    ),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub enum FetchPresentation {
    Responses,
    Http,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidPolicyInput {
    pub chain: ChainInput,
    /// The shared resource sold; the offer carries exactly its terms.
    pub resource: String,
    pub compute_credit_limit: u64,
    pub delivery_credit_limit: u64,
    pub fixed_price: u64,
    pub admission_blocks: u64,
    pub dispatch_blocks: u64,
    pub delivery_blocks: u64,
    pub grace_blocks: u64,
    pub response_blocks: Option<u64>,
    pub filing_blocks: Option<u64>,
    pub evidence_blocks: Option<u64>,
    pub min_response_wait_ms: u64,
    pub jobs_per_channel: u64,
    pub client_deposit: u64,
    pub client_understatement_penalty: u64,
    pub client_missed_turn_penalty: u64,
    pub provider_deposit: u64,
    pub provider_understatement_penalty: u64,
    pub provider_violation_penalty: u64,
    pub provider_missed_turn_penalty: u64,
    pub max_open_offers: u32,
    pub channel_lifetime_blocks: u64,
    pub redelegate_payout: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidClientPolicyInput {
    pub chain: ChainInput,
    pub service: String,
    pub method: String,
    pub presentation: FetchPresentation,
    pub fixed_price: u64,
}
#[derive(Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(
    remote = "hellas_sdk::daemon_config::PaidAcceptance",
    default = "hellas_sdk::daemon_config::PaidAcceptance::default",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct PaidAcceptanceInput {
    max_payment_blocks: std::num::NonZeroU64,
    max_close_window: u64,
    max_horizon_blocks: u64,
    max_funding: Option<u64>,
    max_deposit: u64,
    max_miss_penalty: u64,
    min_filing_blocks: u64,
    min_response_wait_ms: std::num::NonZeroU64,
    min_provider_violation_penalty: u64,
    allow_uncovered_deposit: bool,
}
/// The SDK's buyer limits, which a new provider's form starts from.
#[derive(Serialize)]
#[serde(transparent)]
pub struct PaidAcceptanceDefaults(
    #[serde(with = "PaidAcceptanceInput")] pub hellas_sdk::daemon_config::PaidAcceptance,
);
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidProviderInput {
    pub provider: String,
    pub addresses: Vec<String>,
    pub assurance: RequiredAssurance,
    #[serde(default, with = "PaidAcceptanceInput")]
    #[cfg_attr(feature = "desktop", ts(as = "PaidAcceptanceInput"))]
    pub acceptance: hellas_sdk::daemon_config::PaidAcceptance,
    pub timeout_seconds: u64,
    pub policy: PaidClientPolicyInput,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidPoolInput {
    pub id: String,
    pub providers: Vec<PaidProviderInput>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HttpRouteInput {
    pub path: String,
    pub method: String,
    pub url: String,
    pub max_response_bytes: u32,
    pub tls_roots: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayConfig {
    pub client: WorkTarget,
    pub http_routes: Vec<HttpRouteInput>,
    pub port: Option<u16>,
    pub zdr: bool,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GatewayKeyInput {
    pub request_id: String,
    pub label: String,
    pub period: crate::period::Period,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct GatewayKeyView {
    pub id: String,
    pub label: String,
    pub expires: u64,
    pub state: GatewayKeyState,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub enum GatewayKeyState {
    Pending,
    Active,
    Revoking,
    Revoked,
    Expired,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdminAccessInput {
    pub request_id: String,
    pub label: String,
    pub holder: String,
    pub period: crate::period::Period,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AdminAccess {
    pub authority: String,
    pub authorization: String,
    pub holder: String,
    pub expires: u64,
    pub socket_path: String,
    pub certificate_base64: String,
    pub server_name: String,
    pub credential_hex: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesiredKey {
    pub origins: Vec<String>,
    pub paths: Vec<String>,
    pub methods: Vec<String>,
    pub header: String,
    pub secret: Option<String>,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub enum SubscriptionSource {
    Codex,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesiredUpstream {
    pub subscription: Option<SubscriptionSource>,
    pub service: String,
    pub method: String,
    pub hosts: Vec<String>,
    /// Hosts, among `hosts`, the owner allows over plain HTTP. Off unless listed.
    #[serde(default)]
    pub plain_http_hosts: Vec<String>,
    pub allow_private_addresses: bool,
    pub keys: Vec<DesiredKey>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuotaInput {
    pub allowance: String,
    pub expected_revision: u64,
    pub requests_per_day: u64,
    pub input_tokens_per_day: Option<u64>,
    pub cached_input_tokens_per_day: Option<u64>,
    pub max_in_flight: u16,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DesiredState {
    pub schema: u32,
    pub expected_provider_revision: u64,
    pub upstreams: Vec<DesiredUpstream>,
    pub resources: Vec<ResourceInput>,
    pub contacts: Vec<ContactInput>,
    pub shares: Vec<ShareInput>,
    pub gateway_keys: Vec<GatewayKeyInput>,
    pub revoke_shares: Vec<String>,
    pub revoke_gateway_keys: Vec<String>,
    pub quotas: Vec<QuotaInput>,
    pub provider_enabled: Option<bool>,
    pub gateway: Option<GatewayConfig>,
    pub gateway_enabled: Option<bool>,
    #[serde(default)]
    pub paid_serve: Option<PaidServeInput>,
    #[serde(default)]
    pub paid_pools: Vec<PaidPoolInput>,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ApplyPreview {
    pub id: String,
    pub provider_revision: u64,
    pub steps: Vec<String>,
    pub requires_passkey: bool,
}
#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport {
    pub applied: Vec<String>,
    pub unapplied: Vec<String>,
    pub uncertain: Vec<String>,
    pub error: Option<String>,
    pub provider_revision: u64,
    pub authority_revision: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase")]
pub struct QuotaView {
    pub revision: u64,
    pub requests_per_day: Option<u64>,
    pub input_tokens_per_day: Option<u64>,
    pub cached_input_tokens_per_day: Option<u64>,
    pub max_in_flight: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "desktop", derive(TS))]
#[cfg_attr(feature = "desktop", ts(export))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PaidServeInput {
    pub policy: PaidPolicyInput,
}
