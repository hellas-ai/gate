#!/usr/bin/env bash
set -euo pipefail

cd -- "$(dirname -- "$0")/.."
target=${1:-$(rustc -vV | sed -n 's/^host: //p')}
case "$target" in
  aarch64-apple-darwin|x86_64-apple-darwin) ;;
  *) printf 'Expected a macOS architecture, got %s\n' "$target" >&2; exit 1 ;;
esac

# Build the actual Hellas CLI at the same revision as Gate's control SDK.
revision=$(python3 -c 'import tomllib; print(tomllib.load(open("src-tauri/Cargo.toml", "rb"))["dependencies"]["hellas-sdk"]["rev"])')
[[ "$revision" =~ ^[0-9a-f]{40}$ ]]
cli_root="$PWD/target/bundled-cli/$revision/$target"
GIT_REV="$revision" cargo install --git https://github.com/hellas-ai/hellas --rev "$revision" --locked --target "$target" \
  --root "$cli_root" --bin hellas --force hellas-cli
cp "$cli_root/bin/hellas" "$cli_root/bin/hellas-$target"

# Supply the external binary only for bundle builds. cargo test and
# tauri dev can build Gate on macOS without first building the sidecar.
config=$(python3 -c 'import json,sys; print(json.dumps({"bundle": {"externalBin": [sys.argv[1]]}}))' "$cli_root/bin/hellas")
cargo tauri build --target "$target" --bundles app --config "$config" -- --locked
