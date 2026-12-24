import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import test from "node:test";
import vm from "node:vm";

test("sharing metered HTTP resources submits both token quotas", async () => {
  globalThis.window = { __TAURI__: { core: {} } };
  let shareResource, shareAllowances;
  try {
    ({ shareResource, shareAllowances } = await import("./src/resources.ts"));
  } finally {
    delete globalThis.window;
  }

  const resource = {
    service: "web", method: "fetch",
    resource: { kind: "http", origin: "https://example.test" },
  };
  const resources = [{ ...resource, name: "metered" }, { ...resource, name: "plain" }];
  assert.match(shareResource(resources[0], 0, true), /name="tokens-0".*name="cached-0"/s);
  assert.doesNotMatch(shareResource(resources[1], 1, false), /name="(tokens|cached)-1"/);

  const form = new FormData();
  form.append("resources", "metered");
  form.append("resources", "plain");
  form.set("concurrency", "2");
  form.set("quota-0", "10");
  form.set("quota-1", "20");
  form.set("tokens-0", "100");
  form.set("cached-0", "1000");
  assert.deepEqual(shareAllowances(form, resources, ["metered"]), [
    { resource: "metered", requestsPerDay: 10, inputTokensPerDay: 100, cachedInputTokensPerDay: 1000, maxInFlight: 2 },
    { resource: "plain", requestsPerDay: 20, inputTokensPerDay: null, cachedInputTokensPerDay: null, maxInFlight: 2 },
  ]);
});

// Run the shipped bundle against the Tauri/DOM boundary needed for initial boot.
test("a rejected first status call displays its cause on an existing error surface", async () => {
  const nodes = new Map();
  const root = {
    html: "",
    set innerHTML(value) {
      this.html = value;
      if (value.includes('id="error"')) nodes.set("#error", { textContent: "" });
    },
    get innerHTML() { return this.html; },
    addEventListener() {},
    querySelectorAll() { return []; },
    append(node) { nodes.set(`#${node.id}`, node); },
  };
  nodes.set("#app", root);
  let requests = 0;
  let errorSurfacePrecededRequest = false;
  const cause = "Fixture: local authority TLS/credential unavailable";
  const context = vm.createContext({
    document: {
      querySelector(selector) { return nodes.get(selector) ?? null; },
      createElement() { return { setAttribute() {}, textContent: "" }; },
    },
    window: { __TAURI__: { core: {
      Channel: class {},
      async invoke(command) {
        if (command === "frontend_debug") return;
        assert.equal(command, "get_status");
        requests++;
        errorSurfacePrecededRequest = nodes.has("#error");
        throw { code: "unavailable", message: cause };
      },
    } } },
    setInterval() { return 0; },
  });
  const script = await readFile(new URL("../target/ui-dist/main.js", import.meta.url), "utf8");
  vm.runInContext(script, context);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(requests, 1);
  assert.equal(errorSurfacePrecededRequest, true);
  assert.equal(nodes.get("#error")?.textContent, cause);
  assert.match(root.innerHTML, /Retry connection/);
});

test("Gateway renders issued and pending keys with recovery actions", async () => {
  const nodes = new Map();
  const listeners = new Map();
  const root = {
    html: "",
    set innerHTML(value) {
      this.html = value;
      for (const id of ["error", "content", "rail-status", "message"]) {
        if (value.includes(`id="${id}"`)) nodes.set(`#${id}`, { innerHTML: "", textContent: "" });
      }
    },
    get innerHTML() { return this.html; },
    addEventListener(name, handler) { listeners.set(name, handler); },
    querySelectorAll() { return []; },
    append(node) { nodes.set(`#${node.id}`, node); },
  };
  nodes.set("#app", root);
  const context = vm.createContext({
    document: {
      querySelector(selector) { return nodes.get(selector) ?? null; },
      createElement() { return { setAttribute() {}, textContent: "" }; },
    },
    crypto: { getRandomValues(value) { value.fill(1); return value; } },
    window: { __TAURI__: { core: {
      Channel: class {},
      async invoke(command) {
        if (command === "frontend_debug") return;
        if (command === "get_status") return {
          identity: { initialized: true }, provider: { state: "stopped" }, gateway: { state: "stopped" },
        };
        if (command === "list_access") return [];
        if (command === "paid_acceptance_defaults") return { maxPaymentBlocks: 10000, maxCloseWindow: 10000, maxHorizonBlocks: 100000, maxFunding: null, maxDeposit: 0, maxMissPenalty: 0, minFilingBlocks: 0, minResponseWaitMs: 7500, minProviderViolationPenalty: 0, allowUncoveredDeposit: false };
        if (command === "list_gateway_keys") return [
          { id: "ab".repeat(16), label: "Issued tool", expires: 2000000000000, state: "active" },
          { id: "cd".repeat(16), label: "Pending tool", expires: 2000000000000, state: "pending" },
        ];
        throw new Error(`unexpected Tauri command: ${command}`);
      },
    } } },
    setInterval() { return 0; },
  });
  vm.runInContext(await readFile(new URL("../target/ui-dist/main.js", import.meta.url), "utf8"), context);
  await new Promise(resolve => setImmediate(resolve));
  listeners.get("click")({ target: { closest() { return { dataset: { view: "gateway" } }; } } });
  await new Promise(resolve => setImmediate(resolve));
  const html = nodes.get("#content")?.innerHTML;
  assert.match(html, /Issued tool/);
  assert.match(html, /Pending tool/);
  assert.match(html, /Reconcile prepared key/);
  assert.match(html, /Cancel preparation/);
  assert.equal(nodes.get("#error")?.textContent, "");
});

