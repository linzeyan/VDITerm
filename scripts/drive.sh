#!/usr/bin/env bash
# Use real windows from WSL, one for each argument, all at once. See examples/drive.rs for what there is.
# WINDOWS is a folder on a disk of Windows, TARGET is what to build for. Logs and screenshots go to build/drive.
set -uo pipefail
built=target/$TARGET/release
logs=$PWD/build/drive
case " $* " in *" updating "*) export VDITERM_RELEASES=http://127.0.0.1:47123 ;; esac
cargo zigbuild --release --target "$TARGET" --example drive && cargo zigbuild --release --target "$TARGET" || exit
rm -rf "$logs"
mkdir -p "$logs"
i=0
for what in "$@"; do
  i=$((i + 1))
  own=$WINDOWS/drive-$i
  mkdir -p "$WINDOWS" && mkdir "$own" || exit
  cp "$built/VDITerm.exe" "$built/examples/drive.exe" "$own"
  limit=170
  [[ $what == machines ]] && limit=400 && cp ../vm/build/vm.exe "$own"
  [[ $what == soak-* ]] && limit=$((${what#soak-} * 60 + 170))
  (cd "$own" && timeout $limit ./drive.exe "$(wslpath -w "$own/VDITerm.exe")" "$(wslpath -w "$own")" "$what" >"$logs/$i.log" 2>&1; echo "exit $?" >>"$logs/$i.log") &
done
wait
for own in "$WINDOWS"/drive-*; do
  mkdir -p "$logs/${own##*-}"
  mv "$own"/*.ppm "$logs/${own##*-}" 2>/dev/null
  rm -r "$own"
done
i=0
for what in "$@"; do
  i=$((i + 1))
  printf '\n%s\n' "== $what"
  cat "$logs/$i.log"
done
