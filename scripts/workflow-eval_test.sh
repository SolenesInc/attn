#!/usr/bin/env bash
exec node --test "$(dirname "$0")/workflow-eval/proposals.test.mjs"
