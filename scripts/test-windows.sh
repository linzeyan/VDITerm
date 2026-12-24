#!/usr/bin/env bash
# Run the unit tests on Windows, from WSL: test-windows.sh <unit.exe> <new folder on a disk of Windows>
set -euo pipefail
program=$1 folder=$2
mkdir -p "${folder%/*}" && mkdir "$folder"
trap 'cd / && rm -r "$folder"' EXIT
cp "$program" "$folder/unit.exe"
cd "$folder"
timeout 60 ./unit.exe