async function openFormPage(view, values, invoke) {
  const nodes = new Map(), listeners = new Map(), dialogs = [];
  const root = {
    set innerHTML(value) {
      for (const id of ["error", "content", "rail-status", "message"]) {
        if (value.includes(`id="${id}"`)) nodes.set(`#${id}`, { innerHTML: "", textContent: "" });
      }
    },
    addEventListener(name, handler) { listeners.set(name, handler); },
    querySelectorAll() { return []; },
    append(node) { nodes.set(`#${node.id}`, node); },
  };
  nodes.set("#app", root);
  const context = vm.createContext({
    document: {
      querySelector(selector) { return nodes.get(selector) ?? null; },
      body: { append() {} },
      createElement(tag) {
        assert.equal(tag, "dialog");
        return { summary: {}, querySelector() { return this.summary; }, showModal() { dialogs.push(this); },
          addEventListener(_name, handler) { this.close = handler; }, remove() {} };
      },
    },
    HTMLButtonElement: class {},
    crypto: { getRandomValues(value) { return value; } },
    FormData: class {
      get(name) { return values[name] ?? ""; }
      getAll() { return []; }
      has(name) { return Object.hasOwn(values, name); }
    },
    window: { __TAURI__: { core: {
      Channel: class {},
      async invoke(command, args) {
        if (command === "frontend_debug") return;
        if (command === "get_status") return { identity: { initialized: true },
          provider: { state: "running" }, gateway: { state: "stopped" } };
        if (command === "provider_view") return { revision: 7, defaultResponseLimits: { maxRequestBodyBytes: 8388608, maxOutputEvents: 32768 }, defaultMaxOutputTokens: 31744, resources: [], upstreams: [] };
        return invoke(command, args);
      },
    } } },
    setInterval() { return 0; },
  });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  vm.runInContext(await readFile(new URL("../target/ui-dist/main.js", import.meta.url), "utf8"), context);
  await flush();
  listeners.get("click")({ target: { closest() { return { dataset: { view } }; } } });
  await flush();
  async function submit(id) {
    listeners.get("submit")({ target: { id }, preventDefault() {} });
    await flush();
  }
  async function respond(answer) {
    const dialog = dialogs.at(-1);
    dialog.returnValue = answer;
    dialog.close();
    await flush();
  }
  return { nodes, dialogs, submit, respond };
}

test("Finish retries only while sign-in is pending", async () => {
  let attempts = 0, starts = 0;
  const pending = Promise.withResolvers();
  const { nodes, dialogs, submit, respond } = await openFormPage("serve", { service: "codex", method: "responses" }, command => {
    if (command === "begin_codex_login") return `one-time-code-${++starts}`;
    assert.equal(command, "finish_codex_login");
    if (++attempts === 1) return pending.promise;
    throw new Error("route setup failed");
  });
  await submit("subscription-login");
  await submit("subscription-finish");
  await respond("approve");
  await submit("subscription-login");
  await submit("subscription-finish");
  assert.equal(starts, 1);
  assert.equal(dialogs.length, 1);
  pending.resolve(false);
  await new Promise(resolve => setImmediate(resolve));
  assert.match(nodes.get("#content").innerHTML, /<form id="subscription-finish">.*one-time-code-1.*Finish sign-in/);
  nodes.set("#subscription-finish", { remove() { nodes.delete("#subscription-finish"); } });
  await submit("subscription-finish");
  await respond("approve");
  assert.equal(attempts, 2);
  assert.equal(nodes.has("#subscription-finish"), false);
  await submit("subscription-finish");
  assert.equal(dialogs.length, 2);
  assert.match(nodes.get("#message").textContent, /new code/);
  assert.match(nodes.get("#error").textContent, /route setup failed/);
  await submit("subscription-login");
  assert.match(nodes.get("#content").innerHTML, /one-time-code-2/);
});

