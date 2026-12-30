#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
rev=abd0af5aa35ed07c923653bd4550939d1ad1643e
git submodule update --init --recursive
[[ $(git -C custom/shorin-arch-setup rev-parse HEAD) == "$rev" ]]
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked
cargo build --release --locked
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir -p "$out/custom/shorin-arch-setup"
install -m755 "target/release/next-elvara-installer" "$out/ElvaraInstaller"
git -C custom/shorin-arch-setup archive "$rev" | tar -xf - -C "$out/custom/shorin-arch-setup"
tar -czf next-elvara-installer.tar.gz -C "$out" ElvaraInstaller custom
