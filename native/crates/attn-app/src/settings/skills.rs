//! Settings → Skills: what attn writes into the harnesses' skill folders. attn-workflow, with
//! its own install, holds the Attn Stack, which needs it: the a-* skills the user types by name.

use attn_protocol::go_values::ATTN_STACK;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, Refusal, SettingRow, Table, TableColumns, TableRow};
use attn_ui::system::{self, Beside, Look, Tone, Type, tag, words};
use rune::{El, Tx};

use super::{autosave, controls, delegation};
use crate::{State, setting};

const KEY: &str = "attn_stack_enabled";

/// `/a-prototype`, the longest invocation, measured 72 wide at 100% text on the prototype's
/// screenshot (s-1hhnza), so the column holds it up to 160% text.
const INVOCATION_W: f32 = 120.0;

fn on(state: &State) -> bool {
    setting::on(&state.facts.settings, KEY)
}

/// Whether the Attn Stack's switch waits for attn-workflow. Turning it off stays open.
fn locked(state: &State) -> bool {
    delegation::workflow_skill_installed(state) == Some(false) && !on(state)
}

fn small(said: impl Into<String>, t: &Tokens) -> El {
    words(said.into(), Type::Small, t.text_muted).wrap()
}

fn install(state: &mut State, tx: &mut Tx) {
    delegation::install_workflow_skill(state, tx);
}

fn toggle(state: &mut State, tx: &mut Tx) {
    let next = if on(state) { "false" } else { "true" };
    autosave::apply(state, KEY, next, tx);
}

/// The skill folders the last switch-off could not clean, as the daemon named them.
fn left_behind(state: &State, t: &Tokens) -> Option<El> {
    let notice = state
        .window
        .settings
        .autosave
        .field(KEY)?
        .notice
        .as_deref()?;
    Some(small(notice, t).key(format!("settings.notice.{KEY}")))
}

/// The page: the attn-workflow card, with the Attn Stack's card inside it.
pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let installing = delegation::busy(state);
    let refusal = delegation::refusal(state);
    let control: El = match delegation::workflow_skill_installed(state) {
        Some(true) => tag("settings.skills.workflow.state", "Installed", Tone::Good, t).into(),
        Some(false) => {
            let (label, key) = match (installing, refusal) {
                (true, _) => ("Installing…", "settings.skills.workflow.install"),
                (false, Some(_)) => ("Retry", "settings.retry.attn-workflow"),
                (false, None) => ("Install attn-workflow", "settings.skills.workflow.install"),
            };
            El::from(
                system::Button::new(label)
                    .look(Look::Primary)
                    .disabled(installing)
                    .on_press_tx(install)
                    .build(t),
            )
            .key(key)
        }
        None => small("Checking…", t).key("settings.skills.workflow.state"),
    };
    let failed = refusal
        .map(|reason| Refusal::new("settings.refusal.attn-workflow", reason.to_owned()).build(t));
    vec![
        SettingRow::new(
            "settings.skills.workflow",
            "attn-workflow",
            "attn's processes and roles. Attn roles and the Attn Stack both use it.",
            control,
        )
        .note(failed)
        .nest(attn_stack(state, t))
        .build(t),
    ]
}

fn attn_stack(state: &State, t: &Tokens) -> Block {
    let locked = locked(state);
    let live = on(state);
    let switch = El::from(system::switch(
        format!("settings.feature.{KEY}"),
        controls::feature(KEY).name,
        live,
        if locked {
            Beside::Nothing
        } else {
            Beside::State
        },
        locked,
        t,
        toggle,
    ));
    let control: El = if locked {
        Inline::loose()
            .child(El::from(tag(
                "settings.skills.attn-stack.needs",
                "Needs attn-workflow",
                Tone::Neutral,
                t,
            )))
            .child(switch)
    } else {
        switch
    };
    let note = controls::refusal_beside(state, KEY, format!("settings.feature.{KEY}"), t)
        .or_else(|| left_behind(state, t))
        .or_else(|| live.then(|| small("Type /a- in Claude Code or $a- in Codex.", t)));
    SettingRow::new(
        "settings.skills.attn-stack",
        "Attn Stack",
        "Skills you type by name, such as /a-discuss.",
        control,
    )
    .note(note)
    .recessed()
    .nest(skills(live, t))
    .build(t)
}

fn skills(live: bool, t: &Tokens) -> Block {
    let mut columns = TableColumns::new("Skill").identifiers();
    let claude = columns.fixed("Claude Code", INVOCATION_W);
    let codex = columns.fixed("Codex", INVOCATION_W);
    Table::<State>::new("settings.skills.table", columns)
        .rows(ATTN_STACK.iter().map(|leaf| {
            TableRow::still(format!("settings.skills.skill.{}", leaf.name), leaf.name)
                .subtitle(leaf.description)
                .cell(claude, format!("/{}", leaf.name))
                .cell(codex, format!("${}", leaf.name))
        }))
        .dimmed(!live)
        .build(t)
}
