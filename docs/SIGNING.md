# macOS signing, passkeys and App Attest

Gate's App Attest producer is intentionally owned by the signed application,
not by `hellas-attestation` or `hellas-cli`.

The default Tauri build has no associated-domain or restricted App Attest
entitlement. It can launch for development but cannot use native passkeys or
App Attest. Native passkeys require macOS 14 or later, the app bundle ID
`ai.hellas.gate`, and a signing profile that authorizes the
`webcredentials:hellas.ai` associated domain. This does not require App Attest.

The optional attested provider additionally requires macOS 27, an executable
linked against the macOS 27 SDK or newer, and the
`com.apple.developer.devicecheck.app-attest-opt-in` entitlement with value
`CDhash` in the provisioning profile. Gate rejects incomplete App Attest evidence.

The Nix shell uses the Xcode selected by `xcode-select`. Set
`GATE_DEVELOPER_DIR=/Applications/Xcode-beta.app/Contents/Developer` before
`nix develop` to select another installation. An executable linked against an
older SDK can receive evidence without CDHash extensions; Gate rejects it.

Build the app ad-hoc first, then embed the provisioning profile and apply the
final Developer ID signature in one validated step:

```sh
APPLE_SIGNING_IDENTITY=- ./macos/build.sh aarch64-apple-darwin
./macos/sign.sh path/to/gate.provisionprofile \
  target/aarch64-apple-darwin/release/bundle/macos/Hellas\ Gate.app
```

The build script bundles the `hellas` CLI from the same locked Hellas revision
as Gate's control SDK. The CLI is signed inside the app before the app itself
is signed. Only the app receives the passkey entitlements.

`macos/sign.sh` embeds the profile and signs with the entitlements extracted
from it, narrowing the associated-domains entitlement to `webcredentials:hellas.ai`.
It accepts a passkey-only profile and checks `CDhash` when App Attest is present.
It rejects a profile whose application identifier does not match the app bundle identifier and rejects entitlements that relax hardened runtime or
library validation. Set `SIGN_IDENTITY` only when more than one Developer ID
Application identity is installed. Do not add the restricted entitlement to
the default Tauri configuration: macOS refuses to launch such a bundle when it
lacks a matching profile.

The release workflow requires the `APPLE_PROVISION_PROFILE_BASE64` GitHub secret.
It decodes the profile into the runner's temporary directory, signs the app with
`macos/sign.sh` before notarization, and removes the profile during cleanup. A
missing or incompatible profile fails the release before publication.

Gate checks `DCAppAttestService` at runtime and reports unavailable when Apple
rejects the build or machine. It does not fall back to a software root.

App Attest keys are created and retained by Apple's service. Gate keeps the
opaque key reference in its OS secret store and the canonical public enrollment
in its private application data directory. Reuse verifies the enrollment against
the installation's distinct node signer and transport key.

## Native passkey association

