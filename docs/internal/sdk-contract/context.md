# Context

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the context requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `get_context_usage`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `context/probe-wire.control_request-get_context_usage`)
