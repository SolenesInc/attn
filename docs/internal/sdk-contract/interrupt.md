# Interrupt

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the interrupt requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `interrupt`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `interrupt/probe-wire.control_request-interrupt`)
- `stop_task`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `interrupt/probe-wire.control_request-stop_task`)
