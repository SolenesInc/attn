use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingGroup, SettingItem};
use attn_ui::system::{Button, Tone};
use rune::{El, Tx};

use super::autosave;
use super::controls::{NumberRow, TextRow, segmented, switch_row};
use crate::{State, setting};

pub(crate) const EDITOR: &str = "editor_executable";
pub(crate) const EDITOR_IN_TERMINAL: &str = "editor_in_terminal_enabled";
pub(super) const PROJECTS_DIRECTORY: &str = "projects_directory";
pub(super) const NOTEBOOK_ROOT: &str = "notebook.root";
pub(super) const NOTEBOOK_ROOT_EFFECTIVE: &str = "notebook.root.effective";
const WORKTREE_SWEEP: &str = "worktree_sweep_enabled";
const WORKTREE_SWEEP_DIRTY: &str = "worktree_sweep_dirty_enabled";
pub(super) const WORKTREE_CLEANUP_IDLE_DAYS: &str = "worktree_cleanup_idle_days";
const OPEN_SENT_FILES: &str = "open_sent_files_enabled";
const AGENT_EDITS: &str = "notebook.agent_edits";

const AGENT_EDIT_CHOICES: &[(&str, &str)] = &[
    ("suggest_all", "Suggest all"),
    ("suggest_on_yours", "Suggest on my text"),
    ("apply_all", "Apply all"),
];

fn agent_edit_choice(state: &State) -> &'static str {
    let stored = state
        .facts
        .settings
        .get(AGENT_EDITS)
        .map_or("", String::as_str);
    AGENT_EDIT_CHOICES
        .iter()
        .find(|(value, _)| *value == stored)
        .map_or("suggest_on_yours", |(value, _)| value)
}

fn browse_button(key: &'static str, title: &'static str, t: &Tokens) -> El {
    Button::new("Browse")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::folders::choose(
                state,
                crate::folders::FolderFor::Setting { key, title },
                None,
                tx,
            )
        })
        .build(t)
        .key(format!("settings.browse.{key}"))
        .label("Browse")
        .into()
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let files = SettingGroup::new("settings.block.locations", "Files")
        .row(
            TextRow::new(PROJECTS_DIRECTORY, "Projects folder")
                .placeholder("~/projects")
                .action(browse_button(
                    PROJECTS_DIRECTORY,
                    "Select Projects Directory",
                    t,
                ))
                .build(state, t),
        )
        .row(
            TextRow::new(EDITOR, "Editor")
                .placeholder("$EDITOR")
                .build(state, t),
        )
        .row(switch_row(
            state,
            "settings.row.editor-in-terminal",
            EDITOR_IN_TERMINAL,
            "Run editor in a terminal",
            t,
        ))
        .row(switch_row(
            state,
            "settings.row.sent-files",
            OPEN_SENT_FILES,
            "Open files agents send you",
            t,
        ))
        .build(t);

    let mut notebook = SettingGroup::new("settings.block.notebook", "Notebook");
    if state.facts.profile_settings_ready {
        notebook = notebook.row(
            TextRow::new(NOTEBOOK_ROOT, "Notebook folder")
                .placeholder("~/attn-notebook")
                .action(browse_button(NOTEBOOK_ROOT, "Select Notebook Folder", t))
                .copy("Per profile. Existing notes are not moved.")
                .build(state, t),
        );
        if let Some(root) = state
            .facts
            .settings
            .get(NOTEBOOK_ROOT_EFFECTIVE)
            .filter(|root| !root.is_empty())
        {
            notebook = notebook.row(
                SettingItem::code("settings.notebook.effective", "In use", root.clone())
                    .tone(Some(Tone::Neutral)),
            );
        }
    } else {
        notebook = notebook.row(
            SettingItem::fact("settings.notebook.loading", "Notebook folder", "Loading…")
                .tone(Some(Tone::Neutral)),
        );
    }
    let notebook = notebook
        .row(SettingItem::new(
            "settings.agent-edits",
            "Agent edits",
            segmented(
                AGENT_EDITS,
                "Agent edits",
                AGENT_EDIT_CHOICES,
                agent_edit_choice(state),
                t,
                |state, value, tx| autosave::apply(state, AGENT_EDITS, value, tx),
            ),
        ))
        .build(t);

    let default_days = setting::default_of(WORKTREE_CLEANUP_IDLE_DAYS);
    let worktrees = SettingGroup::new("settings.block.worktree-sweep", "Worktree cleanup")
        .row(
            switch_row(
                state,
                "settings.row.worktree-sweep",
                WORKTREE_SWEEP,
                "Remove idle worktrees automatically",
                t,
            )
            .copy("This machine only."),
        )
        .row(
            NumberRow::new(WORKTREE_CLEANUP_IDLE_DAYS, "Idle days before cleanup", 1.0)
                .placeholder(default_days)
                .unit("days")
                .copy("All machines.")
                .build(state, t),
        )
        .row(
            switch_row(
                state,
                "settings.row.worktree-sweep-dirty",
                WORKTREE_SWEEP_DIRTY,
                "Remove worktrees with unfinished changes",
                t,
            )
            .copy("This machine only. Saves changes in local Git first, never pushed."),
        )
        .build(t);

    let mut page = vec![files, notebook];
    page.extend(super::openers::section(state, t));
    page.push(worktrees);
    page
}
