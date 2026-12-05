import type * as T from "./types.ts";
interface TauriChannel<E> { onmessage: (message: E) => void }
interface TauriCore { invoke<R>(command: string, args?: Record<string, unknown>): Promise<R>; Channel: new <E>() => TauriChannel<E> }
declare global { interface Window { __TAURI__: { core: TauriCore } } }
const { Channel, invoke } = window.__TAURI__.core;
async function call<R>(command: string, args?: Record<string, unknown>): Promise<R> {
  try { return await invoke<R>(command, args); }
  catch (error) {
    if (typeof error === "object" && error !== null && "message" in error) throw error;
    throw { code: "internal", message: String(error) } satisfies T.ApiError;
  }
}
export function debug(event: "setupClicked"|"setupInvalid"|"setupSubmitted"|"approvalShown"|"approvalAccepted"|"approvalCancelled"|"nativeRequested"|"nativeSucceeded"|"uiError"): void {
  void invoke("frontend_debug", {event}).catch(()=>{});
}
export const api = {
  previewApply: (document:T.DesiredState):Promise<T.ApplyPreview> => call("preview_apply",{document}),
  applyDocument: (id:string):Promise<T.ApplyReport> => call("apply_document",{id}),
  discardApply: (id:string):Promise<void> => call("discard_apply",{id}),
  quota: (id:string):Promise<T.QuotaView> => call("get_quota",{id}),
  setQuota: (input:T.QuotaInput):Promise<void> => call("set_quota",{input}),
  startupWaitsForKeychain: (): Promise<boolean> => call("startup_waits_for_keychain"),
  status: (): Promise<T.AppStatus> => call("get_status"),
  exportContactCard: (): Promise<T.AppStatus> => call("export_contact_card"),
  initializeNative: (name: string): Promise<T.AppStatus> => call("initialize_native", { name }),
  initializeSoftware: (name: string): Promise<T.AppStatus> => call("initialize_software", { name }),
  recoverOwner: (): Promise<T.AppStatus> => call("recover_owner"),
  history: (): Promise<T.HistoryEntry[]> => call("list_history", { limit: 100 }),
  deleteHistory: (id: string): Promise<boolean> => call("delete_history", { id }),
  clearHistory: (): Promise<number> => call("clear_history"),
  bindProvider: (software: boolean): Promise<T.AppStatus> => call("bind_provider", { software }),
  provider: (): Promise<T.ProviderView> => call("provider_view"),
  openCodexPage: (code?:string): Promise<void> => call("open_codex_page", {code}),
  beginCodexLogin: (service:string,method:string):Promise<string> => call("begin_codex_login",{service,method}),
  finishCodexLogin: (expected:number,service:string,method:string,code:string):Promise<boolean> => call("finish_codex_login",{expected,service,method,code}),
  cancelCodexLogin: (service:string,method:string,code:string): Promise<void> => call("cancel_codex_login", {service,method,code}),
  forgetCodexLogin: (service:string,method:string):Promise<void> => call("forget_codex_login",{service,method}),
  configureProvider: (expected: number, change: T.ProviderChange): Promise<T.ProviderView> => call("configure_provider", { expected, change }),
  resource: (expected: number, input: T.ResourceInput): Promise<T.ProviderView> => call("configure_resource", { expected, input }),
  setProvider: (enabled: boolean): Promise<T.AppStatus> => call("set_provider", { enabled }),
  contacts: (): Promise<T.ContactView[]> => call("list_contacts"),
  addContact: (input: T.ContactInput): Promise<T.ContactView> => call("add_contact", { input }),
  previewEncodedContact: (encoded:string): Promise<T.ContactView> => call("preview_encoded_contact",{encoded}),
  addEncodedContact: (encoded:string,label:string,confirmedHolder:boolean): Promise<T.ContactView> => call("add_encoded_contact",{encoded,label,confirmedHolder}),
  shares: (): Promise<T.ShareView[]> => call("list_shares"),
  share: (input: T.ShareInput): Promise<[T.ShareView, { Ok:string } | { Err:T.ApiError }]> => call("share_access", { input }),
  exportAccess: (id: string): Promise<string> => call("export_access", { id }),
  saveAccessFile: (encoded:string): Promise<boolean> => call("save_access_file",{encoded}),
  showAccessShareMenu: (encoded:string): Promise<boolean> => call("show_access_share_menu",{encoded}),
  importAccess: (bundle: string): Promise<T.AccessView> => call("import_access", { bundle }),
  accesses: (): Promise<T.AccessView[]> => call("list_access"),
  revokeShare: (id: string): Promise<void> => call("revoke_share", { id }),
  pauseAllowance: (id: string, paused: boolean): Promise<void> => call("pause_allowance", { id, paused }),
  setGateway: (enabled: boolean, config?: T.GatewayConfig): Promise<T.AppStatus> => call("set_gateway", { enabled, config }),
  gatewayAddress: (): Promise<string> => call("gateway_address"),
  gatewayKeys: (): Promise<T.GatewayKeyView[]> => call("list_gateway_keys"),
  issueGatewayKey: (input: T.GatewayKeyInput): Promise<[T.GatewayKeyView, string]> => call("issue_gateway_key", { input }),
  issueAdminAccess: (input:T.AdminAccessInput):Promise<T.AdminAccess> => call("issue_admin_access",{input}),
  rotateGatewayKey: (old:string,input:T.GatewayKeyInput):Promise<[T.GatewayKeyView,string]> => call("rotate_gateway_key",{old,input}),
  reconcileGatewayKey: (id:string):Promise<[T.GatewayKeyView,string]> => call("reconcile_gateway_key",{id}),
  revokeGatewayKey: (id: string): Promise<void> => call("revoke_gateway_key", { id }),
  saveListenPort: (port:number|null):Promise<T.AppStatus> => call("save_listen_port",{port}),
  retryOpen: ():Promise<T.AppStatus> => call("retry_open"),
  restart: ():Promise<void> => call("restart_gate"),
  configurePaidServe: (expected:number,input:T.PaidServeInput):Promise<T.ProviderView> => call("configure_paid_serve",{expected,input}),
  paidProvider: (id:string,provider:string):Promise<T.PaidProviderInput> => call("paid_provider",{id,provider}),
  savePaidProvider: (id:string,input:T.PaidProviderInput):Promise<void> => call("save_paid_provider",{id,input}),
  paidAcceptanceDefaults: ():Promise<T.PaidAcceptanceInput> => call("paid_acceptance_defaults"),
  run: async (request: T.RunRequest, onEvent: (event: T.ExecutionEvent) => void): Promise<string> => {
    const channel = new Channel<T.ExecutionEvent>(); channel.onmessage = onEvent;
    return call("run_request", { request, onEvent: channel });
  },
  cancel: (id: string): Promise<void> => call("cancel_run", { id }),
};

