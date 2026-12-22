use attn_ui::Tokens;
use attn_ui::blocks::{Block, Prose, Section, SettingRow, Status};
use attn_ui::system::{Button, Tone, tag};
use rune::{El, Tx};

use super::autosave;
use super::controls::{SettingField, segmented, setting_switch};
use crate::{State, setting};

pub(crate) const EDITOR: &str = "editor_executable";
pub(crate) const EDITOR_IN_TERMINAL: &str = "editor_in_terminal_enabled";
pub(super) const PROJECTS_DIRECTORY: &str = "projects_directory";
pub(super) const NOTEBOOK_ROOT: &str = "notebook.root";
const NOTEBOOK_ROOT_EFFECTIVE: &str = "notebook.root.effective";
const WORKTREE_SWEEP: &str = "worktree_sweep_enabled";
const WORKTREE_SWEEP_DIRTY: &str = "worktree_sweep_dirty_enabled";
const OPEN_SENT_FILES: &str = "open_sent_files_enabled";
const AGENT_EDITS: &str = "notebook.agent_edits";

const AGENT_EDIT_CHOICES: &[(&str, &str)] = &[
    ("suggest_all", "Suggest all"),
    ("suggest_on_yours", "Suggest on my text"),
    ("apply_all", "Apply all"),
];

