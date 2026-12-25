#!/usr/bin/env bash
set -euo pipefail

app=${1:?Usage: verify-macos-app.sh APP [--attested] [--notarized]}
shift
attested=false
notarized=false
for flag in "$@"; do
  case "$flag" in
    --attested) attested=true ;;
    --notarized) notarized=true; attested=true ;;
    *) echo "Unknown flag: $flag" >&2; exit 2 ;;
  esac
done

version=$(python3 .github/scripts/release-version.py)
plist="$app/Contents/Info.plist"
test -f "$plist"
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")" == ai.hellas.gate ]]
[[ "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$plist")" == "$version" ]]
executable=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$plist")
exe="$app/Contents/MacOS/$executable"
test -x "$exe"
[[ "$(/usr/bin/lipo -archs "$exe")" == arm64 ]]

sdk=$(/usr/bin/otool -l "$exe" | awk '/cmd LC_BUILD_VERSION/{f=1} f && /sdk /{print $2; exit}')
echo "Linked macOS SDK: ${sdk:-missing}"
[[ -n "$sdk" ]] || { echo "error: LC_BUILD_VERSION sdk missing from $exe" >&2; exit 1; }
sdk_major=${sdk%%.*}
(( sdk_major >= 27 )) || { echo "error: macOS SDK >= 27 required for App Attest CDhash, got $sdk" >&2; exit 1; }

cli="$app/Contents/MacOS/hellas"
[[ -f "$cli" && ! -L "$cli" && -x "$cli" ]]
[[ "$(/usr/bin/lipo -archs "$cli")" == arm64 ]]
/usr/bin/codesign --verify --strict --verbose=2 "$cli"
/usr/bin/codesign --verify --deep --strict --verbose=2 "$app"

if [[ "$attested" == true ]]; then
  entitlements_xml=$(/usr/bin/codesign --display --entitlements - --xml "$app" 2>/dev/null)
  python3 - "$entitlements_xml" <<'PYTHON'
import plistlib
import sys

entitlements = plistlib.loads(sys.argv[1].encode("utf-8"))
opt_in = entitlements.get("com.apple.developer.devicecheck.app-attest-opt-in")
if not (isinstance(opt_in, list) and "CDhash" in opt_in):
    raise SystemExit(
        f"error: signed app missing com.apple.developer.devicecheck.app-attest-opt-in=[CDhash], got {opt_in!r}"
    )
domains = entitlements.get("com.apple.developer.associated-domains")
if not (isinstance(domains, list) and "webcredentials:hellas.ai" in domains):
    raise SystemExit(
        f"error: signed app missing webcredentials:hellas.ai associated domain, got {domains!r}"
    )
PYTHON
  cdhash=$(/usr/bin/codesign --display --verbose=4 "$app" 2>&1 | sed -n 's/^CandidateCDHashFull sha256=//p' | head -n 1)
  [[ "$cdhash" =~ ^[0-9a-f]{64}$ ]] || { echo "error: missing CandidateCDHashFull sha256 on $app" >&2; exit 1; }
  echo "Verified App Attest CDhash entitlement; CandidateCDHashFull sha256=$cdhash"
fi

if [[ "$notarized" == true ]]; then
  : "${APPLE_TEAM_ID:?APPLE_TEAM_ID is required to verify a release}"
  details=$(/usr/bin/codesign --display --verbose=4 "$app" 2>&1)
  printf '%s\n' "$details"
  printf '%s\n' "$details" | grep -q '^Authority=Developer ID Application:'
  printf '%s\n' "$details" | grep -Fqx "TeamIdentifier=$APPLE_TEAM_ID"
  printf '%s\n' "$details" | grep -Eq '^CodeDirectory .*flags=.*runtime'
  cli_details=$(/usr/bin/codesign --display --verbose=4 "$cli" 2>&1)
  [[ "$(sed -n '/^Authority=/p' <<< "$cli_details")" == "$(sed -n '/^Authority=/p' <<< "$details")" ]]
  grep -Fqx "TeamIdentifier=$APPLE_TEAM_ID" <<< "$cli_details"
  grep -Eq '^CodeDirectory .*flags=.*runtime' <<< "$cli_details"
  /usr/bin/xcrun stapler validate "$app"
  /usr/sbin/spctl --assess --type execute --verbose=2 "$app"
fi

# The release job also has notarization credentials. Keep them out of the CLI.
cli_version=$(env -i PATH=/usr/bin:/bin "$cli" --version)
python3 - "$cli_version" <<'PYTHON'
import sys
import tomllib

with open("Cargo.lock", "rb") as lock:
    sdk, = (p for p in tomllib.load(lock)["package"] if p["name"] == "hellas-sdk")
revision = sdk["source"].split("#")[1]
if sys.argv[1] != f"hellas {revision}":
    raise SystemExit(f"Bundled CLI {sys.argv[1]!r} does not match locked hellas-sdk {revision}")
PYTHON
cli_help=$(env -i PATH=/usr/bin:/bin "$cli" --help)
grep -Fq 'Hellas node CLI' <<< "$cli_help"
