use attn_ui::Tokens;
use attn_ui::blocks::{Block, Prose, Section, SettingRow, Status};
use attn_ui::system::{Button, Tone, tag};
use rune::{El, Tx};

use super::autosave;
use super::controls::{SettingField, number_field, segmented, setting_switch};
use crate::{State, setting};

pub(crate) const EDITOR: &str = "editor_executable";
pub(crate) const EDITOR_IN_TERMINAL: &str = "editor_in_terminal_enabled";
pub(super) const PROJECTS_DIRECTORY: &str = "projects_directory";
pub(super) const NOTEBOOK_ROOT: &str = "notebook.root";
const NOTEBOOK_ROOT_EFFECTIVE: &str = "notebook.root.effective";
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

fn idle_window(state: &State) -> String {
    let days = state.facts.settings.get(WORKTREE_CLEANUP_IDLE_DAYS);
    match days.map_or(
        setting::default_of(WORKTREE_CLEANUP_IDLE_DAYS),
        String::as_str,
    ) {
        "1" => "1 day".to_owned(),
        days => format!("{days} days"),
    }
}

fn idle_days_row(state: &State, t: &Tokens) -> Block {
    let default = setting::default_of(WORKTREE_CLEANUP_IDLE_DAYS);
    SettingRow::new(
        "settings.row.worktree-cleanup-idle-days",
        "Idle days before cleanup",
        format!("Applies to all machines. How many days a worktree sits unused before automatic cleanup can remove it, from 1 to 365. {default} by default."),
        number_field(
            state,
            WORKTREE_CLEANUP_IDLE_DAYS,
            "Idle days before cleanup",
            default,
            1.0,
            t,
        ),
    )
    .build(t)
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
            .description(format!("Removes idle worktrees automatically after {}, or after 3 days while free disk space is under 12 GB, whether or not their branch is merged. Before removing a worktree, attn records its path, branch, and commit in the repository's local Git. The branch stays, and resuming a session recreates the worktree at the same path. Worktrees with unfinished changes stay unless Save unfinished changes before removing is on. A worktree also stays if you kept it, a session or process is using it, or attn cannot save its state. The Worktrees tab shows why each worktree stays. On by default.", idle_window(state)))
            .push(
                SettingRow::new(
                    "settings.row.worktree-sweep",
                    "Remove idle worktrees automatically",
                    "Applies to this machine only. When off, attn stops automatic removals here. The Worktrees tab still updates, and any worktrees you chose to keep stay kept.",
                    setting_switch(
                        state,
                        WORKTREE_SWEEP,
                        "Remove idle worktrees automatically",
                        t,
                    ),
                )
                .build(t),
            )
            .push(idle_days_row(state, t))
            .push(
                SettingRow::new(
                    "settings.row.worktree-sweep-dirty",
                    "Save unfinished changes before removing",
                    "Applies to this machine only. Lets automatic cleanup save a worktree's uncommitted and untracked files in local Git under refs/attn/worktrees/, where anyone who can read the repository can read them. Nothing is pushed, and restoring the worktree puts those files back. Off by default. Turning off this option or Worktree sweep never stops a saved worktree from coming back.",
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