The signed app needs the Associated Domains capability for `webcredentials:hellas.ai`.
The website must serve `https://hellas.ai/.well-known/apple-app-site-association`
as JSON with a `webcredentials.apps` array containing the actual application
identifier from the signing profile: `<Application Identifier Prefix>.ai.hellas.gate`.
Use the prefix from the profile rather than guessing a team identifier. The file
must be publicly reachable over HTTPS without a redirect; Apple may cache it via
its associated-domains CDN. A local entitlement check cannot establish that the
association has propagated or that an Apple Account and iCloud Keychain are ready.
Consult [Apple's passkey setup](https://developer.apple.com/documentation/authenticationservices/connecting-to-a-service-with-passkeys)
and [associated domains documentation](https://developer.apple.com/documentation/xcode/supporting-associated-domains).

## Native acceptance

Install the signed app under `~/Applications` or `/Applications` and launch it
through LaunchServices before testing passkeys. Directly running a build under
`/tmp` can leave the app absent from macOS's associated-domain database even
when its signature and the website association are correct.

Use a fresh data directory to keep an acceptance identity separate from an
existing Gate installation. For example:

```sh
open -n "$HOME/Applications/Hellas Gate Native Acceptance.app" \
  --env "HELLAS_GATE_DATA_DIR=$TMPDIR/gate-native-acceptance" \
  --env RUST_LOG=hellas_gate=debug
```

Keep the same directory for restart and recovery checks. The directory also
scopes the SDK secret-store namespace; the default app data is not migrated or
removed. Do not run two Gate processes against the same data directory.

Platform compilation does not prove a provisioned App Attest enrollment or a
native passkey prompt. On a signed and associated macOS app, register a passkey,
confirm user verification, restart, and approve an assertion for the same owner;
check cancellation and unavailable-association errors. Verify the returned client
data origin and RP ID through the application checks. Never use software fixtures
as evidence of user verification or private execution.

For a provisioned runtime check, launch the signed application, inspect the
reported capability and bind the Apple provider through the authenticated local
control session. On a second installation, select the provider address and
require Apple App Attest. Perform verified work, restart, and verify that the
persisted enrollment and replay counters are reused. Check that a different
app ID, environment, provider enrollment or replayed assertion is refused.
To test a specific build, use the Hellas CLI with `--require-apple-cdhash`.
Keep the signed application's logs and exact provisioning metadata with the
acceptance evidence.

## Debugging the setup flow

Launch the installed app with `RUST_LOG=hellas_gate=debug` to log setup button
clicks, validation failures, submission, approval-dialog decisions and native
registration results. Frontend diagnostics contain fixed event labels only,
without form values, private keys or passkey assertion bytes. Capture stdout and
stderr to a private file alongside the isolated acceptance directory.

## Hardware probe without UI interaction

**Hardware execution UNTESTED.** With the provisioning described above, this ignored
probe checks enrollment, key reload, counters and wrong-challenge rejection.
Its test executable has its own CDHash; it does not test paid sharing. Set
`APP_ID_PREFIX` from the profile application identifier, which may differ from
the Team ID, and replace the example Developer ID label.

```sh
GATE_DEVELOPER_DIR=/Applications/Xcode-beta.app/Contents/Developer nix develop
cargo test --locked --lib --no-run --message-format=json > target/native-artifacts.json
probe="$PWD/target/app-attest-probe/Hellas Gate Tests.app"
mkdir -p "$probe/Contents/MacOS"
python3 - "$probe" <<'PY'
import json, pathlib, plistlib, shutil, sys
artifacts = [json.loads(line) for line in open('target/native-artifacts.json')]
binaries = [a['executable'] for a in artifacts
            if a.get('reason') == 'compiler-artifact' and a.get('executable')
            and a.get('profile', {}).get('test')]
assert len(binaries) == 1, binaries
probe = pathlib.Path(sys.argv[1])
shutil.copy2(binaries[0], probe / 'Contents/MacOS/hellas-gate')
(probe / 'Contents/Info.plist').write_bytes(plistlib.dumps({
    'CFBundleIdentifier': 'ai.hellas.gate', 'CFBundleExecutable': 'hellas-gate',
    'CFBundleName': 'Hellas Gate Tests', 'CFBundlePackageType': 'APPL',
    'CFBundleVersion': '1', 'LSMinimumSystemVersion': '27.0',
}))
PY
SIGN_IDENTITY='Developer ID Application: YOUR NAME (TEAMID)' \
./macos/sign.sh /path/to/gate.provisionprofile "$probe"
cdhash=$(codesign --display --verbose=4 "$probe" 2>&1 \
  | sed -n 's/^CandidateCDHashFull sha256=//p')
HELLAS_GATE_TEST_APP_ID="${APP_ID_PREFIX:?set the profile App ID prefix}.ai.hellas.gate" \
HELLAS_GATE_TEST_CDHASH="$cdhash" \
"$probe/Contents/MacOS/hellas-gate" \
  provisioned_apple_root_verifies_live_assertions_after_reload --ignored --nocapture
```

When pinning a release with `--require-apple-cdhash`, use the shipping executable’s hash.
