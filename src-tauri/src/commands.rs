use crate::{
    dto::*,
    error::{ApiError, ApiResult},
    state::AppState,
};
use std::sync::Arc;
use tauri::State;
/// Fixed diagnostic labels only: never accept form values, keys or assertions.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FrontendEvent {
    SetupClicked,
    SetupInvalid,
    SetupSubmitted,
    ApprovalShown,
    ApprovalAccepted,
    ApprovalCancelled,
    NativeRequested,
    NativeSucceeded,
    UiError,
}
#[tauri::command]
pub fn frontend_debug(event: FrontendEvent) {
    tracing::debug!(target: "hellas_gate::ui", ?event, "frontend event");
}
#[tauri::command]
pub fn startup_waits_for_keychain(state: State<'_, Arc<AppState>>) -> bool {
    cfg!(target_os = "macos") && state.existing_installation()
}
#[tauri::command]
pub async fn get_status(state: State<'_, Arc<AppState>>) -> ApiResult<AppStatus> {
    state.open_existing().await.map_err(ApiError::internal)?;
    state.status().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn export_contact_card(state: State<'_, Arc<AppState>>) -> ApiResult<AppStatus> {
    state
        .export_contact_card()
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn initialize_software(
    state: State<'_, Arc<AppState>>,
    name: String,
) -> ApiResult<AppStatus> {
    state
        .initialize_software(name)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn initialize_native(
    state: State<'_, Arc<AppState>>,
    name: String,
) -> ApiResult<AppStatus> {
    tracing::debug!("native identity setup requested");
    state
        .initialize_native(name)
        .await
        .inspect_err(|error| tracing::warn!(%error, "native identity setup failed"))
        .map_err(ApiError::internal)
}
#[tauri::command]
pub fn list_history(state: State<'_, Arc<AppState>>, limit: u32) -> ApiResult<Vec<HistoryEntry>> {
    state.history.list(limit).map_err(ApiError::internal)
}
#[tauri::command]
pub fn delete_history(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<bool> {
    state.history.delete(&id).map_err(ApiError::internal)
}
#[tauri::command]
pub fn clear_history(state: State<'_, Arc<AppState>>) -> ApiResult<usize> {
    state.history.clear().map_err(ApiError::internal)
}
#[tauri::command]
pub async fn bind_provider(
    state: State<'_, Arc<AppState>>,
    software: bool,
) -> ApiResult<AppStatus> {
    state
        .bind_provider(software)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn begin_codex_login(
    state: State<'_, Arc<AppState>>,
    service: String,
    method: String,
) -> ApiResult<String> {
    state
        .begin_codex_login(service, method)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn finish_codex_login(
    state: State<'_, Arc<AppState>>,
    expected: u64,
    service: String,
    method: String,
    code: String,
) -> ApiResult<bool> {
    state
        .finish_codex_login(expected, service, method, &code)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn cancel_codex_login(
    state: State<'_, Arc<AppState>>,
    service: String,
    method: String,
    code: String,
) -> ApiResult<()> {
    state
        .cancel_codex_login(service, method, &code)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn forget_codex_login(
    state: State<'_, Arc<AppState>>,
    service: String,
    method: String,
) -> ApiResult<()> {
    state
        .forget_codex_login(service, method)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn configure_provider(
    state: State<'_, Arc<AppState>>,
    expected: u64,
    change: ProviderChange,
) -> ApiResult<ProviderView> {
    state
        .configure_provider(expected, change)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn provider_view(state: State<'_, Arc<AppState>>) -> ApiResult<ProviderView> {
    state.provider_view().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn set_provider(state: State<'_, Arc<AppState>>, enabled: bool) -> ApiResult<AppStatus> {
    state
        .set_provider(enabled)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn configure_resource(
    state: State<'_, Arc<AppState>>,
    expected: u64,
    input: ResourceInput,
) -> ApiResult<ProviderView> {
    state
        .configure_resource(expected, input)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn list_contacts(state: State<'_, Arc<AppState>>) -> ApiResult<Vec<ContactView>> {
    state.contacts().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn add_contact(
    state: State<'_, Arc<AppState>>,
    input: ContactInput,
) -> ApiResult<ContactView> {
    state.add_contact(input).await.map_err(ApiError::internal)
}
#[tauri::command]
pub fn preview_encoded_contact(encoded: String) -> ApiResult<ContactView> {
    crate::contacts::preview_encoded(&encoded).map_err(ApiError::internal)
}
#[tauri::command]
pub async fn add_encoded_contact(
    state: State<'_, Arc<AppState>>,
    encoded: String,
    label: String,
    confirmed_holder: bool,
) -> ApiResult<ContactView> {
    state
        .add_encoded_contact(&encoded, label, confirmed_holder)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn list_shares(state: State<'_, Arc<AppState>>) -> ApiResult<Vec<ShareView>> {
    state.shares().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn share_access(
    state: State<'_, Arc<AppState>>,
    input: ShareInput,
) -> ApiResult<(ShareView, Result<String, ApiError>)> {
    let (share, bundle) = state
        .share_and_export(input)
        .await
        .map_err(ApiError::internal)?;
    Ok((share, bundle.map_err(ApiError::internal)))
}
#[tauri::command]
pub async fn export_access(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<String> {
    state.export_access(&id).await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn import_access(
    state: State<'_, Arc<AppState>>,
    bundle: String,
) -> ApiResult<AccessView> {
    state
        .import_access(&bundle)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn list_access(state: State<'_, Arc<AppState>>) -> ApiResult<Vec<AccessView>> {
    state.accesses().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn revoke_share(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<()> {
    state.revoke_share(&id).await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn pause_allowance(
    state: State<'_, Arc<AppState>>,
    id: String,
    paused: bool,
) -> ApiResult<()> {
    state
        .pause_allowance(&id, paused)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn set_gateway(
    state: State<'_, Arc<AppState>>,
    enabled: bool,
    config: Option<GatewayConfig>,
) -> ApiResult<AppStatus> {
    state
        .set_gateway(enabled, config)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn gateway_address(state: State<'_, Arc<AppState>>) -> ApiResult<String> {
    state.gateway_address().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn list_gateway_keys(state: State<'_, Arc<AppState>>) -> ApiResult<Vec<GatewayKeyView>> {
    state.gateway_keys().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn issue_gateway_key(
    state: State<'_, Arc<AppState>>,
    input: GatewayKeyInput,
) -> ApiResult<(GatewayKeyView, String)> {
    state
        .issue_gateway_key(input)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn revoke_gateway_key(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<()> {
    state
        .revoke_gateway_key(&id)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn paid_provider(
    state: State<'_, Arc<AppState>>,
    id: String,
    provider: String,
) -> ApiResult<PaidProviderInput> {
    state
        .paid_provider(&id, &provider)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn save_paid_provider(
    state: State<'_, Arc<AppState>>,
    id: String,
    input: PaidProviderInput,
) -> ApiResult<()> {
    state
        .save_paid_provider(&id, input)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub fn paid_acceptance_defaults() -> PaidAcceptanceDefaults {
    PaidAcceptanceDefaults(Default::default())
}
#[tauri::command]
pub async fn cancel_run(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<()> {
    if let Some(cancel) = state.cancellations.lock().await.get(&id) {
        cancel.send_replace(true);
    }
    Ok(())
}
#[tauri::command]
pub async fn run_request(
    state: State<'_, Arc<AppState>>,
    request: RunRequest,
    on_event: tauri::ipc::Channel<ExecutionEvent>,
) -> ApiResult<String> {
    crate::run::execute(&state, request, |event| {
        let _ = on_event.send(event);
    })
    .await
    .map_err(ApiError::internal)
}

#[tauri::command]
pub async fn recover_owner(state: State<'_, Arc<AppState>>) -> ApiResult<AppStatus> {
    state.recover_owner().await.map_err(ApiError::internal)
}

#[tauri::command]
pub async fn issue_admin_access(
    state: State<'_, Arc<AppState>>,
    input: AdminAccessInput,
) -> ApiResult<AdminAccess> {
    state
        .issue_admin_access(input)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn rotate_gateway_key(
    state: State<'_, Arc<AppState>>,
    old: String,
    input: GatewayKeyInput,
) -> ApiResult<(GatewayKeyView, String)> {
    state
        .rotate_gateway_key(&old, input)
        .await
        .map_err(ApiError::internal)
}

#[tauri::command]
pub async fn preview_apply(
    state: State<'_, Arc<AppState>>,
    document: DesiredState,
) -> ApiResult<ApplyPreview> {
    state
        .preview_apply(document)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn apply_document(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<ApplyReport> {
    state.apply_document(&id).await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn set_quota(state: State<'_, Arc<AppState>>, input: QuotaInput) -> ApiResult<()> {
    state.set_quota(input).await.map_err(ApiError::internal)
}

#[tauri::command]
pub async fn get_quota(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<QuotaView> {
    state.quota(&id).await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn discard_apply(state: State<'_, Arc<AppState>>, id: String) -> ApiResult<()> {
    state.discard_apply(&id).await;
    Ok(())
}

#[tauri::command]
pub async fn reconcile_gateway_key(
    state: State<'_, Arc<AppState>>,
    id: String,
) -> ApiResult<(GatewayKeyView, String)> {
    state
        .reconcile_gateway_key(&id)
        .await
        .map_err(ApiError::internal)
}

#[tauri::command]
pub async fn configure_paid_serve(
    state: State<'_, Arc<AppState>>,
    expected: u64,
    input: PaidServeInput,
) -> ApiResult<ProviderView> {
    state
        .configure_paid_serve(expected, input)
        .await
        .map_err(ApiError::internal)
}

#[tauri::command]
pub async fn save_listen_port(
    state: State<'_, Arc<AppState>>,
    port: Option<u16>,
) -> ApiResult<AppStatus> {
    state
        .save_listen_port(port)
        .await
        .map_err(ApiError::internal)
}
#[tauri::command]
pub async fn retry_open(state: State<'_, Arc<AppState>>) -> ApiResult<AppStatus> {
    state.retry_open().await.map_err(ApiError::internal)
}
#[tauri::command]
pub async fn restart_gate(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> ApiResult<()> {
    if state.shutdown().await.map_err(ApiError::internal)? {
        app.restart();
    }
    Ok(())
}