test("encoded contacts require confirmation of the previewed device", async () => {
  const saved = [];
  const { dialogs, submit, respond } = await openFormPage("contacts", { encoded: "hellas-contact:fixture", label: "Bob" }, (command, args) => {
    if (["list_contacts", "list_shares", "list_access"].includes(command)) return [];
    if (command === "preview_encoded_contact") return [{ card: "card", holder: "device-key", confirmedHolder: false, label: "" }, "person-fingerprint"];
    assert.equal(command, "add_contact");
    saved.push({ ...args.input });
  });
  await submit("contact");
  assert.match(dialogs[0].summary.textContent, /person-fingerprint.*device-key/s);
  await respond("cancel");
  assert.equal(saved.length, 0);
  await submit("contact");
  await respond("approve");
  assert.deepEqual(saved, [{ card: "card", holder: "device-key", confirmedHolder: true, label: "Bob" }]);
});

test("Paid Serve publishes standing terms only after owner approval", async () => {
  const changes = [];
  const values = {
    network: "fixture", genesisDigest: "11".repeat(32), thresholdIdentity: "22".repeat(48),
    validators: "ws://localhost:1", resource: "page",
    fixedPrice: "10", pollMs: "50", maxObservationAgeMs: "30000", jobsPerChannel: "10",
    providerDeposit: "1000", providerUnderstatementPenalty: "2", providerViolationPenalty: "10", providerMissedTurnPenalty: "4",
    clientDeposit: "0", clientUnderstatementPenalty: "0", clientMissedTurnPenalty: "0", maxOpenOffers: "4", channelLifetimeBlocks: "2000",
    redelegatePayout: "on", computeCreditLimit: "40", deliveryCreditLimit: "40",
    admissionBlocks: "8", dispatchBlocks: "4", deliveryBlocks: "2", graceBlocks: "6", minResponseWaitMs: "7500",
  };
  const { nodes, dialogs, submit, respond } = await openFormPage("serve", values, (command, args) => {
    assert.equal(command, "configure_paid_serve");
    changes.push(args);
    return {};
  });
  assert.match(nodes.get("#content").innerHTML, /Provider collateral/);
  assert.doesNotMatch(nodes.get("#content").innerHTML, /id="provision"|name="routeBond"|name="stakeCoins"/);
  await submit("paid-serve");
  assert.equal(changes.length, 0, "the policy cannot be submitted before review");
  assert.equal(dialogs.length, 1);
  assert.match(dialogs[0].innerHTML, /Continue to passkey/);
  await respond("approve");
  assert.equal(changes.length, 1);
  assert.equal(changes[0].expected, 7);
  assert.equal(changes[0].input.policy.providerDeposit, 1000);
  assert.equal(changes[0].input.policy.resource, "page");
  assert.equal(changes[0].input.policy.redelegatePayout, true);
  assert.equal("routes" in changes[0].input, false);
  assert.equal("policySalt" in changes[0].input.policy, false);
  await submit("paid-serve");
  await respond("cancel");
  assert.equal(changes.length, 1, "cancelling owner approval must not publish");
  assert.equal(nodes.get("#error").textContent, "");
});

