#!/usr/bin/env bash
# Build the unit tests as a Windows program: build-unit.sh <target> <folder>
set -euo pipefail
target=$1 folder=$2
mkdir -p "$folder"
cargo-zigbuild test --release --target "$target" --bin VDITerm --no-run --message-format=json |
  python3 -I -c 'import json, sys; print([m["executable"] for m in map(json.loads, sys.stdin) if m.get("executable")][-1])' |
  xargs -I{} /bin/cp -f {} "$folder/unit.exe"
