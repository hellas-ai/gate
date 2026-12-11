#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/.."
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
  aarch64-apple-darwin|x86_64-apple-darwin) ;;
  *) printf 'Expected a macOS architecture, got %s\n' "$target" >&2; exit 1 ;;
esac

# Build the actual Hellas CLI at the same revision as Gate's control SDK.
pin=$(sed -nE 's|^hellas-sdk = \{ git = "(https://github.com/hellas-ai/hellas)", rev = "([0-9a-f]{40})".*|\1 \2|p' src-tauri/Cargo.toml)
read -r repository revision <<< "$pin"
test -n "$revision"
cli_root="$PWD/target/bundled-cli/$revision/$target"
cargo install --git "$repository" --rev "$revision" --locked --target "$target" \
  --root "$cli_root" --bin hellas hellas-cli
cp "$cli_root/bin/hellas" "$cli_root/bin/hellas-$target"

# Supply the external binary only for bundle builds. cargo test and
# tauri dev can build Gate on macOS without first building the sidecar.
config=$(python3 -c 'import json,sys; print(json.dumps({"bundle": {"externalBin": [sys.argv[1]]}}))' "$cli_root/bin/hellas")
cargo tauri build --target "$target" --bundles app --config "$config" -- --locked
