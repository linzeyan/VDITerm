relay=$(mktemp) && dd bs="$1" count=1 iflag=fullblock status=none >"$relay" && chmod 700 "$relay" && exec "$relay" "$2" "$3" "$4"
