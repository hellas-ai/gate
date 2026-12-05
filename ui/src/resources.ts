import type { AllowanceInput, ProviderView, ResourceInput } from "./types.ts";
import { area, checked, escapeHtml as e, field, lines, number, select, text } from "./forms.ts";

export function resourceForm(provider: ProviderView, current?: ResourceInput): string {
  const { upstreams, defaultResponseLimits: defaults, defaultMaxOutputTokens: defaultCap } = provider;
  const routes = upstreams.map(upstream => ({
    value: JSON.stringify([upstream.service, upstream.method, upstream.responses]),
    label: `${upstream.service} / ${upstream.method} (${upstream.responses ? "Responses" : "HTTP(S)"})`,
  }));
  if (!routes.length) return "<p>Configure an upstream to add a resource.</p>";
  const selected = current
    ? routes[upstreams.findIndex(upstream => upstream.service === current.service && upstream.method === current.method)]
    : routes[0];
  const kind = current?.resource.kind ?? (upstreams[0]?.responses ? "openAi" : "http");
  const responses = current?.resource.kind === "openAi" ? current.resource : undefined;
  const http = current?.resource.kind === "http" ? current.resource : undefined;
  const limits = responses?.limits ?? defaults;
  return `<form id="resource">
    ${field("name", "Resource name", current?.name)}
    ${select("upstream", "Configured upstream", routes.map(({value, label}) => [value, label]), selected?.value)}
    ${select("kind", "Resource type", [["http", "HTTP(S)"], ["openAi", "Responses"]], kind)}
    <fieldset data-kind="openAi" ${kind === "openAi" ? "" : "hidden disabled"}>
      ${field("model", "Allowed model", responses?.model)}
      ${limitField("tokens", "Maximum output tokens (31/32 of streamed events)", responses?.maxOutputTokens ?? defaultCap, outputCap(limits.maxOutputEvents))}
      ${limitField("bodyBytes", "Maximum request body bytes", limits.maxRequestBodyBytes, defaults.maxRequestBodyBytes)}
      ${limitField("events", "Maximum streamed events", limits.maxOutputEvents, defaults.maxOutputEvents)}
      <label><input name="feeBearingTools" type="checkbox" ${responses?.allowFeeBearingTools ? "checked" : ""}>Allow fee-bearing built-in tools (including web search, image generation and code containers)</label>
    </fieldset>
    <fieldset data-kind="http" ${kind === "http" ? "" : "hidden disabled"}>
      ${field("origin", "Origin (https://host, or http://host:port for a host the endpoint allows over plain HTTP)", http?.origin)}
      <label><input name="accountBacked" type="checkbox" ${http?.accountBacked ? "checked" : ""}>This resource uses a provider account</label>
      ${area("paths", "Paths", http?.paths.join("\n") ?? "/")}
      ${field("methods", "HTTP methods", http?.methods.join(", ") ?? "GET")}
      ${field("bytes", "Maximum response bytes", String(http?.maxResponseBytes ?? 1048576), "number")}
      ${area("tlsRoots", "Optional trust roots for an https:// origin (base64 DER, one per line)", http?.tlsRoots.join("\n"), false)}
    </fieldset>
    <button>Save resource</button>${current ? '<button type="button" data-action="new-resource">Add a different resource</button>' : ""}</form>`;
}

function outputCap(events: number): number {
  return events - Math.max(1, Math.floor(events / 32));
}

function limitField(name: string, label: string, value: number, max: number): string {
  return `<label>${label}<input name="${name}" type="number" value="${value}" min="1" max="${max}" required><small data-limit="${name}">Up to ${max.toLocaleString()}</small></label>`;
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
  const [service, method] = JSON.parse(text(data, "upstream")) as [string, string, boolean];
  return {name: text(data, "name"), service, method, resource};
}

export function resourceSummary(input: ResourceInput): string {
  const r = input.resource;
  const route = `${e(input.service)}/${e(input.method)}`;
  return r.kind === "http" ? `${route} · ${e(r.origin)}${r.origin.startsWith("http://") ? " · plain HTTP, no TLS" : ""}` :
    `${route} · Model: ${e(r.model)} · ${r.maxOutputTokens} output tokens · ${r.limits.maxRequestBodyBytes} request bytes · ${r.limits.maxOutputEvents} streamed events${r.allowFeeBearingTools ? " · fee-bearing tools allowed" : ""}`;
}

export function shareResource(input: ResourceInput, index: number, metered: boolean): string {
  // A metered share always carries daily uncached and cached
  // input-token quotas, charged after each request from the reported usage.
  // Cached input is a vendor discount (about a tenth of the price), hence ten times the allowance.
  const tokens = metered
    ? `<label>Uncached input tokens per day<input name="tokens-${index}" type="number" value="200000000" required disabled></label>` +
      `<label>Cached input tokens per day (prompt-cache hits; most of a coding agent's input)<input name="cached-${index}" type="number" value="2000000000" required disabled></label>`
    : "";
  return `<fieldset><legend><label><input name="resources" data-quota="quota-${index}" data-tokens="tokens-${index}" data-cached="cached-${index}" type="checkbox" value="${e(input.name)}">${e(input.name)}</label></legend>
    <p>${resourceSummary(input)}</p>
    <label>Requests per day<input name="quota-${index}" type="number" value="5000" required disabled></label>${tokens}</fieldset>`;
}

export function shareAllowances(data: FormData, resources: ResourceInput[], meteredResources: string[]): AllowanceInput[] {
  const selected = new Set(data.getAll("resources").map(String));
  const concurrency = number(data, "concurrency");
  return resources.flatMap((r, i) => {
    if (!selected.has(r.name)) return [];
    const metered = meteredResources.includes(r.name);
    return [{
      resource: r.name, requestsPerDay: number(data, `quota-${i}`),
      inputTokensPerDay: metered ? number(data, `tokens-${i}`) : null,
      cachedInputTokensPerDay: metered ? number(data, `cached-${i}`) : null, maxInFlight: concurrency,
    }];
  });
}

export function updateResourceFields(event: Event): void {
  const input = event.target as HTMLInputElement | HTMLSelectElement;
  if (input.form?.id === "resource") {
    const form = input.form;
    if (input.name === "upstream" || input.name === "kind") {
      const kind = form.elements.namedItem("kind") as HTMLSelectElement;
      if (input.name === "upstream") {
        const [, , responses] = JSON.parse(input.value) as [string, string, boolean];
        kind.value = responses ? "openAi" : "http";
      }
      for (const fields of form.querySelectorAll<HTMLFieldSetElement>("fieldset[data-kind]")) {
        fields.disabled = fields.hidden = fields.dataset.kind !== kind.value;
      }
    } else if (input.name === "events" && input instanceof HTMLInputElement) {
      const max = Math.max(0, outputCap(input.valueAsNumber) || 0);
      const tokens = form.elements.namedItem("tokens") as HTMLInputElement;
      tokens.max = String(max);
      form.querySelector('[data-limit="tokens"]')!.textContent = `Up to ${max.toLocaleString()}`;
    }
  } else if (input.form?.id === "share" && input instanceof HTMLInputElement && input.dataset.quota) {
    for (const name of [input.dataset.quota, input.dataset.tokens ?? "", input.dataset.cached ?? ""]) {
      const field = input.form.elements.namedItem(name);
      if (field instanceof HTMLInputElement) field.disabled = !input.checked;
    }
  }
}
