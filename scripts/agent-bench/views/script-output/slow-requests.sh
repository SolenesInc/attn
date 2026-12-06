#!/bin/sh
cd "$(dirname "$0")"
printf '%-17s %8s %11s\n' endpoint requests slowest_ms
tail -n +2 requests.csv | awk -F, '{ n[$1]++; if ($2 + 0 > max[$1] + 0) max[$1] = $2 } END { for (e in n) printf "%-17s %8d %11d\n", e, n[e], max[e] }' | sort -k3 -nr
