# Makes $ATTND a script that calls the program in $ROOT/r as an install would, with the sizes and sums of what it sends.
# Every KEY=VALUE changes one flag, KEY= leaves it out, and extra=... adds words. The programs that it leaves in HOME are
# replaced by a word on whether they are what was sent, as those of Go and Rust differ.
command=$1; shift
mkdir -p "$ROOT/r" "$HOME/bin"
mv "$ATTND" "$ROOT/r/attnd"; cp "$ROOT/r/attnd" "$ROOT/sent-attnd"
printf 'the cli' > "$ROOT/r/attn"; printf 'the host' > "$ROOT/r/attn-pty-host"
{
  echo '#!/usr/bin/bash'
  printf 'declare -A flags changed; command=%q; extra=()\n' "$command"
  for change in "$@"; do
    case $change in
      extra=*) printf 'extra+=(%q)\n' "$(printf %s "${change#extra=}")" ;;
      *) printf 'changed[%q]=%q\n' "${change%%=*}" "${change#*=}" ;;
    esac
  done
  cat <<'END'
r=$(dirname "$(dirname "$0")")/r
sum() { sha256sum "$1" | cut -d' ' -f1; }
size() { stat -c %s "$1"; }
flags=([size]=$(size $r/attnd) [sha256]=$(sum $r/attnd) [cli]=$r/attn [cli-size]=7 [cli-sha256]=$(sum $r/attn)
  [host]=$r/attn-pty-host [host-size]=8 [host-sha256]=$(sum $r/attn-pty-host) [target]=$HOME/bin/attn
  [build]="{\"version\":\"1.2.3\",\"source_fingerprint\":\"tree:abc\",\"protocol_version\":\"$($r/attnd --protocol-version)\"}")
for name in "${!changed[@]}"; do flags[$name]=${changed[$name]}; done
args=()
for name in "${!flags[@]}"; do [ -z "${flags[$name]}" ] || args+=("--$name=${flags[$name]}"); done
"$r/attnd" "$command" "${args[@]}" "${extra[@]}"
code=$?
find "$HOME" -name 'attnd*' -type f | while read -r file; do
  if cmp -s "$file" "$r/../sent-attnd"; then
    # The file can be one with the comparer's own program, so it is not written to.
    mode=$(stat -c %a "$file"); rm "$file"; echo sent > "$file"; chmod "$mode" "$file"
  fi
done
ls "$r" > "$HOME/left"
exit $code
END
} > "$ATTND"
chmod 755 "$ATTND"
