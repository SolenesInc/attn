# A stand-in language server: sh language_server.sh <log> <answers>. It writes each message it gets to the log, one a line.
# It answers a request with the file of the answers folder named as the last part of the method, or with null. A file that
# begins with ! holds an error. After "initialized" it says each line of the file "initialized".
log=$1 answers=$2
say() {
  printf 'Content-Length: %d\r\n\r\n%s' "$(printf %s "$1" | wc -c)" "$1"
}
while :; do
  length=
  while IFS= read -r line && line=${line%?} && [ -n "$line" ]; do
    length=${line#*: }
  done
  [ -n "$length" ] || exit 0
  body=$(dd bs=1 count="$length" 2>/dev/null)
  printf '%s\n' "$body" >>"$log"
  id=$(printf %s "$body" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),"method".*/\1/p')
  method=$(printf %s "$body" | sed -n 's/^{"jsonrpc":"2.0"[^m]*"method":"\([^"]*\)".*/\1/p')
  answer=null
  [ ! -f "$answers/${method##*/}" ] || answer=$(cat "$answers/${method##*/}")
  case $method in
    exit) exit 0 ;;
    initialized)
      [ ! -f "$answers/initialized" ] || while IFS= read -r line; do say "$line"; done <"$answers/initialized"
      ;;
  esac
  [ -n "$id" ] || continue
  case $answer in
    !*) say "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":${answer#!}}" ;;
    *) say "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$answer}" ;;
  esac
done
