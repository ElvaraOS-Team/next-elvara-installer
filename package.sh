#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
rev=abd0af5aa35ed07c923653bd4550939d1ad1643e
resources=custom/shorin-arch-setup
if [[ $(git ls-files --stage -- "$resources") == "160000 "* ]]; then
    git submodule update --init --recursive -- "$resources"
elif [[ ! -e "$resources" ]]; then
    echo "Missing gitlink. Fetching pinned Shorin resources at $rev."
    tmp=$(mktemp -d custom/.shorin.XXXXXXXX)
    trap 'rm -rf "$tmp"' EXIT
    git init -q "$tmp"
    git -C "$tmp" fetch --depth=1 https://github.com/SHORiN-KiWATA/shorin-arch-setup.git "$rev"
    git -C "$tmp" checkout -q --detach "$rev"
    mv -T "$tmp" "$resources"
    trap - EXIT
fi
if [[ ! -e "$resources/.git" || $(git -C "$resources" rev-parse HEAD) != "$rev" ||
      ! -s "$resources/resources/shorin-arch/shorin-arch.asc" ]]; then
    echo "Missing or incorrect Shorin resources. Expected $rev in $resources." >&2
    exit 1
fi
export CARGO_TARGET_DIR="$PWD/target"
cargo test --locked
cargo build --release --locked
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
mkdir -p "$out/custom/shorin-arch-setup"
install -m755 "target/release/next-elvara-installer" "$out/ElvaraInstaller"
git -C custom/shorin-arch-setup archive "$rev" | tar -xf - -C "$out/custom/shorin-arch-setup"
tar -czf next-elvara-installer.tar.gz -C "$out" ElvaraInstaller custom
