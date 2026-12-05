#!/bin/sh
printf '{"depth": %s}\n' "$(cat "$(dirname "$0")/depth.txt")"
