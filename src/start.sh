relay=$(mktemp) && head -c "$1" >"$relay" && chmod 700 "$relay" && exec "$relay" "$2" "$3" "$4"
