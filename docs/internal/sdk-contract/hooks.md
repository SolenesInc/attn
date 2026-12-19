# Hooks

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the hook requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

- `hook_callback` naming a `callback_id` the SDK did not register: an error answer, `"error":"No hook callback found for ID: <callback_id>"`, with no `error_code`. (probe `hooks/probe-wire.control_request-hook_callback`)
