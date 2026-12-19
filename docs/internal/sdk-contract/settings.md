# Settings

How the SDK at the pin (0.3.353, CLI 2.1.353) hands the CLI its setting layers, managed settings, plugins, skills and agents, and what the methods that change them on a running query send. It also answers the settings requests a CLI sends it. Each statement cites the scenario, the probe or the sweep case (`corpus/sweep.jsonl`) that shows it. The sweep holds every `Options` value alone and beside each other field.

## Setting sources pick the files, and the flag layer wins

- `settingSources` gives `--setting-sources=` with the sources joined by commas. An empty list gives `--setting-sources=` and the CLI reads no settings file: the turn runs on the default model, not the project file's. With `project`, alone or among all three, the project file's model is used. (scenario `settings/setting-layers`)
- `settings` as an object or a JSON string goes on the command line as `--settings` with the JSON as the next argument, and its model wins over the project file's. (scenario `settings/setting-layers`)
- A `settings` value that starts with `-` is joined as `--settings=<value>`. (sweep `settings#3`)
- A `settings` object goes as given, in its own key order, with every value of each enum in `Settings`: the SDK refuses none, and none changes another flag or initialize field. (sweep `settings#5` to `settings#11`, `settings+settingsDelivery#10` to `#23`)
- With `settingsDelivery: 'initialize'`, an object or a JSON string goes in initialize as the `settings` object, and the CLI starts with `--await-initialize --initialize-fields=settings`. Its initialize answer carries `settings_applied: true`, and the turn runs on that object's model. (scenario `settings/settings-by-initialize`)
- `sandbox` merges into the settings object as its `sandbox` key, delivered the same way. Alone, it goes on the command line as `--settings {"sandbox": ...}`. (scenario `settings/settings-by-initialize`)
- `sandbox` with `enabled: true` and no `failIfUnavailable` is sent with `failIfUnavailable: true`. (sweep `sandbox#0`)
- A `settings` file path stays on the command line as `--settings <path>`, also under `settingsDelivery: 'initialize'`, and the turn runs on the file's model. (scenario `settings/settings-by-initialize`)
- `managedSettings` goes on the command line as `--managed-settings` with the JSON as the next argument, also when `settings` go by initialize. (scenario `settings/managed-settings`)

## Plugins go by flag or by initialize

- Each local plugin gives `--plugin-dir=<path>`, or `--plugin-dir-no-mcp=<path>` with `skipMcpDiscovery`. With `pluginDelivery: 'initialize'` the list goes in initialize as `plugins`, the CLI starts with `--await-initialize`, and its answer carries `plugins_applied: true`. (scenario `settings/plugins-by-argv-and-initialize`)
- With `CLAUDE_CODE_SYNC_PLUGIN_INSTALL=1` in the settings' `env` and an enabled plugin from a directory marketplace, the CLI writes `system/plugin_install` `started` before its initialize answer, then `installed` and `completed`, then `system/commands_changed`, all before `system/init`. (scenario `settings/plugin-install`)

## Skills become allowedTools entries, and agents go in initialize

- `skills` as a list gives `--allowedTools=Skill(<name>),...` and goes in initialize as `skills`. `'all'` gives `--allowedTools=Skill` and nothing in initialize. An empty list gives no flag and `skills: []` in initialize. (scenario `settings/skills-and-agents`)
- `query()` throws before it starts a CLI on a skill name that is not a plain name, such as `-dash` or `a,b=c`. (sweep `skills#3`)
- `agents` go in initialize as given. `agent` gives `--agent=<name>`, and the turn runs on that agent's model. (scenario `settings/skills-and-agents`)

## Methods change settings on a running query

- `applyFlagSettings(settings)` sends `apply_flag_settings` with `settings`, and the next turn runs on its model. (scenario `settings/reload-methods`)
- `reloadSkills()` sends `reload_skills` and resolves to the CLI's skill list. `reloadOutputStyles()` sends `reload_output_styles` and resolves to `available_output_styles`. (scenario `settings/reload-methods`)
- `reloadPlugins(options)` sends `reload_plugins`, with `refuseIfBusy` as `refuse_if_busy`, `holdOnCacheImpact` as `hold_on_cache_impact` and `addPlugins` as `add_plugins`. The CLI refuses an `add_plugins` entry with a relative path, and the call throws `control_request_failed`. (scenario `settings/reload-methods`)
- `updateSettings(source, settings)` sends `update_settings` with `source` and `settings`. The CLI accepts `outputStyle` in `localSettings` and refuses `model`, and the refused call throws `control_request_failed`. (scenario `settings/reload-methods`)

## Answers to requests from the CLI

Each statement comes from an answer probe ([rule probes](../sdk-parity.md#rule-probes)).

- `apply_flag_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-apply_flag_settings`)
- `reload_output_styles`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_output_styles`)
- `reload_plugins`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_plugins`)
- `reload_skills`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-reload_skills`)
- `update_settings`: the unsupported-request error ([control](control.md#answers-to-requests-from-the-cli)). (probe `settings/probe-wire.control_request-update_settings`)
