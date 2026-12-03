import type { AllowanceInput, ResourceInput, ResponsesLimitsInput } from "./types.ts";
import { area, checked, escapeHtml as e, field, lines, number, select, text } from "./forms.ts";

export function resourceForm(defaults: ResponsesLimitsInput, current?: ResourceInput): string {
  const responses = current?.resource.kind === "openAi" ? current.resource : undefined;
  const http = current?.resource.kind === "http" ? current.resource : undefined;
  const limits = responses?.limits ?? defaults;
  return `<form id="resource">
    ${field("name", "Resource name", current?.name)}${field("service", "Configured service", current?.service)}${field("method", "Configured method", current?.method)}
    ${select("kind", "Resource type", [["http", "HTTP(S)"], ["openAi", "Responses"]], current?.resource.kind)}
    <fieldset data-kind="openAi" ${responses ? "" : "hidden disabled"}>
      ${field("model", "Allowed model", responses?.model)}
      ${field("tokens", "Maximum output tokens (no more than the streamed events)", String(responses?.maxOutputTokens ?? 1024), "number")}
      ${field("bodyBytes", "Maximum request body bytes", String(limits.maxRequestBodyBytes), "number")}
      ${field("events", "Maximum streamed events", String(limits.maxOutputEvents), "number")}
      <label><input name="feeBearingTools" type="checkbox" ${responses?.allowFeeBearingTools ? "checked" : ""}>Allow fee-bearing built-in tools (image generation, code containers)</label>
    </fieldset>
    <fieldset data-kind="http" ${responses ? "hidden disabled" : ""}>
      ${field("origin", "Origin (https://host, or http://host:port for a host the endpoint allows over plain HTTP)", http?.origin)}
      <label><input name="accountBacked" type="checkbox" ${http?.accountBacked ? "checked" : ""}>This resource uses a provider account</label>
      ${area("paths", "Paths", http?.paths.join("\n") ?? "/")}
      ${field("methods", "HTTP methods", http?.methods.join(", ") ?? "GET")}
      ${field("bytes", "Maximum response bytes", String(http?.maxResponseBytes ?? 1048576), "number")}
      ${area("tlsRoots", "Optional trust roots for an https:// origin (base64 DER, one per line)", http?.tlsRoots.join("\n"), false)}
    </fieldset>
    <button>Save resource</button></form>`;
}

export function readResource(data: FormData): ResourceInput {
  const resource = text(data, "kind") === "openAi" ? {
    kind: "openAi" as const, model: text(data, "model"), maxOutputTokens: number(data, "tokens"),
    limits: {maxRequestBodyBytes: number(data, "bodyBytes"), maxOutputEvents: number(data, "events")},
    allowFeeBearingTools: checked(data, "feeBearingTools"),
  } : {
    kind: "http" as const, origin: text(data, "origin"), paths: lines(data, "paths"), methods: lines(data, "methods"),
    accountBacked: checked(data, "accountBacked"), maxResponseBytes: number(data, "bytes"), tlsRoots: lines(data, "tlsRoots"),
  };
  return {name: text(data, "name"), service: text(data, "service"), method: text(data, "method"), resource};
}

export function resourceSummary(input: ResourceInput): string {
  const r = input.resource;
  const route = `${e(input.service)}/${e(input.method)}`;
  return r.kind === "http" ? `${route} · ${e(r.origin)}${r.origin.startsWith("http://") ? " · plain HTTP, no TLS" : ""}` :
    `${route} · ${e(r.model)} · ${r.maxOutputTokens} output tokens · ${r.limits.maxRequestBodyBytes} request bytes · ${r.limits.maxOutputEvents} streamed events${r.allowFeeBearingTools ? " · fee-bearing tools allowed" : ""}`;
}

export function shareResource(input: ResourceInput, index: number): string {
  // A metered (Responses) share always carries a daily input-token quota,
  // charged after each request from the reported usage.
  const tokens = input.resource.kind === "openAi"
    ? `<label>Input tokens per day<input name="tokens-${index}" type="number" value="1000000" required disabled></label>`
    : "";
  return `<fieldset><legend><label><input name="resources" data-quota="quota-${index}" data-tokens="tokens-${index}" type="checkbox" value="${e(input.name)}">${e(input.name)}</label></legend>
    <p>${resourceSummary(input)}</p>
    <label>Requests per day<input name="quota-${index}" type="number" value="100" required disabled></label>${tokens}</fieldset>`;
}

export function shareAllowances(data: FormData, resources: ResourceInput[]): AllowanceInput[] {
  const selected = new Set(data.getAll("resources").map(String));
  const concurrency = number(data, "concurrency");
  return resources.flatMap((r, i) => selected.has(r.name) ? [{
    resource: r.name, requestsPerDay: number(data, `quota-${i}`),
    inputTokensPerDay: r.resource.kind === "openAi" ? number(data, `tokens-${i}`) : null, maxInFlight: concurrency,
  }] : []);
}

export function updateResourceFields(event: Event): void {
  const input = event.target as HTMLInputElement | HTMLSelectElement;
  if (input.form?.id === "resource" && input.name === "kind") {
    for (const fields of input.form.querySelectorAll<HTMLFieldSetElement>("fieldset[data-kind]")) {
      fields.disabled = fields.hidden = fields.dataset.kind !== input.value;
    }
  } else if (input.form?.id === "share" && input instanceof HTMLInputElement && input.dataset.quota) {
    for (const name of [input.dataset.quota, input.dataset.tokens ?? ""]) {
      const field = input.form.elements.namedItem(name);
      if (field instanceof HTMLInputElement) field.disabled = !input.checked;
    }
  }
}
