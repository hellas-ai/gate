import "./style.css";
import { readResource, resourceForm, resourceSummary, shareAllowances, shareResource, updateResourceFields } from "./resources.ts";
import { api, debug } from "./api.ts";
import type * as T from "./types.ts";
import { escapeHtml as e, field, area, select, text, lines, number, optionalNumber, checked, requestId, periodPicker, period, targetFields, client, approve, paidFields, paidProvider, paidServeFields, paidServe, id } from "./forms.ts";
const element=document.querySelector<HTMLDivElement>("#app");if(!element)throw new Error("missing app");const root=element;
root.innerHTML='<main><h1>Hellas Gate</h1><p id="error" role="alert">Connecting to local authority…</p><button data-action="retry">Retry connection</button></main>';
type View="run"|"serve"|"contacts"|"gateway"|"history"|"settings";
let view:View="settings";
let status:T.AppStatus|null=null;
let provider:T.ProviderView;
let loadedPaidProvider: {id:string,input:T.PaidProviderInput}|undefined;
let output="";let activeRun="";let setupPending=false;
function error(value:unknown):void {debug("uiError");const message=value&&typeof value==="object"&&"message" in value?value.message:value;let node=document.querySelector("#error");if(!node){node=document.createElement("p");node.id="error";node.setAttribute("role","alert");root.append(node);}node.textContent=String(message);}
function message(value:string):void {const node=document.querySelector("#message");if(node)node.textContent=value;}
function secret(value:string,title:string):void {const dialog=document.createElement("dialog");dialog.innerHTML=`<h2>${e(title)}</h2><p>Copy this handoff through a private channel. It is not saved in browser storage.</p><textarea readonly></textarea><form method="dialog"><button>Close</button></form>`;const node=dialog.querySelector("textarea");if(node)node.value=value;document.body.append(dialog);dialog.addEventListener("close",()=>dialog.remove(),{once:true});dialog.showModal();}
async function render():Promise<void>{
  status=await api.status();const initialized=status.identity.initialized;
  if(!initialized&&view!=="history")view="settings";
  root.innerHTML=`<div class="shell"><aside><div class="brand"><span class="mark">Η</span><div>Hellas<small>Gate</small></div></div><nav>${(["run","serve","contacts","gateway","history","settings"] as View[]).map(v=>`<button data-view="${v}" ${!initialized&&v!=="settings"&&v!=="history"?"disabled":""}>${v[0]?.toUpperCase()}${v.slice(1)}</button>`).join("")}</nav><p id="rail-status">Serve ${e(status.provider.state)} · Gateway ${e(status.gateway.state)}</p></aside><main><p id="error" role="alert"></p><p id="message" role="status"></p><div id="content"></div></main></div>`;
  const content=document.querySelector("#content");if(!content)return;
  switch(view){
    case "settings":{
      const i=status.identity;
      const showCLI=globalThis.navigator?.platform.startsWith("Mac") && (initialized || (!i.journalError && !i.recoveryAvailable));
      content.innerHTML=settings()+(showCLI
        ? '<h2>Command-line tool</h2><p>If running from a disk image, copy Gate to Applications and reopen it there first. The link at <code>~/.local/bin/hellas</code> points to this app. Add <code>~/.local/bin</code> to your PATH to run <code>hellas</code> by name.</p><button data-action="install-cli">Install command-line tool</button>'
        : "");
      break;
    }
    case "history":content.innerHTML=historyView(await api.history());break;
    case "serve":provider=await api.provider();content.innerHTML=serve();break;
    case "contacts":provider=await api.provider();content.innerHTML=contactsView(await api.contacts(),await api.shares(),await api.accesses());break;
    case "run":content.innerHTML=run(await api.accesses(),await api.paidAcceptanceDefaults());break;
    case "gateway":content.innerHTML=gateway(await api.accesses(),await api.gatewayKeys(),await api.paidAcceptanceDefaults());break;
  }
  updateFunding();
}
function settings():string{
  if(!status)return "";const i=status.identity;
  if(!i.initialized&&i.journalError)return `<h1>Gate could not open</h1><p>${e(i.detail)}</p><button data-action="retry-open">Retry opening existing data</button>`;
  if(!i.initialized&&i.recoveryAvailable)return `<h1>Gate could not open</h1><p>${e(i.detail)}</p>${transportSettings()}<button data-action="retry-open">Retry existing identity and local control</button><p>Offline owner recovery uses the existing owner passkey, advances authority generation and invalidates existing credentials. Reissue device access afterwards.</p><button data-action="recover-owner">Approve offline owner recovery</button>`;
  if(!i.initialized)return `<h1>Set up Gate</h1><p>${e(i.detail)}</p><form id="initialize">${field("name","Your name")}<label><input name="software" type="checkbox">Use a software identity for development instead of a system passkey.</label><button>Create identity</button></form>`;
  return `<h1>Settings</h1><p>${e(i.detail)}</p><dl><dt>Person fingerprint</dt><dd>${e(i.fingerprint)}</dd><dt>Principal</dt><dd>${e(i.principal)}</dd><dt>This device's node key</dt><dd>${e(i.nodeKey)}</dd><dt>Transport</dt><dd>${e(i.transportId)}</dd><dt>Authority / generation</dt><dd>${e(i.authority)} / ${i.generation}</dd><dt>Provider address</dt><dd>${e(i.providerAddress)}</dd><dt>Provider assurance</dt><dd>${e(i.attestation)}</dd><dt>Local control</dt><dd>${e(status.socketPath)} (pinned TLS and device credential required)</dd><dt>Version</dt><dd>${e(status.version)}</dd></dl>${i.contactCard?`<label>Signed person contact card<textarea readonly>${e(i.contactCard)}</textarea></label><p>Share the card and confirm the device node key separately. The card identifies a person.</p>`:`<p>Create a signed contact card when you want to share your identity with someone. This requires one owner approval.</p><button data-action="export-contact-card">Create contact card</button>`}${transportSettings()}<h2>CLI device access</h2><form id="admin-access">${requestId()}${field("label","CLI device label")}${field("holder","Confirmed CLI device node key")}${periodPicker()}<button>Approve device-bound administrative credential</button></form><h2>Apply desired settings</h2><p>Import typed settings. Omitted secrets keep their current values only when the backend settings are unchanged. Review every operation before applying. Applied operations remain committed if a later one fails.</p><form id="desired"><label>Desired settings document<input name="document" type="file" accept=".json,application/json" required></label><button>Preview changes</button></form><pre id="apply-report"></pre><p>System passkeys use macOS verification prompts.</p>`;
}
function transportSettings():string {return `<h2>Host UDP port</h2><p>Active sockets: ${e(status?.boundAddresses?.join(", ")||"not bound")}. Start Serve to edit its port. Saving applies immediately.</p><form id="listen-port">${field("port","Port (0 selects automatically)",String(status?.listenPort??0),"number")}<button ${status?.listenPort===null?"disabled":""}>Apply port</button></form><button data-action="restart">Drain and restart Gate</button>`;}
let signInPending=false;
let deviceLogin:{service:string;method:string;code:string}|null=null;
function serve():string{
  const upstreams=provider.upstreams.map(u=>`<article><h3>${e(u.service)} / ${e(u.method)}</h3><p>${e(u.hosts.join(", "))}</p>${u.plainHttpHosts.length?`<p>Plain HTTP (no TLS): ${e(u.plainHttpHosts.join(", "))}</p>`:""}${u.keys.map(k=>`<p>${e(k.header)}: ${e(k.methods.join(", "))} ${e(k.origins.join(", "))} · ${e(k.paths.join(", "))}</p>`).join("")}<button data-action="remove-endpoint" data-service="${e(u.service)}" data-method="${e(u.method)}">Remove endpoint</button></article>`).join("");
  return `<h1>Serve</h1><p>${e(status?.provider.state)} · ${e(status?.provider.detail)}</p><button data-action="bind-apple">Bind Apple App Attest provider</button><button data-action="bind-software">Bind software provider (development, non-private)</button><button data-action="provider-start">Start</button><button data-action="provider-stop">Stop and drain</button><p>Provider address: ${e(status?.identity.providerAddress||"bind a provider first")}</p><p>Configuration revision ${provider.revision}</p>${upstreams}
  <details ${deviceLogin?"open":""}><summary>ChatGPT / Codex subscription</summary>
  ${deviceLogin?`<form id="subscription-finish"><p>Open <strong>https://auth.openai.com/codex/device</strong> in your browser and enter <strong>${e(deviceLogin.code)}</strong> to authorize ${e(deviceLogin.service)} / ${e(deviceLogin.method)}.</p><button>Finish sign-in</button></form>`:""}
  <form id="subscription-login">${field("service","Service","codex")}${field("method","Method","responses")}<button>Start device sign-in</button><button name="forget" value="1">Forget saved account</button></form></details>
  <details><summary>OpenAI Responses backend</summary><form id="openai-backend">${field("service","Service","openai")}${field("method","Method","responses")}${field("secret","API key (leave empty to keep the current key)","","password",false)}<button>Approve backend</button></form></details>
  <details><summary>Add or change HTTP backend</summary><form id="endpoint">${field("service","Service")}${field("method","Method")}${area("hosts","Exact allowed DNS hosts") }${area("plainHttpHosts","Hosts allowed over plain HTTP, without TLS (normally none; each must be listed above)","",false)}<label><input name="private" type="checkbox">Explicitly permit private network addresses</label>${area("keys","Credential scopes (JSON array)","[]")}<p>Each scope has origins, paths, methods, header and secret. Supply the full header value, including Bearer when needed. Scopes must not overlap. This replaces the backend’s scopes; supply every secret when changing its settings. Keys are write-only.</p><button>Approve endpoint</button></form></details>
  <details open id="resource-editor"><summary>Configure resource</summary>${resourceForm(provider.defaultResponseLimits,provider.defaultMaxOutputTokens)}</details>
  <h2>Resources</h2>${provider.resources.map(r=>`<article><h3>${e(r.name)}</h3><p>${resourceSummary(r)}</p><button data-action="edit-resource" data-id="${e(r.name)}">Edit resource</button></article>`).join("")}${paidServeFields(provider.resources)}`;
}
function contactsView(contacts:T.ContactView[],shares:T.ShareView[],access:T.AccessView[]):string{
  return `<h1>Contacts and access</h1><form id="contact">${area("encoded","Recipient’s hellas-contact: string","",false)}<details><summary>Enter card and device key separately</summary>${area("card","Signed contact card","",false)}${field("holder","Recipient device node key","","text",false)}<label><input name="confirm" type="checkbox">I verified the person’s fingerprint and their device key with them.</label></details>${field("label","Local label","","text",false)}<button>Review and add contact</button></form>
  ${contacts.map(c=>`<p>${e(c.label||c.name)} · ${e(c.fingerprint)} · ${c.devices.length} confirmed device(s)</p>`).join("")}
  <h2>Share selected upstreams</h2><p>Each unverified job can use up to one context window.</p><form id="share">${requestId()}${select("contact","Verified person",contacts.map(c=>[c.id,`${c.label||c.name} · ${c.fingerprint}`]))}${select("holder","Confirmed recipient device",contacts.flatMap(c=>c.devices.map(d=>[d,`${c.label||c.name}: ${d}`] as [string,string])))}${field("label","Share label")}${periodPicker()}${provider.resources.map((resource,i)=>shareResource(resource,i,provider.meteredResources.includes(resource.name))).join("")}${field("concurrency","Jobs at once (1 to 16)","8","number")}<button>Approve device credential and sharing grant</button></form>
  <h2>Issued shares</h2>${shares.map(s=>`<article><p>${e(s.label)} · ${e(s.contact)} · device ${e(s.holder)}</p><p>Expires ${new Date(s.expires).toLocaleString()} · credential ${e(s.credential)}</p><button data-action="export-access" data-id="${e(s.id)}">Reconcile and export bundle</button><button data-action="revoke-share" data-id="${e(s.id)}">Revoke grant and credential</button>${s.allowances.map(a=>`<p>${e(a)} <button data-action="pause" data-id="${e(a)}">Pause</button><button data-action="resume" data-id="${e(a)}">Resume</button><button data-action="quota" data-id="${e(a)}">Edit quota</button></p>`).join("")}</article>`).join("")}
  <div id="quota-edit"></div><h2>Import access</h2><form id="access">${area("bundle","AccessBundle v2") }<p>Import checks this person and device.</p><button>Import into vault</button></form>${access.map(a=>`<p>${e(a.label||a.id)} · expires ${new Date(a.expires).toLocaleString()} · allowances ${e(a.allowances.join(", "))}</p>`).join("")}`;
}
function run(access:T.AccessView[],defaults:T.PaidAcceptanceInput):string {return `<h1>Run Fetch</h1><form id="run">${targetFields(access)}${area("input","Request JSON (actual Fetch content)",'{"model":"your-model","input":"Hello","max_output_tokens":64,"store":false}')}<button>Run</button><button type="button" data-action="cancel">Cancel</button></form><pre id="output">${e(output)}</pre>${paidFields(defaults,loadedPaidProvider?.id,loadedPaidProvider?.input)}`;}
function gateway(access:T.AccessView[],keys:T.GatewayKeyView[],defaults:T.PaidAcceptanceInput):string{return `<h1>Gateway</h1><p>${e(status?.gateway.state)} · ${e(status?.gateway.detail)}</p><button data-action="gateway-address">Show listener address</button><button data-action="gateway-stop">Stop and drain</button><form id="gateway">${targetFields(access)}${select("mode","Presentation",[["responses","Responses"],["http","HTTP"]])}${field("port","Loopback port (0 selects a free port)","0","number")}<label><input name="zdr" type="checkbox" checked>Zero data retention (no request archive)</label><fieldset><legend>HTTP route</legend>${field("path","Local path","/proxy","text",false)}${field("httpMethod","Method","POST","text",false)}${field("url","Upstream HTTP(S) URL","","text",false)}${field("bytes","Response byte ceiling","1048576","number")}</fieldset><button>Apply and start gateway</button></form><h2>Named gateway keys</h2><form id="gateway-key">${requestId()}${field("label","Key name")}${periodPicker()}<button>Issue gateway.invoke-only key</button></form>${keys.map(k=>`<article><p>${e(k.label)} · ${e(k.id)} · expires ${new Date(k.expires).toLocaleString()} · ${e(k.state)}</p>${k.state==="pending"?`<button data-action="reconcile-key" data-id="${e(k.id)}" data-label="${e(k.label)}" data-expires="${k.expires}">Reconcile prepared key</button><button data-action="revoke-key" data-id="${e(k.id)}" data-pending="true">Cancel preparation</button>`:k.state==="active"?`<button data-action="revoke-key" data-id="${e(k.id)}">Revoke</button><button data-action="rotate-key" data-id="${e(k.id)}" data-label="${e(k.label)}">Rotate (new 1 week key; revoke old)</button>`:`<button data-action="revoke-key" data-id="${e(k.id)}">Finish retirement / clear retained secret</button>`}</article>`).join("")}${paidFields(defaults,loadedPaidProvider?.id,loadedPaidProvider?.input)}`;}
function historyView(entries:T.HistoryEntry[]):string{return `<h1>History</h1><button data-action="clear-history">Clear history</button>${entries.map(h=>`<article><strong>${e(h.status)}</strong><pre>${e(h.request)}</pre><pre>${e(h.result)}</pre><p>${e(h.verification||h.error)}</p><button data-action="delete-history" data-id="${e(h.id)}">Delete</button></article>`).join("")}`;}
function updateFunding(): void {
  for (const form of root.querySelectorAll<HTMLFormElement>("#run,#gateway")) {
    const paid = form.querySelector<HTMLSelectElement>('[name="funding"]')!.value === "paid";
    for (const name of ["accessId", "allowance", "resource", "assurance"]) {
      const input = form.querySelector<HTMLInputElement | HTMLSelectElement>(`[name="${name}"]`)!;
      input.disabled = paid;
      input.required = !paid;
      if (name === "assurance") input.closest("label")!.hidden = paid;
    }
    for (const name of ["poolId", "provider", "service", "method"]) {
      const input = form.querySelector<HTMLInputElement>(`[name="${name}"]`)!;
      input.disabled = !paid;
      input.required = paid;
    }
  }
}
root.addEventListener("change",event=>{
  updateFunding();
  updateResourceFields(event);
});
root.addEventListener("click",event=>{const button=(event.target as Element).closest<HTMLButtonElement>("button");if(!button)return;if(button.form?.id==="initialize")debug("setupClicked");if(button.dataset.view){view=button.dataset.view as View;void render().catch(error);return;}if(button.dataset.action)void action(button).catch(error);});
async function action(button:HTMLButtonElement):Promise<void>{
  const action=button.dataset.action;const record=button.dataset.id??"";
  if(action==="load-paid-provider" && button.form){
    const data=new FormData(button.form),id=text(data,"id");
    const input=await api.paidProvider(id,text(data,"provider"));
    loadedPaidProvider={id,input};
    await render();return;
  }
  if(action==="install-cli"){
    if(button.disabled)return;
    button.disabled=true;
    message("");
    const alert=document.querySelector("#error");if(alert)alert.textContent="";
    try{message(`Command-line tool installed at ${await api.installCommandLineTool()}.`);}
    finally{button.disabled=false;}
    return;
  }
  if(action==="export-contact-card"){if(button.disabled)return;button.disabled=true;try{if(!await approve("Sign a contact card containing your identity and display name for sharing. This grants no access."))return;button.textContent="Waiting for owner approval…";await api.exportContactCard();}finally{button.disabled=false;button.textContent="Create contact card";}}
  else if(action==="retry-open")await api.retryOpen();
  else if(action==="restart"){if(!await approve("Drain the host and accepted Run work, then restart Gate with the saved UDP port.",false))return;await api.restart();return;}
  else if(action==="retry"){await render();return;}
  else if(action==="recover-owner"){if(!await approve("Recover this node using its owner passkey. Advance authority generation, invalidate old credentials and create new local administration/listener credentials. Existing contact devices need explicit reissue."))return;await api.recoverOwner();}
  else if(action==="cancel"){if(activeRun)await api.cancel(activeRun);return;}
  if(action==="bind-apple"||action==="bind-software"){const software=action==="bind-software";if(!await approve(`Bind this node as ${software?"an explicitly non-private software provider":"an Apple App Attest provider"}. The owner passkey approves the binding.`))return;await api.bindProvider(software);}
  else if(action==="provider-start")await api.setProvider(true);
  else if(action==="provider-stop")await api.setProvider(false);
  else if(action==="edit-resource"){
    const selected=provider.resources.find(r=>r.name===record);
    const editor=root.querySelector<HTMLDetailsElement>("#resource-editor");
    const form=editor?.querySelector("form");
    if(selected && editor && form){form.outerHTML=resourceForm(provider.defaultResponseLimits,provider.defaultMaxOutputTokens,selected);editor.open=true;editor.scrollIntoView();}
    return;
  }
  else if(action==="remove-endpoint"){if(!await approve(`Remove ${button.dataset.service}/${button.dataset.method} from the provider configuration? To remove a saved subscription login, choose Forget saved account.`))return;await api.configureProvider(provider.revision,{kind:"removeEndpoint",service:button.dataset.service??"",method:button.dataset.method??""});}
  else if(action==="export-access"){if(!await approve(`Reconcile the exact prepared credential for share ${record} and export its device-bound access bundle.`))return;secret(await api.exportAccess(record),"Device access bundle");return;}
  else if(action==="revoke-share"){if(!await approve(`Revoke share ${record}, including its grant and device credential. Running work will observe revocation.`))return;await api.revokeShare(record);}
  else if(action==="pause"||action==="resume")await api.pauseAllowance(record,action==="pause");
  else if(action==="quota"){const quota=await api.quota(record);const node=root.querySelector("#quota-edit");if(node){node.innerHTML=`<h2>Edit allowance quota</h2><p>Allowance ${e(record)}, budget revision ${quota.revision}</p><form id="quota"><input type="hidden" name="allowance" value="${e(record)}"><input type="hidden" name="revision" value="${quota.revision}">${field("requests","Requests per day",String(quota.requestsPerDay??""),"number")}${quota.inputTokensPerDay===null?"":field("tokens","Uncached input tokens per day",String(quota.inputTokensPerDay),"number")+field("cached","Cached input tokens per day (prompt-cache hits; most of a coding agent's input)",String(quota.cachedInputTokensPerDay??""),"number")}${field("concurrency","Jobs at once (1 to 16)",String(quota.maxInFlight),"number")}<button>Save quota</button></form>`;node.scrollIntoView();}return;}
  else if(action==="gateway-stop")await api.setGateway(false);
  else if(action==="gateway-address"){message(await api.gatewayAddress());return;}
  else if(action==="reconcile-key"){if(!await approve(`Complete issuance of prepared gateway key ${button.dataset.label}, ID ${record}, with its original expiry ${new Date(Number(button.dataset.expires)).toLocaleString()}. Reuse its exact credential.`))return;const [key,bearer]=await api.reconcileGatewayKey(record);secret(bearer,`Gateway key ${key.id}, expires ${new Date(key.expires).toLocaleString()}`);}
  else if(action==="revoke-key"){if(!await approve(button.dataset.pending?`Cancel preparation ${record} without issuing its credential. Revoke any partial access and clear its saved secret.`:`Retire gateway key ${record}. Revoke access for future requests and clear its saved secret.`))return;await api.revokeGatewayKey(record);}
  else if(action==="rotate-key"){if(!await approve(`Issue a new 1 week gateway.invoke key named ${button.dataset.label}, then revoke old key ${record}.`))return;const [key,bearer]=await api.rotateGatewayKey(record,{requestId:id(),label:button.dataset.label??"Rotated key",period:"week"});secret(bearer,`Rotated gateway key ${key.id}`);}
  else if(action==="delete-history")await api.deleteHistory(record);
  else if(action==="clear-history")await api.clearHistory();
  await render();
}
root.addEventListener("invalid",event=>{
  const input=event.target as HTMLInputElement;
  if(input.form?.id==="initialize") { debug("setupInvalid"); error("Enter your name to create an identity."); }
},true);
root.addEventListener("submit",event=>{const form=event.target as HTMLFormElement;if(!form.id)return;event.preventDefault();if(form.id==="initialize"){if(setupPending)return;setupPending=true;const button=form.querySelector<HTMLButtonElement>("button[type=submit],button:not([type])");if(button){button.disabled=true;button.textContent="Setting up identity…";}void submit(form).catch(error).finally(()=>{setupPending=false;if(button){button.disabled=false;button.textContent="Create identity";}});return;}
  if(form.id==="subscription-login" || form.id==="subscription-finish"){
    if(signInPending)return;
    signInPending=true;
    void submit(form,event.submitter).catch(error).finally(()=>{signInPending=false;});
    return;
  }
  void submit(form,event.submitter).catch(error);
});
async function submit(form:HTMLFormElement, submitter?: HTMLElement|null):Promise<void>{
  const data=new FormData(form);const operation=form.id;
  if(operation==="initialize"){debug("setupSubmitted");const software=data.has("software");if(!await approve(`Create ${software?"development software":"system passkey"} owner ${text(data,"name")} and initialize this node. ${software?"Software assertions claim user presence only.":"macOS will create a passkey, then request one owner approval to initialize this node. A contact card can be signed later when you choose to share it."}`))return;if(!software)debug("nativeRequested");await (software?api.initializeSoftware:api.initializeNative)(text(data,"name"));if(!software)debug("nativeSucceeded");}
  else if(operation==="desired"){
    const file=data.get("document");if(!(file instanceof File)||file.size>4*1024*1024)throw new Error("Choose a settings document no larger than 4 MiB");
    const preview=await api.previewApply(JSON.parse(await file.text(),(_key,value:unknown)=>{if(typeof value==="number"&&!Number.isSafeInteger(value))throw new Error("Settings require exact integer values within the supported numeric range");return value;}) as T.DesiredState);
    if(!await approve(`Apply these operations at provider revision ${preview.providerRevision}:\n${preview.steps.join("\n")}\n${preview.requiresPasskey?"One owner passkey session will authorize sensitive operations.":"These operations use this device's scoped daily credential."}`,preview.requiresPasskey)){await api.discardApply(preview.id);return;}
    const report=await api.applyDocument(preview.id);await render();const node=root.querySelector("#apply-report");if(node)node.textContent=[`Applied (${report.applied.length})`,...report.applied,`Unapplied (${report.unapplied.length})`,...report.unapplied,`Outcome uncertain (${report.uncertain.length})`,...report.uncertain,report.error??"All listed operations completed",`Provider revision ${report.providerRevision}; authority revision ${report.authorityRevision??"unavailable"}`].join("\n");return;
  }
  else if(operation==="quota")await api.setQuota({allowance:text(data,"allowance"),expectedRevision:number(data,"revision"),requestsPerDay:number(data,"requests"),inputTokensPerDay:optionalNumber(data,"tokens"),cachedInputTokensPerDay:optionalNumber(data,"cached"),maxInFlight:number(data,"concurrency")});
  else if(operation==="admin-access"){if(!await approve(`Issue currently mounted administration capabilities to CLI device ${text(data,"label")}, holder ${text(data,"holder")}, lifetime ${period(data)}. Sensitive operations still require this owner passkey.`))return;secret(JSON.stringify(await api.issueAdminAccess({requestId:text(data,"requestId"),label:text(data,"label"),holder:text(data,"holder"),period:period(data)}),null,2),"CLI credential and independent TLS pin");}
  else if(operation==="endpoint"){const plain=lines(data,"plainHttpHosts");if(!await approve(`Add/change endpoint ${text(data,"service")}/${text(data,"method")} with exact hosts ${lines(data,"hosts").join(", ")}. ${plain.length?`Plain HTTP, readable and alterable on the network, to: ${plain.join(", ")}.`:"HTTPS only."}`))return;await api.configureProvider(provider.revision,{kind:"endpoint",service:text(data,"service"),method:text(data,"method"),hosts:lines(data,"hosts"),plainHttpHosts:plain,allowPrivateAddresses:checked(data,"private"),keys:JSON.parse(text(data,"keys"))});}
  else if(operation==="subscription-login"){
    const service=text(data,"service"),method=text(data,"method");
    if(submitter instanceof HTMLButtonElement && submitter.name==="forget"){
      if(!await approve(`Forget the saved subscription for ${service}/${method}? Future requests on this route will require sign-in.`))return;
      await api.forgetCodexLogin(service,method);
      deviceLogin=null;
    } else {
      deviceLogin={service,method,code:await api.beginCodexLogin(service,method)};
    }
  }
  else if(operation==="subscription-finish"){
    if(!deviceLogin)return;
    const {service,method,code}=deviceLogin;
    if(!await approve(`Connect the authorized subscription to ${service}/${method} on this node.`))return;
    try {
      if(!await api.finishCodexLogin(provider.revision,service,method,code)){
        message("Waiting for authorization in your browser.");
        return;
      }
    } catch(cause) {
      // The single-use exchange may already have succeeded before route setup failed.
      deviceLogin=null;
      document.querySelector("#subscription-finish")?.remove();
      message("Start device sign-in again with a new code.");
      throw cause;
    }
    deviceLogin=null;
  }
  else if(operation==="openai-backend"){if(!await approve("Configure this Responses backend and its write-only API key."))return;await api.configureProvider(provider.revision,{kind:"openAi",service:text(data,"service"),method:text(data,"method"),secret:text(data,"secret")||null});}
  else if(operation==="resource")await api.resource(provider.revision,readResource(data));
  else if(operation==="contact"){
    const encoded=text(data,"encoded"),card=text(data,"card"),holder=text(data,"holder");
    const label=text(data,"label");
    if(encoded){
      if(card||holder)throw new Error("Use either the contact string or the separate card and device key.");
      const [input,fingerprint]=await api.previewEncodedContact(encoded);
      if(!await approve(`Add this contact only after verifying both values with the recipient.\n\nPerson fingerprint: ${fingerprint}\nDevice key: ${input.holder}`,false))return;
      await api.addContact({...input,label,confirmedHolder:true});
    } else {
      if(!card||!holder)throw new Error("Paste a hellas-contact: string or enter both the card and device key.");
      await api.addContact({card,holder,label,confirmedHolder:checked(data,"confirm")});
    }
  }
  else if(operation==="share"){
    const allowances=shareAllowances(data,provider.resources,provider.meteredResources);
    if(!allowances.length)throw new Error("Select at least one upstream");
    const quotas=allowances.map(a=>`${a.resource} (${a.requestsPerDay} requests/day${a.inputTokensPerDay===null?"":`, ${a.inputTokensPerDay} uncached and ${a.cachedInputTokensPerDay} cached input tokens/day`})`).join(", ");
    if(!await approve(`Issue one device credential to person ${text(data,"contact")}, holder ${text(data,"holder")}, for ${quotas}, lifetime ${period(data)}.`))return;
    await api.share({requestId:text(data,"requestId"),contact:text(data,"contact"),holder:text(data,"holder"),allowances,period:period(data),label:text(data,"label")});
  }
  else if(operation==="access")await api.importAccess(text(data,"bundle"));
  else if(operation==="gateway-key"){if(!await approve(`Issue gateway.invoke-only key ${text(data,"label")} for ${period(data)}.`))return;const [key,bearer]=await api.issueGatewayKey({requestId:text(data,"requestId"),label:text(data,"label"),period:period(data)});secret(bearer,`Gateway key ${key.id}, expires ${new Date(key.expires).toLocaleString()}`);}
  else if(operation==="gateway"){if(!await approve("Enable Gateway using a listener credential scoped only to gateway.invoke. One owner approval provisions its access if needed."))return;const httpRoutes:T.HttpRouteInput[]=text(data,"mode")==="http"?[{path:text(data,"path"),method:text(data,"httpMethod"),url:text(data,"url"),maxResponseBytes:number(data,"bytes"),tlsRoots:[]}]:[];await api.setGateway(true,{client:client(data),httpRoutes,port:number(data,"port"),zdr:checked(data,"zdr")});}
  else if(operation==="listen-port")await api.saveListenPort(number(data,"port")||null);
  else if(operation==="paid-serve"){
    const input=paidServe(data),p=input.policy;
    const terms=`shared resource ${p.resource} on its configured terms`;
    if(!await approve(`Approve automatic paid offers for ${terms}: price ${p.fixedPrice}, ${p.jobsPerChannel} jobs per channel, up to ${p.maxOpenOffers} open offers and a lifetime of ${p.channelLifetimeBlocks} blocks. Client deposit ${p.clientDeposit}, with penalties of ${p.clientUnderstatementPenalty} for understatement and ${p.clientMissedTurnPenalty} for a missed turn. Provider deposit ${p.providerDeposit}, with penalties of ${p.providerUnderstatementPenalty} for understatement, ${p.providerViolationPenalty} for a violation and ${p.providerMissedTurnPenalty} for a missed turn. Penalties pay the counterparty. Returned provider funds ${p.redelegatePayout?"stay delegated":"return undelegated"}. Existing channels retain their signed terms.`))return;
    await api.configurePaidServe(provider.revision,input);
  }
  else if(operation==="paid-pool"){
    const id=text(data,"id"),input=paidProvider(data);
    await api.savePaidProvider(id,input);
    loadedPaidProvider={id,input};
  }
  else if(operation==="run"){
    output="";await api.run({kind:"fetch",input:String(data.get("input")??""),client:client(data)},event=>{
      if(event.type==="started")activeRun=event.data.runId;
      else if(event.type==="output")output+=event.data.text+"\n";
      else if(event.type==="verification")output+="Verified: "+event.data.summary+"\n";
      else if(event.type==="failed")output+="Failed: "+event.data.message+"\n";
      else if(event.type==="cancelled")output+="Cancelled; accepted work is settled by the SDK.\n";
      if(event.type==="finished"||event.type==="failed"||event.type==="cancelled")activeRun="";
      const node=document.querySelector("#output");if(node)node.textContent=output;
    });return;
  }
  await render();message("Saved");
}
void render().catch(error);
setInterval(()=>{void api.status().then(value=>{status=value;const node=document.querySelector("#rail-status");if(node)node.textContent=`Serve ${value.provider.state} · Gateway ${value.gateway.state}`;}).catch(error);},5000);