test("setup defaults to native passkeys and never falls back after a cancelled prompt", async () => {
  const nodes = new Map(), listeners = new Map(), dialogs = [], calls = [];
  const values = { name: "Alice" };
  const root = {
    set innerHTML(value) {
      for (const id of ["error", "content", "rail-status", "message"])
        if (value.includes(`id="${id}"`)) nodes.set(`#${id}`, { innerHTML: "", textContent: "" });
    },
    addEventListener(name, handler) { listeners.set(name, handler); },
    querySelectorAll() { return []; },
    append(node) { nodes.set(`#${node.id}`, node); },
  };
  nodes.set("#app", root);
  const context = vm.createContext({
    document: {
      querySelector(selector) { return nodes.get(selector) ?? null; },
      body: { append() {} },
      createElement() { return {
        querySelector() { return { textContent: "" }; },
        showModal() { dialogs.push(this); },
        addEventListener(_name, handler) { this.close = handler; }, remove() {},
      }; },
    },
    FormData: class {
      get(name) { return values[name] ?? ""; }
      has(name) { return Object.hasOwn(values, name); }
    },
    window: { __TAURI__: { core: {
      Channel: class {},
      async invoke(command) {
        if (command === "frontend_debug") return;
        if (command === "get_status") return { identity: { initialized: false, detail: "Set up Gate" },
          provider: { state: "stopped" }, gateway: { state: "stopped" }, boundAddresses: [] };
        calls.push(command);
        if (command === "initialize_native") throw { message: "Passkey authorization cancelled" };
        if (command === "initialize_software") return {};
        throw new Error(`unexpected command ${command}`);
      },
    } } },
    setInterval() { return 0; },
  });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  vm.runInContext(await readFile(new URL("../target/ui-dist/main.js", import.meta.url), "utf8"), context);
  await flush();
  assert.match(nodes.get("#content").innerHTML, /name="software" type="checkbox">/);
  listeners.get("invalid")({ target: { form: { id: "initialize" }, name: "name" } });
  await flush();
  assert.equal(nodes.get("#error").textContent, "Enter your name to create an identity.");
  assert.equal(dialogs.length, 0, "invalid setup must not open owner approval");
  assert.deepEqual(calls, [], "invalid setup must not request identity creation");
  const button = { disabled: false };
  const form = { id: "initialize", querySelector() { return button; } };
  const submit = () => listeners.get("submit")({ target: form, preventDefault() {} });
  submit(); submit(); await flush();
  assert.equal(button.disabled, true);
  assert.equal(dialogs.length, 1, "duplicate setup must not open another approval");
  dialogs[0].returnValue = "approve"; dialogs[0].close(); await flush();
  assert.deepEqual(calls, ["initialize_native"]);
  assert.equal(button.disabled, false);
  assert.equal(nodes.get("#error").textContent, "Passkey authorization cancelled");
  values.software = "on";
  submit(); await flush();
  dialogs[1].returnValue = "approve"; dialogs[1].close(); await flush();
  assert.deepEqual(calls, ["initialize_native", "initialize_software"]);
});

test("contact card is created only after explicit approval and cancellation preserves setup", async () => {
  const nodes = new Map(), listeners = new Map(), dialogs = [], calls = [];
  let card = "", reject = true;
  const root = {
    set innerHTML(value) {
      for (const id of ["error", "content", "rail-status", "message"])
        if (value.includes(`id="${id}"`)) nodes.set(`#${id}`, { innerHTML: "", textContent: "" });
    },
    addEventListener(name, handler) { listeners.set(name, handler); },
    querySelectorAll() { return []; },
    append(node) { nodes.set(`#${node.id}`, node); },
  };
  nodes.set("#app", root);
  const context = vm.createContext({
    crypto: { getRandomValues(value) { value.fill(1); return value; } },
    document: {
      querySelector(selector) { return nodes.get(selector) ?? null; },
      body: { append() {} },
      createElement() { return {
        querySelector() { return { textContent: "" }; }, showModal() { dialogs.push(this); },
        addEventListener(_name, handler) { this.close = handler; }, remove() {},
      }; },
    },
    window: { __TAURI__: { core: {
      Channel: class {},
      async invoke(command) {
        if (command === "frontend_debug") return;
        if (command === "get_status") return { identity: { initialized: true, contactCard: card },
          provider: { state: "running" }, gateway: { state: "stopped" }, boundAddresses: [] };
        calls.push(command);
        if (command === "export_contact_card") {
          if (reject) throw { message: "Owner approval cancelled" };
          card = "signed-card"; return {};
        }
        throw new Error(`unexpected command ${command}`);
      },
    } } },
    setInterval() { return 0; },
  });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  vm.runInContext(await readFile(new URL("../target/ui-dist/main.js", import.meta.url), "utf8"), context);
  await flush();
  assert.match(nodes.get("#content").innerHTML, /Create contact card/);
  assert.deepEqual(calls, [], "status does not sign a card");
  const button = { dataset: { action: "export-contact-card" }, disabled: false };
  const click = () => listeners.get("click")({ target: { closest() { return button; } } });
  click(); await flush();
  assert.equal(button.disabled, true);
  click(); await flush();
  assert.equal(dialogs.length, 1, "repeated clicks do not queue approvals");
  assert.deepEqual(calls, []);
  dialogs[0].returnValue = "cancel"; dialogs[0].close(); await flush();
  assert.equal(button.disabled, false);
  assert.deepEqual(calls, [], "cancelled intent never requests a signature");
  click(); await flush();
  dialogs[1].returnValue = "approve"; dialogs[1].close(); await flush();
  assert.equal(nodes.get("#error").textContent, "Owner approval cancelled");
  assert.match(nodes.get("#content").innerHTML, /Create contact card/);
  assert.equal(button.disabled, false);
  reject = false;
  click(); await flush();
  dialogs[2].returnValue = "approve"; dialogs[2].close(); await flush();
  assert.deepEqual(calls, ["export_contact_card", "export_contact_card"]);
  assert.match(nodes.get("#content").innerHTML, /signed-card/);
  assert.doesNotMatch(nodes.get("#content").innerHTML, /data-action="export-contact-card"/);
});
