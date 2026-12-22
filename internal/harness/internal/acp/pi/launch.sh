#!/bin/sh
exec "$ATTN_PI_COMMAND" -e "${0%/*}/attn.mjs" "$@"
