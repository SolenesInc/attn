# Context

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the context requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

- `get_context_usage`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `context/probe-wire.control_request-get_context_usage`)
