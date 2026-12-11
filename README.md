# Hellas Gate

Gate is a Tauri desktop application for Fetch work. One SDK `Core` owns
the journaled configuration, local control, provider and HTTP listeners. Run and gateway requests share
SDK `ExecutorGateway` targets and their durable channels. Paid roles use verified
light-client reads against the selected chain profile.

Read [the privacy and trust boundaries](PRIVACY.md) before sharing an account or
selecting a provider.

A person has a P-256 passkey principal. Each installation has separate node and
transport keys; provider attestation has its own key. On macOS, Gate uses AuthenticationServices to create a system passkey and request
user verification for owner approvals. Gate stores its public key and credential
identifier, never its private key. The explicit software authenticator remains
for development: assertions prove user presence, not user verification. Signed
macOS passkey and provisioned App Attest runtime acceptance remain release checks.

## Develop and verify

The locked Nix shell supplies Rust, Tauri, TypeScript, esbuild and Node. There is
no npm installation. Build output stays in `target/` unless
`CARGO_TARGET_DIR` is set.

```sh
nix develop -c make check
nix develop -c make dev
```

`make check` regenerates TypeScript bindings, builds and tests the shipped UI
bundle, and runs formatting, strict Clippy and Rust tests. The optional chain acceptance uses the SDK's six independently
executing validators. Its fixture orders blocks; signatures, execution,
replication and funded SDK channels remain real:

```sh
nix develop -c make check-chain
```

Linux can compile the Windows-specific code with the checked-in MinGW shell:

```sh
nix develop .#windows-cross -c cargo check --locked --workspace --all-targets --target x86_64-pc-windows-gnu
```

This is a compile check, not a Windows desktop runtime test. CI also builds a
macOS ARM64 app. See [signing and provisioning](docs/SIGNING.md) for the signed
application pipeline.

## Command-line tool on macOS

In the bundled macOS app, open Settings and choose **Install command-line
tool**. This links the included `hellas` binary at `~/.local/bin/hellas`. Add
`~/.local/bin` to your shell's PATH to run it as `hellas`, or invoke the full
path. If you move the app to another location, remove the old link before
installing again.

The bundled binary runs the standard Hellas commands, including `hellas contact`
and `hellas gateway`. With a provisioned profile, read Gate's node status using
`hellas admin --profile PATH --control-socket SOCKET status`. The profile requires
a pinned certificate and the device-bound credential that Gate can issue from
**CLI device access**. Use the Gate app for changes that require its system passkey.

## Identity, control and custody

First launch creates a system passkey on a signed, domain-associated macOS app.
Setup then requests one owner assertion to initialize the node. Signing a contact card is a separate, explicit Settings action for when you want to share your identity; successful exports are saved and reused without another approval. Cancelling that action leaves the initialized node usable. Gateway listener access is provisioned only when you explicitly enable Gateway, using that operation's owner-approved session; mounting or reopening Gate never asks for listener approval.
A separate development option explicitly selects a software identity on any
platform. Native prompt errors never fall back to software. Interrupted setup
reuses the saved native credential when retried. Restart uses
the same prepared app credential and pinned TLS certificate. Local Unix sockets
and Windows pipes require a scoped credential and device proof; filesystem
ownership does not grant administration. Settings can issue device-bound CLI
access after fresh owner approval. Offline owner recovery uses the installation's existing native or software
owner authenticator, is explicit, advances
the authority generation and invalidates earlier credentials. A failed service
open can be retried without recovering or replacing the owner.

Identity and imported credential custody use the SDK OS secret store. An unavailable
or locked store is an error. Test fixtures use isolated private files. The authority
journal stores the daemon configuration and backend secrets atomically in the private
application data directory. Upstream keys are write-only: Configure accepts them,
and Watch returns only their scopes. The provider selects credentials by exact
origin, path and method; scopes within one backend must not overlap. The editor has no separate key catalogue.
Verified cards, offers, replay counters, channel journals and history
also remain in the private application data directory.
History and browser state never store access or upstream secrets.

