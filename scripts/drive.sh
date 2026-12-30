#!/usr/bin/env bash
# Use real windows from WSL, one for each argument, all at once. See examples/drive.rs for what there is.
# WINDOWS is a folder on a disk of Windows, TARGET is what to build for. Logs and screenshots go to build/drive.
# PROGRAM_FILES is where "shells" finds PowerShell\7\pwsh.exe and Git\git-bash.exe, if not in C:\Program Files.
set -uo pipefail
built=target/$TARGET/release
logs=$PWD/build/drive
export WSLENV="${WSLENV:-}:PROGRAM_FILES"
case " $* " in *" updating "*) export VDITERM_RELEASES=http://127.0.0.1:47123 ;; esac
case " $* " in *" machines "*)
  export VM_RELEASES=http://127.0.0.1:47124
  # Not the one in ../vm/build, which looks for its releases on GitHub.
  mkdir -p build
  (cd ../vm && GOOS=windows GOARCH=amd64 CGO_ENABLED=0 go build -trimpath -ldflags "-s -w -X main.releases=$VM_RELEASES -X main.qemuReleases=$VM_RELEASES" -o "$OLDPWD/build/vm.exe" .) || exit
  ;;
esac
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
  watch=()
  [[ $what == machines ]] && limit=600 && watch=(python3 "$PWD/../vm/e2e/watch.py" "$logs/handles.log") && cp build/vm.exe ../vm/build/qemu-*-windows-amd64.zip "$own"
  [[ $what == soak-* ]] && limit=$((${what#soak-} * 60 + 170))
  (cd "$own" && "${watch[@]}" timeout $limit ./drive.exe "$(wslpath -w "$own/VDITerm.exe")" "$(wslpath -w "$own")" "$what" >"$logs/$i.log" 2>&1; echo "exit $?" >>"$logs/$i.log") &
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
  [[ $(tail -n 1 "$logs/$i.log") == "exit 0" ]] || failed=1
done
exit "${failed:-0}"
