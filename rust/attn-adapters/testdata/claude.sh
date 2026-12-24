#!/bin/sh
# Stands in for claude: plays the file "play" beside it, and logs its arguments, its environment and what it read.
here=${0%/*}
if [ "$1" = --version ]; then
	cat "$here/version"
	exit
fi
printf '%s\0' "$@" >"$here/argv"
env >"$here/env"
exec 3<"$here/play"
while IFS= read -r step <&3; do
	rest=${step#?}
	name=${rest%% *}
	case $step in
	'<'*)
		IFS= read -r line || exit 0
		printf '%s\n' "$line" >>"$here/said"
		id=${line#*'"request_id":"'}
		eval "id_$name=\${id%%\\\"*}"
		;;
	'>'*)
		text=${rest#* }
		eval "id=\${id_$name-}"
		case $text in
		*@id@*) printf '%s%s%s\n' "${text%%@id@*}" "$id" "${text#*@id@}" ;;
		*) printf '%s\n' "$text" ;;
		esac
		;;
	'!'*) printf '%s\n' "$rest" >&2 ;;
	'.'*) cat >>"$here/said" ;;
	'?'*) ls "$here/../tmp" >"$here/tmp" ;;
	'x'*) exit "$rest" ;;
	esac
done
