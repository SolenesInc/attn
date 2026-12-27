//! The table of what each harness can do, in the guide. The land gate runs it for a change of what this names:
//! attn-adapters/src, attn-harness/src, attn-foundation/src/setting.

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::setting;
use attn_harness::harness::{Adapter, AdapterFacts, Kind, Recovery};
use attn_rt::CancelCtx;

pub const BEGIN: &str = "<!-- BEGIN GENERATED HARNESS TABLE -->\n";
pub const END: &str = "<!-- END GENERATED HARNESS TABLE -->";

struct Column {
    id: String,
    name: String,
    kind: Kind,
    adapter: Arc<dyn Adapter>,
}

fn columns(settings: BTreeMap<String, String>) -> Vec<Column> {
    let mut harnesses = super::daemon::harnesses(settings);
    harnesses.sort_by(|a, b| a.id.cmp(&b.id));
    let of_harness = |harness: &attn_harness::harness::Harness| {
        let columns = harness.adapters().map(|(kind, adapter)| Column {
            id: harness.id.clone(),
            name: harness.display_name.clone(),
            kind,
            adapter,
        });
        columns.collect::<Vec<_>>()
    };
    harnesses.iter().flat_map(of_harness).collect()
}

async fn offered(settings: BTreeMap<String, String>) -> Vec<bool> {
    let mut offered = Vec::new();
    for column in columns(settings) {
        offered.push(
            column
                .adapter
                .health(&CancelCtx::background())
                .await
                .offered,
        );
    }
    offered
}

fn all_on() -> BTreeMap<String, String> {
    let on = |setting: &setting::Setting| (setting.key.to_string(), "true".to_string());
    setting::features().map(on).collect()
}

/// For each column, whether a new install offers it, or else the settings without which none does.
async fn offered_by_default() -> Vec<String> {
    let defaults = |setting: &setting::Setting| (setting.key.to_string(), setting.default.into());
    let by_default = offered(setting::all().map(defaults).collect()).await;
    let with_all = offered(all_on()).await;
    let mut needs = vec![Vec::new(); by_default.len()];
    for setting in setting::features() {
        let mut settings = all_on();
        settings.insert(setting.key.to_string(), "false".into());
        for (column, offered) in offered(settings).await.into_iter().enumerate() {
            if !offered {
                needs[column].push(format!("`{}`", setting.key));
            }
        }
    }
    let told = |column: usize| match (by_default[column], with_all[column]) {
        (true, _) => "Yes".into(),
        (false, true) => format!("Experimental ({})", needs[column].join(", ")),
        (false, false) => "No".into(),
    };
    (0..by_default.len()).map(told).collect()
}

fn yes(is: bool) -> String {
    if is { "Yes" } else { "No" }.into()
}

fn executable(column: &Column, facts: &AdapterFacts) -> String {
    let executable = &facts.executable;
    if executable.default.is_empty() {
        return "No".into();
    }
    format!(
        "`{}_{}_executable` (`{}`, default `{}`)",
        column.id, column.kind, executable.env, executable.default
    )
}

fn auto_approve(facts: &AdapterFacts) -> String {
    let options = &facts.options;
    match (options.auto_approve, options.auto_approve_unreviewed) {
        (true, true) => "Yes (unreviewed)",
        (true, false) => "Yes",
        (false, true) => "Automations only (unreviewed)",
        (false, false) => "No",
    }
    .into()
}

fn recovery(facts: &AdapterFacts) -> String {
    match facts.recovery {
        Recovery::ByServer => "From server",
        Recovery::ByTerminal => "From terminal claims",
    }
    .into()
}

pub async fn table() -> String {
    let offered = offered_by_default().await;
    let columns = columns(BTreeMap::new());
    let facts: Vec<AdapterFacts> = columns
        .iter()
        .map(|column| column.adapter.facts())
        .collect();
    let mut table = String::from("| Capability |");
    for column in &columns {
        table += &format!(" {} ({}) |", column.name, column.kind);
    }
    table += &format!(" Plugin harness |\n|{}\n", "---|".repeat(columns.len() + 2));
    let mut row = |label: &str, cell: &dyn Fn(usize) -> String, plugin: &str| {
        let cells: Vec<String> = (0..columns.len()).map(cell).collect();
        table += &format!("| {label} | {} | {plugin} |\n", cells.join(" | "));
    };
    row(
        "Offered by default",
        &|at| offered[at].clone(),
        "While plugin is connected",
    );
    row(
        "Executable setting",
        &|at| executable(&columns[at], &facts[at]),
        "Owned by plugin (optional `<harness>_terminal_executable`)",
    );
    row(
        "Resume closed session",
        &|at| yes(facts[at].options.resume),
        "Declared (`resume`)",
    );
    row(
        "YOLO approval bypass",
        &|at| yes(facts[at].options.yolo),
        "Declared (`yolo`)",
    );
    row("Auto-approve", &|at| auto_approve(&facts[at]), "No");
    row(
        "Automation executable override",
        &|at| yes(facts[at].options.automation_executable),
        "No",
    );
    row(
        "Initial prompt and delegation",
        &|at| yes(facts[at].options.initial_prompt),
        "Declared (`initial_prompt`)",
    );
    row(
        "Launch guidance",
        &|at| yes(facts[at].options.launch_instructions),
        "Declared (`launch_instructions`)",
    );
    row(
        "Model pin",
        &|at| yes(facts[at].options.model_pin),
        "Declared (`model_pin`)",
    );
    row(
        "Effort pin",
        &|at| yes(facts[at].options.effort_pin),
        "Declared (`effort_pin`)",
    );
    row(
        "Efforts per model",
        &|at| yes(facts[at].options.model_efforts),
        "Declared (`model_efforts`)",
    );
    row(
        "Model discovery",
        &|at| yes(facts[at].model_discovery),
        "Declared (`model_discovery`)",
    );
    row(
        "Context window cap",
        &|at| yes(facts[at].options.context_cap),
        "No",
    );
    row(
        "Automation advisor model",
        &|at| yes(facts[at].options.advisor),
        "No",
    );
    row(
        "One-shot calls (background tasks and `attn model`)",
        &|at| yes(columns[at].adapter.one_shot().is_some()),
        "No",
    );
    row(
        "Session activity lines",
        &|at| yes(facts[at].activity),
        "No",
    );
    row(
        "Lost-terminal state recovery",
        &|at| recovery(&facts[at]),
        "From terminal claims",
    );
    row(
        "Folder trust pre-check",
        &|at| yes(columns[at].adapter.trust().is_some()),
        "No",
    );
    table
}