## Serve, contacts and Run

Bind the provider with owner approval, add exact upstream hosts and key scopes,
and configure OpenAI Responses or HTTP(S) resources. OpenAI keys are restricted to
its public Responses endpoint. Private addresses and private TLS roots
require explicit settings. Plain HTTP, without TLS, is off unless the owner
lists the host among the endpoint's plain HTTP hosts; only then can a resource
use an `http://host:port` origin. Compatible resources can share a route; coupled
changes use one atomic Configure. Watch is the provider editor’s source of truth.
Mark HTTP(S) resources that use a provider account; the daemon checks this against
the backend's credential scopes.
In Serve, edit a Responses resource to set its allowed model, output-token cap,
maximum request body size and maximum streamed event count. The output-token
cap may be at most 31/32 of the streamed event count, leaving events for tool
calls and the end of the answer. Built-in tools that can incur separate
charges, including web search, image generation, and hosted code execution,
require **Allow fee-bearing built-in tools**. A new resource starts from Hellas's
default limits, sized for coding agents (8 MiB requests, 32,768 streamed
events, a 31,744-token output cap). A recipient's gateway asks for the cap
when a request names none. Contacts shows these bounds when you choose
resources for a friend. Each share sets requests per day; a metered resource
(Responses, or HTTP with accounting) also needs uncached and cached input
tokens per day (cached input is prompt-cache hits, most of a coding agent's
input). A share runs 1 to 16 jobs at once (default 8). An unverified job can
use up to one context window of the account's vendor usage. The daily limit
for unverified jobs is the share's concurrency or three, whichever is higher.
Gate gives each account at least 16 jobs at once so a share's limit is never
capped by its account.
Invalid settings leave the previous configuration serving. One daemon serves
authorized and paid work.

To share a ChatGPT subscription, open **Serve → ChatGPT / Codex subscription**.
Choose a service and method and start device sign-in. Enter the displayed code at
`https://auth.openai.com/codex/device` in your browser, then return to Gate and
finish sign-in. Add a Responses resource on that route. Requests go to
`https://chatgpt.com/backend-api/codex/responses` with the resource's signed
model and output-token cap; Hellas checks both on every signed request and
meters the output tokens the vendor reports. Request settings the endpoint does
not take fail the job. Gate keeps the account and its rotating tokens in the
native vault. **Forget saved account** clears that route's tokens. A desired
upstream selects the saved sign-in with `"subscription": "codex"` and empty hosts
and keys.

Existing subscription routes keep their saved execution contract. To enable
namespaced tool calls for an existing route, finish device sign-in again on
the same service and method. Issue a new share for the recipient and give them
the new access bundle so their offer carries the updated contract.

Import a signed ContactCard, compare its fingerprint independently and explicitly
confirm the recipient's device node key. Shares select per-upstream allowances
and retain their budget ancestry. AccessBundle v2 includes all selected offers
and a device-bound credential. Import checks both person and device. The signed
offer identifies the provider enrollment. Gate accepts Apple-attested providers
with app ID `2F53L9ZR3N.ai.hellas.gate` at either assurance level. Select
Apple App Attest to require a Secure Enclave provider.

All access forms use the same fixed lifetime choices: 1 day, 1 week (the default),
30 days, 365 days or Unlimited (100 years). Revisions and counters survive
restart. Pause, quota editing and revocation use the existing
Work/Auth authority operations.

Run selects imported access or a named typed paid pool, then accepts the actual
Fetch request JSON. Successful terminal verification, failure and cancellation
are reflected in local SQLite history. History entries can be deleted or cleared.
Closing the window hides it; Quit drains the host and clients. Editing the active
provider UDP port takes effect when Configure commits. Restart
restores the active listener configuration from the journal.

## Paid setup and gateways

