# Settings

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the settings requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `apply_flag_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-apply_flag_settings`)
- `reload_output_styles`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_output_styles`)
- `reload_plugins`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_plugins`)
- `reload_skills`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_skills`)
- `update_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-update_settings`)
