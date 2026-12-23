# Settings

How the SDK at the pin hands the CLI its setting layers, managed settings, plugins, skills and agents, and what the methods that change them on a running query send. It also answers the settings requests a CLI sends it. Each statement cites the scenario, the probe or the sweep case (`corpus/sweep.jsonl`) that shows it. The sweep holds every `Options` value alone and beside each other field.

## Setting sources pick the files, and the flag layer wins

- `settingSources` gives `--setting-sources=` with the sources joined by commas. An empty list gives `--setting-sources=` and the CLI reads no settings file: the turn runs on the default model, not the project file's. With `project`, alone or among all three, the project file's model is used. (scenario `settings/setting-layers`)
- `settings` as an object or a JSON string goes on the command line as `--settings` with the JSON as the next argument, and its model wins over the project file's. (scenario `settings/setting-layers`)
- A `settings` value that starts with `-` is joined as `--settings=<value>`. (sweep `settings#3`)
- A `settings` string that does not parse as JSON, such as `{"model": ` or `{"model": }`, is not refused, though changelog 0.3.330#7 says it is. It goes on the command line as `--settings <string>`, as a file path does, also under `settingsDelivery: 'initialize'`. (scenario `settings/unparseable-settings-string`)
- A `settings` object goes as given, in its own key order, with every value of each enum in `Settings`: the SDK refuses none, and none changes another flag or initialize field. (sweep `settings#5` to `settings#11`, `settings+settingsDelivery#10` to `#23`)
- With `settingsDelivery: 'initialize'`, an object or a JSON string goes in initialize as the `settings` object, and the CLI starts with `--await-initialize --initialize-fields=settings`. Its initialize answer carries `settings_applied: true`, and the turn runs on that object's model. (scenario `settings/settings-by-initialize`)
- An initialize answer without `settings_applied`, or with `settings_applied: false`, makes the SDK refuse the session (changelog 0.3.345#1). It writes no prompt, and the query fails with an `Error` that has no `errorClass`. (scenarios `settings/initialize-settings-unconfirmed`, `settings/initialize-settings-refused`) The SDK ends stdin and signals the CLI as after an [MCP refusal](lifecycle.md#start-fails-on-an-exit-a-timeout-or-a-refusal). (scenario `settings/initialize-settings-unconfirmed-stubborn-cli`)
- Under `startup()` the same refusal rejects `startup()` with an `Error` that has no `errorClass`. (scenario `settings/startup-settings-unconfirmed`)
- `sandbox` merges into the settings object as its `sandbox` key, delivered the same way. Alone, it goes on the command line as `--settings {"sandbox": ...}`. (scenario `settings/settings-by-initialize`)
- When the settings object holds its own `sandbox`, a settings `filesystem.allowRead` entry at or inside a path the option closes to reads is dropped and the other entries stay. The option closes the paths of its `filesystem.denyRead`, `filesystem.deny` and `filesystem.ask`; an entry of the last two is a path or an object whose `path` is one or a list, and one with `access: "write"` closes nothing. For example, `/srv/data` and `/srv/data/public` go beside `/srv/data`, `/srv/datum` stays. A `~` entry follows the same rule: `~/.ssh/config` goes beside a `denyRead` of `~/.ssh`, and `~/keys` stays beside `/srv/data`. An entry with a `*`, `?` or `[` goes when the folder before that character holds a closed path: `/srv/*/public` and `/srv/data/**` go beside `/srv/data`, `/srv/ok/**` stays. A relative entry goes beside any closed path: `secrets/key` beside `/srv/data` leaves `allowRead: []`. Paths compare with `.`, `..` and repeated slashes resolved, and a closed path ending in `/**` closes the folder before it; any other wildcard in a closed path is a plain character. An `allowRead` in the option replaces the settings list. `filesystem.ask`, `filesystem.deny`, `filesystem.denyRead`, `filesystem.denyWrite`, `network.deniedDomains` and `credentials.files` from both are combined, the settings entries first, and of equal strings only the first stays, while equal objects all stay (changelog 0.3.345#8, 0.3.346#10). (scenarios `settings/sandbox-merge-exceptions`, `settings/sandbox-merge-drops`, `settings/sandbox-merge-ask`)
- In that merge the option's restrictions also drop settings values that would undo them (scenario `settings/sandbox-merge-drops`):
  - a settings `filesystem.disabled: true`, when the option sets `filesystem` with any key or as `{}`, a `credentials.files` entry, `deny` or `mask`, or `credentials.preset: 'standard'`; the last two leave `filesystem` empty. It stays beside an option that sets only `network` (`allowedDomains`, `deniedDomains` or `allow`), `credentials.preset: 'none'`, `credentials.envVars`, `credentials: {}` or `credentials.files: []`. An option that sets `filesystem.disabled` itself, `true` or `false`, gives its own value, and its `filesystem.disabled: true` stays beside its `credentials.files`;
  - a settings `limits`, on the same triggers: the option's `filesystem` with any key or as `{}`, its `filesystem.disabled: true` included, a `credentials.files` entry, `deny` or `mask`, or `credentials.preset: 'standard'`. It stays beside `network.allowedDomains`, `network.deniedDomains`, `network.allow`, `credentials.preset: 'none'`, `credentials.envVars`, `credentials: {}`, `credentials.files: []` or `enabled: true` alone;
  - a settings `network.allow` or `network.allowedDomains`, when the option sets either of them;
  - a settings `network.httpProxyPort`, `network.socksProxyPort` and `network.trustGitOverSsh`, when the option sets `network.allowedDomains`, `network.deniedDomains`, `network.allow` or `network.strictAllowlist: true`. A port the option sets itself is the option's;
  - a settings `filesystem.allow` or `filesystem.allowWrite`, when the option sets either of them.
- Beside an option of `enabled: true` alone nothing is dropped: relative and `~` `allowRead` entries, `filesystem.disabled`, `limits`, `network.allow` and a proxy port all stay. (scenario `settings/sandbox-merge-drops`)
- `extraArgs.settings`, a JSON string, beside `sandbox` gives one `--settings`: the string's object with the `sandbox` key added. (scenario `settings/sandbox-merge-drops`)
- `sandbox` with `enabled: true` and no `failIfUnavailable` is sent with `failIfUnavailable: true`. (sweep `sandbox#0`)
- A `settings` file path stays on the command line as `--settings <path>`, also under `settingsDelivery: 'initialize'`, and the turn runs on the file's model. (scenario `settings/settings-by-initialize`)
- The refusal of a `settings` file path beside `sandbox` ([spawn](spawn.md#some-options-are-refused-before-a-cli-starts)) is an `Error` with no `errorClass`. (scenario `spawn/refused-options`)
- `managedSettings` goes on the command line as `--managed-settings` with the JSON as the next argument, also when `settings` go by initialize. (scenario `settings/managed-settings`)

## Plugins go by flag or by initialize

- Each local plugin gives `--plugin-dir=<path>`, or `--plugin-dir-no-mcp=<path>` with `skipMcpDiscovery`. With `pluginDelivery: 'initialize'` the list goes in initialize as `plugins`, the CLI starts with `--await-initialize`, and its answer carries `plugins_applied: true`. (scenario `settings/plugins-by-argv-and-initialize`)
- Plugins keep the option's order, each with its own flag, so `--plugin-dir=` and `--plugin-dir-no-mcp=` interleave. `skipMcpDiscovery: false` gives `--plugin-dir=`, as leaving it out does. (scenario `settings/plugins-mixed-mcp-discovery`)
- With `CLAUDE_CODE_SYNC_PLUGIN_INSTALL=1` in the settings' `env` and an enabled plugin from a directory marketplace, the CLI writes `system/plugin_install` `started` before its initialize answer, then `installed` and `completed`, then `system/commands_changed`, all before `system/init`. (scenario `settings/plugin-install`)

## Skills become allowedTools entries, and agents go in initialize

- `skills` as a list gives `--allowedTools=Skill(<name>),...` and goes in initialize as `skills`. `'all'` gives `--allowedTools=Skill` and nothing in initialize. An empty list gives no flag and `skills: []` in initialize. (scenario `settings/skills-and-agents`)
- `query()` throws a `TelemetrySafeError` before it starts a CLI on the skill name `a,b=c`, alone or beside `-dash`. `-dash` alone passes, as `--allowedTools=Skill(-dash)` and `skills: ["-dash"]` in initialize. (scenario `settings/skills-one-bad-name-each`, sweep `skills#3`)
- Beside `allowedTools`, the `Skill(<name>)` entries come after the caller's in the same `--allowedTools=` flag, in the skills' order. An entry the caller already gave is not added again, but `Skill(pdf)` is added beside a plain `Skill`. `'all'` adds `Skill` unless `allowedTools` holds it. (scenario `settings/allowed-tools-and-skills`)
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