Choose the compiled devnet profile or paste custom chain-profile JSON
containing `trust`, `validators` and `genesis_json`. Gate saves these contents in
the native Run pool or daemon listener configuration. The SDK validates the genesis and trust schedule and
keeps each chain’s state in its own directory.

Start Serve with a configured Fetch resource, then approve one standing paid
policy for it with the owner passkey. The offer carries exactly that resource's
terms and execution limits. A Responses resource that admits any request
settings (as Gate's do) cannot be sold, nor can a metered HTTP resource or one
whose response cap exceeds three quarters of a paid job's output bound. Set the
price, jobs per channel, deposits, penalties and block windows. The client pays
and the provider does the work on a single edge. Each side's penalties pay the
counterparty.
A provider posting a deposit needs an owner-delegated coin of the exact amount
with a deposit scope covering the amount, award, job price and lock height.
The authority retains the policy and generates its salt. Stopping Serve stops
the Iroh listener. Existing channels retain their signed terms.

A requester selects an `ENROLLMENT_ID@NODE_ID` provider address (shown in Serve),
required assurance, named route and price. Quote discovery does not fund a channel. The first accepted request asks
the owner to approve an exact funding split; the SDK retains funding and channel
state for recovery. Each provider belongs to one paid pool. Reuse that pool for
retained work. Native Run and HTTP use the daemon’s outgoing transport identity; retained journals
are scoped to the chain and full provider address. The SDK checks the address's
enrollment and the Apple policy on quote, funding and reconnect, including
retained channels. Node IDs alone are rejected.

Run declares its selected target through Configure/Watch. HTTP and Run use the
same channel owner and the acceptance limits saved for that provider in the
paid pool. To edit a provider, enter its pool name and address and choose **Load saved provider**.
Set the maximum funding, client deposit and missed-turn penalty,
minimum provider violation penalty, and whether to accept uncovered provider
collateral. A blank funding limit allows the deposit limit plus 100 jobs at the
quoted price. Zero prevents new funding. The pool also bounds the channel
horizon, payment and close windows, and sets minimum filing and response times.
Paid Serve defaults to a channel lifetime of 10,000 blocks. Clients select a named route and
HTTP or Responses presentation. The SDK currently prepares the Fetch contract
from the grant's admitted policy or the paid provider's quoted policy, refusing
ambiguous admissions. These paths do not independently pin a buyer-named
contract. There is no separate environment allowlist. The SDK's job API accepts
an explicit buyer contract, but its gateway API does not yet expose that choice.

The loopback gateway supports Responses with authorized or paid funding, and
HTTP with either funding mode. Every request, including requests from local apps,
requires a named `gateway.invoke` credential. The authority issues, rotates and
revokes these credentials. Interrupted preparation appears as pending;
an owner can reconcile the exact retained credential or cancel it. Expired or
revoked credentials cannot invoke work. No gateway key grants node control.

Gateway forms choose archive policy explicitly. ZDR is enabled by default;
otherwise request/response bodies are archived under the private application
state. Gateway reconfiguration preserves admitted work on retained backends; shutdown
drains accepted work.

Settings can preview and apply a typed desired-state document. It accepts write-only backend keys and uses the same operations as interactive
forms. Omit secret values only when the backend settings are unchanged; changes require
all of that backend’s secrets. HTTP secrets contain the complete header value,
including any `Bearer ` prefix. Preview captures the configuration revision; stale previews refuse.
Applies are sequential: failures report acknowledged effects, unapplied work
and any uncertain operation separately. Reapplying converges without resetting
budgets, credentials or journal history.

Gate's application-menu Quit (Cmd-Q on macOS) and tray Quit wait for the local
host to shut down before exiting. macOS Dock Quit and OS termination can bypass
this asynchronous shutdown path, as can a force quit. On relaunch, the local
control listener safely recovers a stale socket while refusing an active listener;
the identity and other persisted state are retained.
