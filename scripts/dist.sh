#!/usr/bin/env bash
# Put VDITerm.exe in a folder of Windows, from WSL: dist.sh <VDITerm.exe> <place>
set -euo pipefail
program=$1 target=$2
mkdir -p "${target%/*}"
# Windows lets a running program be renamed but not overwritten.
[ -e "$target" ] && mv -f "$target" "$target.old"
cp "$program" "$target"
# One that is still running stays until the next time.
rm -f "$target.old" || true
