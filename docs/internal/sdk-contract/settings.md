# Settings

How the SDK at the pin (0.3.353, CLI 2.1.353) answers the settings requests a CLI sends it. Each statement cites the scenario or probe that shows it.

## Answers to requests from the CLI

Each answer probe has the scripted CLI send the request, then a `can_use_tool` that the `canUseTool` callback answers, so a request with no answer by the end of the session is silent rather than late.

- `apply_flag_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-apply_flag_settings`)
- `reload_output_styles`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_output_styles`)
- `reload_plugins`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_plugins`)
- `reload_skills`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_skills`)
- `update_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-update_settings`)
