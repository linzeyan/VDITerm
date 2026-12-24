#!/usr/bin/env bash
# Put the files of a release in a folder: package.sh <VDITerm.exe> <version> <folder>
# The zip is what people and the updater download; latest.txt tells the updater the version and the SHA-256 of the
# program inside.
set -euo pipefail
program=$1 version=$2 folder=$3
mkdir -p "$folder"
rm -f "$folder"/vditerm-*-windows-amd64.zip "$folder/latest.txt"
zip -9 -j -X "$folder/vditerm-$version-windows-amd64.zip" "$program" "$(dirname "$0")/../LICENSE"
(echo "$version"; cd "$(dirname "$program")" && sha256sum "$(basename "$program")") >"$folder/latest.txt"
cat "$folder/latest.txt"
