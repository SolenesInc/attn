#!/usr/bin/env bash
set -euo pipefail

exec "${ZIG:?ZIG is required}" ar "$@"
