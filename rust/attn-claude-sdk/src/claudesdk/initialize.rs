use super::opt::{Raw, Record, to_raw};
use super::*;

/// What the initialize request's fields are built from.
pub(super) struct Source<'a> {
    pub options: &'a Options,
    pub manifests: Option<Raw>,
}

/// One field of the initialize request, named by its manifest row; build gives its value when the request carries it.
pub struct InitField {
    pub row: &'static str,
    pub family: &'static str,
    build: fn(&Source) -> Option<Raw>,
}

macro_rules! initialize_table {
    ($(($field:literal, $family:literal, $build:expr)),* $(,)?) => {
        pub const INITIALIZE_TABLE: &[InitField] = &[
            $(InitField {
                row: concat!("member:SDKControlInitializeRequest.", $field),
                family: $family,
                build: $build,
            }),*
        ];
    };
}

initialize_table![
    ("subtype", "control", |_| init_subtype()),
    ("systemPrompt", "spawn", |s| init_system_prompt(s.options)),
    (
        "appendSystemPrompt",
        "spawn",
        |s| init_append_system_prompt(s.options)
    ),
    ("excludeDynamicSections", "spawn", |s| {
        init_exclude_dynamic_sections(s.options)
    }),
    ("systemPromptSnapshot", "spawn", |s| {
        init_system_prompt_snapshot(s.options)
    }),
    ("agentProgressSummaries", "background", |s| {
        init_agent_progress_summaries(s.options)
    }),
    ("agents", "settings", |s| init_agents(s.options)),
    ("askWhenAutoModeCannotCheck", "permissions", |s| {
        init_ask_when_auto_mode_cannot_check(s.options)
    }),
    ("forwardSubagentText", "spawn", |s| {
        init_forward_subagent_text(s.options)
    }),
    ("hooks", "hooks", |s| init_hooks(s.options)),
    ("jsonSchema", "spawn", |s| init_json_schema(s.options)),
    ("mcpServers", "mcp", |s| init_mcp_servers(s.options)),
    ("perTaskStopAffordance", "background", |s| {
        init_per_task_stop_affordance(s.options)
    }),
    ("planModeInstructions", "permissions", |s| {
        init_plan_mode_instructions(s.options)
    }),
    ("plugins", "settings", |s| init_plugins(s.options)),
    ("promptSuggestions", "spawn", |s| init_prompt_suggestions(
        s.options
    )),
    ("sdkMcpServerConfigs", "mcp", |s| {
        init_sdk_mcp_server_configs(s.options)
    }),
    ("sdkMcpServerManifests", "mcp", |s| s.manifests.clone()),
    ("sdkMcpServerManifestsOrigin", "mcp", |_| None),
    ("sdkMcpServers", "mcp", |s| init_sdk_mcp_servers(s.options)),
    ("settings", "settings", |s| init_settings(s.options)),
    ("skills", "settings", |s| init_skills(s.options)),
    ("supportedDialogKinds", "mcp", |s| {
        init_supported_dialog_kinds(s.options)
    }),
    ("title", "sessions", |s| init_title(s.options)),
    ("toolAliases", "spawn", |s| init_tool_aliases(s.options)),
];

pub(super) async fn initialize_request(o: &Options) -> Raw {
    let source = Source {
        options: o,
        manifests: init_sdk_mcp_server_manifests(o).await,
    };
    let mut request = Record::new();
    for field in INITIALIZE_TABLE {
        if let Some(value) = (field.build)(&source) {
            request.push(field_name(field.row), value);
        }
    }
    to_raw(&request)
}

fn field_name(row: &str) -> &str {
    row.rsplit_once('.').map_or(row, |(_, name)| name)
}

pub(super) fn optional(value: &Option<impl serde::Serialize>) -> Option<Raw> {
    value.as_ref().map(to_raw)
}
