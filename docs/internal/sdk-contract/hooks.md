# Hooks

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the hook requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `hook_callback` naming a `callback_id` the SDK did not register: an error answer, `"error":"No hook callback found for ID: <callback_id>"`, with no `error_code`. (probe `hooks/probe-wire.control_request-hook_callback`)
