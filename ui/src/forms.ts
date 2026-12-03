import type * as T from "./types.ts";
import { debug } from "./api.ts";
export const escapeHtml = (value: unknown): string => String(value).replace(/[&<>"']/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c] ?? c));
export const text = (data: FormData, name: string): string => String(data.get(name) ?? "").trim();
export const lines = (data: FormData, name: string): string[] => text(data, name).split(/[\n,]/).map(v => v.trim()).filter(Boolean);
export const number = (data: FormData, name: string): number => { const value=text(data,name);const parsed=Number(value);if(!/^\d+$/.test(value)||!Number.isSafeInteger(parsed))throw new Error(`${name}: enter a nonnegative integer within the supported numeric range`);return parsed; };
export const optionalNumber = (data: FormData, name: string): number | null => text(data, name) === "" ? null : number(data, name);
export const checked = (data: FormData, name: string): boolean => data.has(name);
export const field = (name: string, label: string, value = "", type = "text", required = true): string => `<label>${label}<input name="${name}" type="${type}" value="${escapeHtml(value)}" ${required ? "required" : ""}></label>`;
export const area = (name: string, label: string, value = "", required = true): string => `<label>${label}<textarea name="${name}" ${required ? "required" : ""}>${escapeHtml(value)}</textarea></label>`;
export const select = (name: string, label: string, options: Array<[string, string]>, selected?: string): string => `<label>${label}<select name="${name}">${options.map(([value, label]) => `<option value="${escapeHtml(value)}"${value===selected?" selected":""}>${escapeHtml(label)}</option>`).join("")}</select></label>`;
export const id = (): string => Array.from(crypto.getRandomValues(new Uint8Array(16)), b => b.toString(16).padStart(2, "0")).join("");
export const requestId = (): string => `<input type="hidden" name="requestId" value="${id()}">`;
// All forms share these fixed periods; expiry conversion and overflow checks live in Rust.
const periods: Array<[T.Period, string]> = [["week", "1 week (7 days)"], ["day", "1 day"], ["month", "1 month (30 days)"], ["year", "1 year (365 days)"], ["unlimited", "Unlimited (100 years)"]];
export const periodPicker = (): string => select("period", "Access lifetime", periods);
export function period(data: FormData): T.Period { const value = text(data, "period"); if (!periods.some(([id]) => id === value)) throw new Error("Choose a fixed period"); return value as T.Period; }
const assurances: Array<[T.RequiredAssurance, string]> = [["producer-signed", "Producer signed"], ["apple-app-attest", "Apple App Attest"]];
function assurance(data: FormData): T.RequiredAssurance {
  const selected = assurances.find(([value]) => value === text(data, "assurance"));
  if (!selected) throw new Error("Choose the required provider assurance");
  return selected[0];
}
export function targetFields(access: T.AccessView[]): string {
  return select("funding", "Funding", [["authorized","Imported access"],["paid","Paid pool"]]) + select("accessId", "Imported access", access.map(a=>[a.id,`${a.label || a.id} · expires ${new Date(a.expires).toLocaleString()}`])) + field("allowance","Allowance ID (from imported access)") + field("resource","Resource name") + field("poolId","Paid pool name","","text",false) + field("provider","Paid provider address (ENROLLMENT_ID@NODE_ID)","","text",false) + field("service","Paid service","","text",false) + field("method","Paid method","","text",false) + select("assurance","Required assurance",assurances);
}
export function client(data: FormData): T.WorkTarget {
  return text(data,"funding")==="paid" ? {funding:"paid",poolId:text(data,"poolId"),provider:text(data,"provider"),service:text(data,"service"),method:text(data,"method")} : {funding:"authorized",accessId:text(data,"accessId"),allowance:text(data,"allowance"),resource:text(data,"resource"),assurance:assurance(data)};
}
export async function approve(summary: string, passkey = true): Promise<boolean> {
  const dialog=document.createElement("dialog"); dialog.innerHTML=`<form method="dialog"><h2>Owner approval</h2><p></p><button value="cancel">Cancel</button><button value="approve">${passkey?"Continue to passkey":"Apply changes"}</button></form>`;
  const p=dialog.querySelector("p");if(p)p.textContent=summary;
  document.body.append(dialog);dialog.showModal();debug("approvalShown");
  return new Promise(resolve=>dialog.addEventListener("close",()=>{const accepted=dialog.returnValue==="approve";debug(accepted?"approvalAccepted":"approvalCancelled");dialog.remove();resolve(accepted);},{once:true}));
}
function chainFields(p?:T.PaidClientPolicyInput):string {
  const profile=p?.chain.kind==="custom"?JSON.stringify({trust:p.chain.trust,validators:p.chain.validators,genesis_json:p.chain.genesis_json},null,2):"";
  return area("chainProfile","Custom chain profile JSON (empty selects devnet)",profile,false)+
    field("service","Configured service",p?.service)+field("method","Configured method",p?.method)+select("presentation","Fetch presentation",p?.presentation==="http"?[["http","HTTP"],["responses","Responses"]]:[["responses","Responses"],["http","HTTP"]])+
    field("fixedPrice","Price per result",String(p?.fixedPrice??10),"number");
}
function clientPolicy(data:FormData):T.PaidClientPolicyInput {
  const profile=text(data,"chainProfile");
  return {chain:profile?{...JSON.parse(profile),kind:"custom"}:{kind:"devnet"},service:text(data,"service"),method:text(data,"method"),presentation:text(data,"presentation")==="http"?"http":"responses",fixedPrice:number(data,"fixedPrice")};
}
function paidPolicyFields(resources:T.ResourceInput[]):string {
  const names=resources.filter(r=>r.resource.kind==="openAi").map((r):[string,string]=>[r.name,r.name]);
  const choices:Array<[string,string]>=[["http","HTTP route"]];
  if(names.length)choices.unshift(["responses","Shared Responses resource"]);
  const httpState=names.length?"hidden disabled":"";
  const f=(name:keyof T.PaidPolicyInput,label:string,fallback:number)=>field(name,label,String(fallback),"number");
  const l=(name:keyof T.PaidFetchLimitsInput,label:string,fallback:number)=>field(name,label,String(fallback),"number");
  const window=(name:"responseBlocks"|"filingBlocks"|"evidenceBlocks",label:string)=>field(name,label,"","number",false);
  return select("offerKind","Offer for",choices)+
    `<fieldset data-offer="responses" ${names.length?"":"hidden disabled"}>${select("resource","Shared resource",names)}</fieldset>`+
    `<fieldset data-offer="http" ${httpState}>${field("service","HTTP service")}${field("method","HTTP method")}</fieldset>`+
    area("chainProfile","Custom chain profile JSON (empty selects devnet)","",false)+field("fixedPrice","Price per result","10","number")+f("jobsPerChannel","Jobs per channel",10)+f("maxOpenOffers","Maximum open offers",16)+f("channelLifetimeBlocks","Channel lifetime (blocks)",10000)+
    `<fieldset><legend>Provider collateral</legend>${f("providerDeposit","Deposit per channel",0)}${f("providerViolationPenalty","Job violation penalty",0)}${f("providerUnderstatementPenalty","Understatement penalty",0)}${f("providerMissedTurnPenalty","Missed-turn penalty",0)}</fieldset>`+
    `<fieldset><legend>Client collateral</legend>${f("clientDeposit","Deposit per channel",0)}${f("clientUnderstatementPenalty","Understatement penalty",0)}${f("clientMissedTurnPenalty","Missed-turn penalty",0)}</fieldset>`+`<label><input name="redelegatePayout" type="checkbox" checked>Keep returned provider funds delegated to this node</label>`+
    `<fieldset data-offer="http" ${httpState}><legend>HTTP per-job limits</legend>${l("maxRequestBodyBytes","Maximum request bytes",65536)}${l("maxOutputBytes","Maximum output bytes",4194304)}${l("maxOutputEvents","Maximum output events",4096)}${l("maxSpoolBytes","Maximum buffered bytes",8388608)}${l("maxEncodedResultFrame","Maximum result frame bytes",4194304)}${l("maxEncodedPreparedInput","Maximum prepared input bytes",131072)}${l("executionTimeoutMs","Execution timeout (ms)",300000)}</fieldset>`+
    `<details><summary>Channel timing and credit</summary>${f("computeCreditLimit","Compute credit limit",40)}${f("deliveryCreditLimit","Delivery credit limit",40)}${f("admissionBlocks","Admission window (blocks)",300)}${f("dispatchBlocks","Dispatch window (blocks)",4)}${f("deliveryBlocks","Delivery window (blocks)",2996)}${f("graceBlocks","Payment grace (blocks)",600)}${f("minResponseWaitMs","Minimum response wait (ms)",7500)}${window("responseBlocks","Response window (blocks, blank for automatic)")}${window("filingBlocks","Filing window (blocks, blank for automatic)")}${window("evidenceBlocks","Evidence window (blocks, blank for automatic)")}</details>`;
}
export function paidPolicy(data:FormData):T.PaidPolicyInput {
  const blocks=(name:string)=>text(data,name)===""?null:number(data,name);
  const profile=text(data,"chainProfile");
  const target:T.PaidPolicyInput["target"]=text(data,"offerKind")==="responses"
    ? {kind:"responses",resource:text(data,"resource")}
    : {kind:"http",service:text(data,"service"),method:text(data,"method"),limits:{maxRequestBodyBytes:number(data,"maxRequestBodyBytes"),maxOutputEvents:number(data,"maxOutputEvents"),maxOutputBytes:number(data,"maxOutputBytes"),maxSpoolBytes:number(data,"maxSpoolBytes"),maxEncodedResultFrame:number(data,"maxEncodedResultFrame"),maxEncodedPreparedInput:number(data,"maxEncodedPreparedInput"),executionTimeoutMs:number(data,"executionTimeoutMs")}};
  return {chain:profile?{...JSON.parse(profile),kind:"custom"}:{kind:"devnet"},fixedPrice:number(data,"fixedPrice"),target,
    jobsPerChannel:number(data,"jobsPerChannel"),maxOpenOffers:number(data,"maxOpenOffers"),channelLifetimeBlocks:number(data,"channelLifetimeBlocks"),
    providerDeposit:number(data,"providerDeposit"),providerUnderstatementPenalty:number(data,"providerUnderstatementPenalty"),providerViolationPenalty:number(data,"providerViolationPenalty"),providerMissedTurnPenalty:number(data,"providerMissedTurnPenalty"),
    clientDeposit:number(data,"clientDeposit"),clientUnderstatementPenalty:number(data,"clientUnderstatementPenalty"),clientMissedTurnPenalty:number(data,"clientMissedTurnPenalty"),redelegatePayout:checked(data,"redelegatePayout"),
    computeCreditLimit:number(data,"computeCreditLimit"),deliveryCreditLimit:number(data,"deliveryCreditLimit"),admissionBlocks:number(data,"admissionBlocks"),dispatchBlocks:number(data,"dispatchBlocks"),deliveryBlocks:number(data,"deliveryBlocks"),graceBlocks:number(data,"graceBlocks"),
    minResponseWaitMs:number(data,"minResponseWaitMs"),responseBlocks:blocks("responseBlocks"),filingBlocks:blocks("filingBlocks"),evidenceBlocks:blocks("evidenceBlocks")};
}
export function paidFields(defaults:T.PaidAcceptanceInput,id="",saved?:T.PaidProviderInput):string {
  const limits=saved?.acceptance??defaults;
  const limit=(name:Exclude<keyof T.PaidAcceptanceInput,"maxFunding"|"allowUncoveredDeposit">,label:string)=>
    field(name,label,String(limits[name]),"number");
  return `<details ${saved?"open":""}><summary>Native Run providers and chain settings</summary><form id="paid-pool">`+
    field("id","Pool name",id)+field("provider","Provider address (ENROLLMENT_ID@NODE_ID)",saved?.provider)+
    `<button type="button" data-action="load-paid-provider">Load saved provider</button>`+
    area("addresses","Provider socket addresses",saved?.addresses.join("\n"),false)+select("assurance","Required assurance",assurances,saved?.assurance)+
    chainFields(saved?.policy)+field("timeoutSeconds","Request timeout (seconds)",String(saved?.timeoutSeconds??300),"number")+
    `<fieldset><legend>Buyer funding and collateral</legend>
    ${field("maxFunding","Maximum funding per channel (blank: the deposit limit plus 100 jobs at the quoted price; 0: no new funding)",String(limits.maxFunding??""),"number",false)}
    ${limit("maxDeposit","Maximum client deposit")}
    ${limit("maxMissPenalty","Maximum client missed-turn penalty")}
    ${limit("minProviderViolationPenalty","Minimum provider violation penalty")}
    <label><input name="allowUncoveredDeposit" type="checkbox" ${limits.allowUncoveredDeposit?"checked":""}>Accept a provider deposit that cannot cover simultaneous penalties</label></fieldset>
    <fieldset><legend>Buyer timing limits</legend>
    ${limit("maxHorizonBlocks","Maximum channel horizon (blocks)")}
    ${limit("maxPaymentBlocks","Maximum proposal-to-payment window (blocks)")}
    ${limit("maxCloseWindow","Maximum unilateral close window (blocks)")}
    ${limit("minFilingBlocks","Minimum filing window on a secured channel (blocks)")}
    ${limit("minResponseWaitMs","Minimum response wait (ms)")}</fieldset>
    <p>The first request asks the owner to approve exact channel funding. Each provider belongs to one pool.</p><button>Save provider settings</button></form></details>`;
}
export function paidProvider(data:FormData):T.PaidProviderInput {
  return {
    provider:text(data,"provider"),addresses:lines(data,"addresses"),assurance:assurance(data),
    timeoutSeconds:number(data,"timeoutSeconds"),policy:clientPolicy(data),
    acceptance:{
      maxFunding:text(data,"maxFunding")===""?null:number(data,"maxFunding"),
      maxDeposit:number(data,"maxDeposit"),maxMissPenalty:number(data,"maxMissPenalty"),
      minProviderViolationPenalty:number(data,"minProviderViolationPenalty"),allowUncoveredDeposit:checked(data,"allowUncoveredDeposit"),
      maxHorizonBlocks:number(data,"maxHorizonBlocks"),maxPaymentBlocks:number(data,"maxPaymentBlocks"),
      maxCloseWindow:number(data,"maxCloseWindow"),minFilingBlocks:number(data,"minFilingBlocks"),minResponseWaitMs:number(data,"minResponseWaitMs"),
    },
  };
}
export function paidServeFields(resources:T.ResourceInput[]):string {
  return `<h2>Paid Serve</h2><p>Start Serve with the matching Fetch resource, then approve its standing paid policy. The client pays and the provider performs the work. A provider deposit requires an owner-delegated coin of the exact amount with a deposit scope covering the offer. Penalties go to the counterparty up to the amount of the deposit.</p><form id="paid-serve">${paidPolicyFields(resources)}<button>Approve standing paid policy</button></form>`;
}
export function paidServe(data:FormData):T.PaidServeInput { return {policy:paidPolicy(data)}; }