fn idle_days(state: &State) -> &str {
    state
        .facts
        .settings
        .get(super::experimental::WORKTREE_CLEANUP_IDLE_DAYS)
        .map_or("14", String::as_str)
}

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
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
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
    let mut locations = Section::new("settings.block.locations", "Locations")
        .description("Where attn opens files, clones repositories and keeps your Notebook.")
        .push(
            SettingField::new(EDITOR, "Editor")
                .placeholder("$EDITOR")
                .hint("The editor used when opening files.")
                .build(state, t),
        )
        .push(
            SettingRow::new(
                "settings.row.editor-in-terminal",
                "Run the editor in a terminal",
                "For an editor such as nvim. Opening a text file from a terminal, or running Open in editor, starts the editor in a new terminal beside yours. Markdown still opens in attn. With the Editor field empty, the shell's $EDITOR runs, else its $VISUAL.",
                setting_switch(state, EDITOR_IN_TERMINAL, "Run the editor in a terminal", t),
            )
            .build(t),
        )
        .push(
            SettingField::new(PROJECTS_DIRECTORY, "Projects directory")
                .placeholder("/Users/you/projects")
                .hint("Where Git repositories are cloned and opened in worktrees.")
                .action(browse_button(PROJECTS_DIRECTORY, "Select Projects Directory", t))
                .build(state, t),
        );
    if state.facts.profile_settings_ready {
        let effective = state
            .facts
            .settings
            .get(NOTEBOOK_ROOT_EFFECTIVE)
            .filter(|root| !root.is_empty())
            .map(|root| {
                Prose::hint("settings.notebook.effective", "This profile uses:")
                    .code(root.clone())
                    .build(t)
            });
        locations = locations
            .push(
                SettingField::new(NOTEBOOK_ROOT, "Notebook folder")
                    .placeholder("~/attn-notebook")
                    .hint("Your durable Notebook: dated journals, the knowledge base and seed files, as plain markdown you own. Each profile has its own folder, synced with outposts. Changing it points attn at the new folder; your existing notes are not moved, so move or sync the folder yourself to bring them along. Leave blank for ~/attn-notebook, separate per instance.")
                    .action(browse_button(NOTEBOOK_ROOT, "Select Notebook Folder", t))
                    .build(state, t),
            )
            .push_all(effective);
    } else {
        locations = locations.push(
            Status::new(
                "settings.notebook.loading",
                "Loading Notebook folder…",
                true,
            )
            .build(t),
        );
    }
    let mut page = vec![locations.build(t)];
    page.extend(super::openers::section(state, t));
    page.extend([
        Section::new("settings.block.worktree-sweep", "Worktree sweep")
            .description(format!("Reclaims worktrees whose work has landed. A worktree is only removed when it has been idle for {} days (Idle days before cleanup, in Experimental), has no uncommitted or stashed changes, has nothing unpushed beyond what merged, holds no live session or open seed, and its branch is on the repository's integration branch — as a merged pull request, as an ancestor, or with an identical tree. Everything it keeps says why, and every removal lands in the sweep log and as a note on the seeds that worked there. On by default.", idle_days(state)))
            .push(
                SettingRow::new(
                    "settings.row.worktree-sweep",
                    "Reclaim merged worktrees in the background",
                    "Turning it off stops removals; the daemon keeps refreshing worktree state so the Worktrees list in the ledger surface stays accurate, and the keep pins you set stay set.",
                    setting_switch(
                        state,
                        WORKTREE_SWEEP,
                        "Reclaim merged worktrees in the background",
                        t,
                    ),
                )
                .build(t),
            )
            .push(
                SettingRow::new(
                    "settings.row.worktree-sweep-dirty",
                    "Save unfinished changes before removing",
                    "Lets automatic cleanup save a worktree's uncommitted and untracked files into its repository's local Git, under refs/attn/worktrees/, where anyone who can read the repository can read them; nothing is pushed, and restore puts them back. Off by default. Today automatic cleanup keeps every worktree with unfinished changes, whatever this says. Turning this or the sweep off never stops a saved worktree from coming back.",
                    setting_switch(
                        state,
                        WORKTREE_SWEEP_DIRTY,
                        "Save unfinished changes before removing",
                        t,
                    ),
                )
                .build(t),
            )
            .build(t),
        Section::new("settings.block.sent-files", "Sent files")
            .description("When an agent hands you a file with its send-file tool, attn opens the ones it can show as desktop tiles. On by default.")
            .push(
                SettingRow::new(
                    "settings.row.sent-files",
                    "Open files agents send you",
                    "A markdown file an agent sends opens as a live-reloading tile beside its terminal, so you see it without hunting through the transcript. File types attn cannot show are left alone.",
                    setting_switch(state, OPEN_SENT_FILES, "Open files agents send you", t),
                )
                .build(t),
            )
            .build(t),
        Section::new("settings.block.agent-edits", "Agent edits to your notes")
            .description("Default edit policy when starting a Collab session on a markdown document. Invited agents calling doc_edit either apply edits live with attribution or hold them as suggestion cards you accept or dismiss in the margin rail. Suggest on my text holds edits that change text you wrote and applies the rest.")
            .push(Block::control(
                "settings.agent-edits",
                segmented(
                    AGENT_EDITS,
                    "Agent edits",
                    AGENT_EDIT_CHOICES,
                    agent_edit_choice(state),
                    t,
                    |state, value, tx| autosave::apply(state, AGENT_EDITS, value, tx),
                ),
            ))
            .build(t),
    ]);
    page
}

pub(super) fn pills(state: &State, t: &Tokens) -> Vec<El> {
    let saved = state
        .facts
        .settings
        .get(PROJECTS_DIRECTORY)
        .map_or("", String::as_str);
    let edited = state.window.settings.autosave.draft(PROJECTS_DIRECTORY) != saved;
    let open = setting::on(&state.facts.settings, OPEN_SENT_FILES);
    let (projects, projects_tone) = if edited {
        ("project path edited", Tone::Warn)
    } else {
        ("project path saved", Tone::Good)
    };
    let (sent, sent_tone) = if open {
        ("sent files open", Tone::Good)
    } else {
        ("sent files ignored", Tone::Neutral)
    };
    vec![
        El::from(tag(
            "settings.pill.desktop.projects",
            projects,
            projects_tone,
            t,
        ))
        .role("status"),
        El::from(tag("settings.pill.desktop.sent-files", sent, sent_tone, t)).role("status"),
    ]
}