const wireMessages: Record<string, string> = {
  Cancelled: "The operation was cancelled.",
  InvalidArgument: "Gate could not apply these settings. Check the values and try again.",
  DeadlineExceeded: "The operation took too long. Try again.",
  NotFound: "Gate could not find the requested item.",
  AlreadyExists: "An item with these settings already exists.",
  PermissionDenied: "The local node did not authorize this operation.",
  ResourceExhausted: "The operation reached a configured limit.",
  FailedPrecondition: "The current node settings do not allow this operation.",
  Aborted: "The operation was interrupted. Refresh the current settings and try again.",
  OutOfRange: "A value is outside the supported range.",
  Unimplemented: "This operation is unavailable in this version of the local node.",
  Internal: "The local node could not complete the operation.",
  Unavailable: "The local node is temporarily unavailable. Try again.",
  Unauthenticated: "Gate could not verify your local node access.",
  DataLoss: "The local node could not read the data for this operation.",
  Unknown: "The local node returned an unexpected error.",
};

export function errorMessage(value: unknown): string {
  const raw = String(value && typeof value === "object" && "message" in value ? value.message : value);
  const timeout = raw.match(/owner approval timed out; approve within (\d+) seconds/i);
  if (timeout) return `Owner approval timed out. Try again and approve the passkey prompt within ${timeout[1]} seconds.`;
  const wire = raw.match(/(?:^|:\s+)([A-Z][A-Za-z]+):\s/);
  return wire ? (wireMessages[wire[1]!] ?? raw) : raw;
}
