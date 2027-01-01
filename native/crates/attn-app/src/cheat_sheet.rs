use attn_ui::Tokens;
use attn_ui::blocks::{Block, List};
use attn_ui::keycap;
use attn_ui::system::ListRow;
use rune::{El, KeyPlatform};

use crate::Action;
use crate::keymap::{Binding, Keymap};

enum Keys {
    Of(Action),
    ModifiersOf(Action, &'static str),
    Typed(&'static str, &'static [&'static str]),
}

use Keys::{ModifiersOf, Of, Typed};

struct Line {
    label: &'static str,
    keys: &'static [Keys],
    note: Option<fn(&Keymap) -> String>,
}

const fn line(label: &'static str, keys: &'static [Keys]) -> Line {
    Line {
        label,
        keys,
        note: None,
    }
}

const fn noted(label: &'static str, keys: &'static [Keys], note: fn(&Keymap) -> String) -> Line {
    Line {
        label,
        keys,
        note: Some(note),
    }
}

struct Section {
    key: &'static str,
    title: &'static str,
    lines: &'static [Line],
}

const SECTIONS: &[Section] = &[
    Section {
        key: "Make",
        title: "Open or make",
        lines: &[
            line("Note", &[Of(Action::NoteOpen)]),
            line("Browser page", &[Of(Action::BrowserOpenTile)]),
            line("Terminal", &[Of(Action::SessionNewTerminal)]),
        ],
    },
    Section {
        key: "Sessions",
        title: "Desktops & Sessions",
        lines: &[
            line("New session on this desktop", &[Of(Action::SessionNew)]),
            line("New session below", &[Of(Action::SessionNewHorizontal)]),
            line(
                "Close session, focused pane or empty desktop",
                &[Of(Action::SessionClose)],
            ),
            line(
                "Previous / next desktop (queue mode: agent in the queue)",
                &[Of(Action::SessionPrev), Of(Action::SessionNext)],
            ),
            line(
                "Back / forward through agent history",
                &[
                    Of(Action::SessionHistoryBack),
                    Of(Action::SessionHistoryForward),
                ],
            ),
            line(
                "Jump to this session's dispatcher",
                &[Of(Action::SessionOrchestrator)],
            ),
            noted(
                "Switch to desktop 1–9",
                &[ModifiersOf(Action::DesktopSelect1, "1–9")],
                |_| "The digit of the current desktop goes back to the previous one.".into(),
            ),
            noted(
                "Move this to desktop 1–9 and follow",
                &[ModifiersOf(Action::DesktopSend1, "1–9")],
                |_| "A digit with no desktop yet gets a new one.".into(),
            ),
            noted(
                "Move this to desktop 1–9",
                &[ModifiersOf(Action::DesktopSendStay1, "1–9")],
                |_| "A digit with no desktop yet gets a new one.".into(),
            ),
            noted("Desktop overview", &[Of(Action::DesktopOverview)], |_| {
                "Arrows step through tiles and desktops, Return goes there.".into()
            }),
            noted("Switch profile", &[Of(Action::ProfileSwitch)], |_| {
                "Keep the modifiers held and press it again for the next profile; let go to switch."
                    .into()
            }),
            line(
                "Go to dashboard (home)",
                &[Of(Action::SessionGoToDashboard)],
            ),
            line(
                "Jump to next waiting session",
                &[Of(Action::SessionJumpToWaiting)],
            ),
            noted(
                "Jump to the oldest automation turn",
                &[Of(Action::SessionNextRun)],
                |_| {
                    "In queue flow, settling or closing walks the rest of the automations queue, then takes you back to the queue.".into()
                },
            ),
            line("All agents", &[Of(Action::SidebarAgentList)]),
            line("Settle turn", &[Of(Action::SessionSettle)]),
            line("Asks", &[Of(Action::DockAsks)]),
            line("Toggle session priority", &[Of(Action::SessionPriority)]),
            line("Snooze this agent", &[Of(Action::SessionSnooze)]),
            noted(
                "Agent chain or pull requests",
                &[Of(Action::SessionDetails)],
                |_| "Gives a callout, or a popover under the pointer, the keyboard.".into(),
            ),
            line(
                "Stop the countdown, or keep the next turn",
                &[Of(Action::SessionCancelCountdown)],
            ),
            line("Toggle sidebar", &[Of(Action::SessionToggleSidebar)]),
            line(
                "Widen / narrow the sidebar",
                &[Of(Action::SidebarWider), Of(Action::SidebarNarrower)],
            ),
            noted(
                "Sessions list, live and closed",
                &[Of(Action::SessionsOpen)],
                |_| "Reopen a closed session from here.".into(),
            ),
        ],
    },
    Section {
        key: "Panes",
        title: "Panes & Terminals",
        lines: &[
            line("Find in terminal or document", &[Of(Action::TerminalFind)]),
            noted(
                "Label ids, links and commands on screen",
                &[Of(Action::TerminalLabelIds)],
                |_| "Hold it, then press a label's key to open what it names.".into(),
            ),
            line("New shell beside", &[Of(Action::TerminalSplitVertical)]),
            line("New shell below", &[Of(Action::TerminalSplitHorizontal)]),
            noted(
                "Move focus between panes",
                &[ModifiersOf(Action::TerminalFocusLeft, "←↑→↓")],
                |_| "Steps to the next desktop at an edge.".into(),
            ),
            line(
                "Carry tile along the row",
                &[Of(Action::ShelfCarryLeft), Of(Action::ShelfCarryRight)],
            ),
            noted(
                "Send tile to the shelf",
                &[Of(Action::ShelfSendToShelf)],
                |keymap| {
                    format!(
                        "A held tile returns with its entry, {} or a restart.",
                        label(keymap, &Action::SessionJumpToWaiting)
                    )
                },
            ),
            line("Equalize stacked tiles", &[Of(Action::ShelfEqualizeStack)]),
            line("Zoom active pane", &[Of(Action::TerminalToggleZoom)]),
            line("Focus active pane", &[Of(Action::TerminalToggleMaximize)]),
            line("Focus utility terminal", &[Of(Action::TerminalOpen)]),
            line("New browser tab", &[Of(Action::BrowserNewTab)]),
            line("Reopen closed tab", &[Of(Action::BrowserReopenTab)]),
            line("Find in the browser page", &[Of(Action::BrowserFind)]),
            line(
                "Previous / next browser tab",
                &[Of(Action::BrowserPreviousTab), Of(Action::BrowserNextTab)],
            ),
            line(
                "Pin or unpin the browser tab",
                &[Of(Action::BrowserTogglePin)],
            ),
            line(
                "Fewer, wider / more, narrower tiles",
                &[Of(Action::ShelfFewerTiles), Of(Action::ShelfMoreTiles)],
            ),
        ],
    },
    Section {
        key: "Arrange",
        title: "Arrange",
        lines: &[
            noted("Arrange tiles", &[Of(Action::ArrangeToggle)], |_| {
                "Plain keys arrange the active tile; the walk keys choose another.".into()
            }),
            line("Move in the stack", &[Typed("arrange.move", &["↑", "↓"])]),
            line("Taller, shorter", &[Typed("arrange.height", &["⇧↓", "⇧↑"])]),
            line("Wider, narrower", &[Typed("arrange.width", &["⇧→", "⇧←"])]),
            line("Stack or unstack", &[Typed("arrange.stack", &["←", "→"])]),
            line("Accordion stack", &[Typed("arrange.accordion", &["A"])]),
            line("Equalize the stack", &[Typed("arrange.equalize", &["0"])]),
            line("Done", &[Typed("arrange.done", &["Esc"])]),
        ],
    },
    Section {
        key: "Markdown",
        title: "Markdown & Annotations",
        lines: &[
            noted(
                "Send annotations to session",
                &[Of(Action::MarkdownSendAnnotations)],
                |_| "When a markdown tile has focus and annotations exist.".into(),
            ),
            noted(
                "Send terminal annotations to session",
                &[Of(Action::TerminalSendAnnotations)],
                |_| "When the annotated pane has focus and marks are waiting.".into(),
            ),
        ],
    },
    Section {
        key: "Review",
        title: "Review & Git",
        lines: &[line("Refresh PRs", &[Of(Action::SessionRefreshPrs)])],
    },
    Section {
        key: "App",
        title: "App",
        lines: &[
            line("Agent palette", &[Of(Action::UiActionMenu)]),
            line("Command palette", &[Of(Action::UiCommandPalette)]),
            line("Settings", &[Of(Action::UiOpenSettings)]),
            line(
                "Font size up / down / reset",
                &[
                    Of(Action::UiIncreaseFontSize),
                    Of(Action::UiDecreaseFontSize),
                    Of(Action::UiResetFontSize),
                ],
            ),
            line("Keyboard shortcuts", &[Of(Action::UiShowShortcuts)]),
            line("Open Machines", &[Of(Action::MachinesOpen)]),
            noted(
                "Stop the chosen process, then kill it",
                &[Of(Action::MachinesKill)],
                |_| "In the Machines tile: the first press sends TERM, the next KILL.".into(),
            ),
            line(
                "Sort processes by memory or CPU",
                &[Of(Action::MachinesSort)],
            ),
            noted(
                "Choose where new delegations go",
                &[Of(Action::MachinesRoute)],
                |_| {
                    "In the Machines tile's filter, with an outpost added: ↑↓ and Return choose, Esc leaves."
                        .into()
                },
            ),
            line("Quit attn", &[Of(Action::AppQuit)]),
        ],
    },
];

/// The keys documents read by and lists move by with `vim_mode_enabled` on.
const VIM: Section = Section {
    key: "Vim",
    title: "Vim keys",
    lines: &[
        line(
            "Scroll a line down / up",
            &[Typed("vim.j", &["j"]), Typed("vim.k", &["k"])],
        ),
        line(
            "Scroll half a page down / up",
            &[
                Typed("vim.ctrl-d", &["Ctrl", "D"]),
                Typed("vim.ctrl-u", &["Ctrl", "U"]),
            ],
        ),
        line(
            "Go to the top / bottom",
            &[Typed("vim.gg", &["g", "g"]), Typed("vim.G", &["G"])],
        ),
        line(
            "Next / previous heading",
            &[Typed("vim.]]", &["]", "]"]), Typed("vim.[[", &["[", "["])],
        ),
        noted("Find in document", &[Typed("vim./", &["/"])], |keymap| {
            format!(
                "{} finds too, with vim keys off.",
                label(keymap, &Action::TerminalFind)
            )
        }),
        line(
            "Next / previous match",
            &[Typed("vim.n", &["n"]), Typed("vim.N", &["N"])],
        ),
        line(
            "Lists: move as ← ↓ ↑ →",
            &[
                Typed("vim.list-h", &["h"]),
                Typed("vim.list-j", &["j"]),
                Typed("vim.list-k", &["k"]),
                Typed("vim.list-l", &["l"]),
            ],
        ),
        line(
            "Garden: read the open seed / back to its row",
            &[Typed("vim.l", &["l"]), Typed("vim.h", &["h"])],
        ),
    ],
};

fn label(keymap: &Keymap, action: &Action) -> String {
    keymap
        .binding(action)
        .map(|b| keymap.label(b))
        .unwrap_or_default()
}

fn keycaps(keymap: &Keymap, keys: &Keys) -> Option<Vec<String>> {
    match keys {
        Of(action) => Some(keymap.keycaps(keymap.binding(action)?)),
        Typed(_, caps) => Some(caps.iter().map(|cap| (*cap).to_owned()).collect()),
        ModifiersOf(action, family) => match keymap.binding(action)? {
            Binding::Chord(chord) => {
                let mut caps = chord.keycaps_on(keymap.platform());
                caps.pop();
                caps.push((*family).to_owned());
                Some(caps)
            }
            Binding::Sequence { .. } => None,
        },
    }
}

fn spoken(keymap: &Keymap, caps: &[String]) -> String {
    caps.join(if keymap.platform() == KeyPlatform::Mac {
        ""
    } else {
        "+"
    })
}

pub(crate) fn columns(keymap: &Keymap, facts: &attn_client::Facts, t: &Tokens) -> [Vec<Block>; 2] {
    let vim = crate::vim::enabled(&facts.settings);
    let sections: Vec<&Section> = SECTIONS.iter().chain(vim.then_some(&VIM)).collect();
    let (left, right) = sections.split_at(2);
    [left, right].map(|sections| {
        sections
            .iter()
            .map(|section| section_of(keymap, section, facts, t))
            .collect()
    })
}

/// The module commands that have a key.
pub(crate) fn modules(keymap: &Keymap, facts: &attn_client::Facts, t: &Tokens) -> Option<Block> {
    let rows: Vec<El> = crate::module::offered::offers(facts)
        .into_iter()
        .filter_map(|offer| {
            let caps = keymap.keycaps(keymap.binding(&offer.action)?);
            let key = format!("shortcut.module.{}.{}", offer.module, offer.command.name);
            let keys = keycap::Keys::raised(&caps)
                .build(t)
                .key(format!("{key}.keys"));
            let row = ListRow::new(key, format!("{}, {}", offer.name(), spoken(keymap, &caps)))
                .still()
                .wrap()
                .title(offer.name())
                .aside(keys);
            Some(row.build(t))
        })
        .collect();
    (!rows.is_empty()).then(|| {
        List::new("shortcuts.Modules", "Modules")
            .heading()
            .rows(rows)
            .build(t)
    })
}

fn section_of(keymap: &Keymap, section: &Section, facts: &attn_client::Facts, t: &Tokens) -> Block {
    let retired = |line: &&Line| {
        crate::sidebar::queue::one_picker(facts)
            && matches!(line.keys, [Of(Action::SidebarAgentList)])
            && keymap.binding(&Action::SidebarAgentList).is_none()
    };
    let lines = section.lines.iter().filter(|line| !retired(line));
    List::new(format!("shortcuts.{}", section.key), section.title)
        .heading()
        .rows(lines.map(|line| row_of(keymap, line, t)))
        .build(t)
}

fn row_of(keymap: &Keymap, line: &Line, t: &Tokens) -> El {
    let combos: Vec<Vec<String>> = line
        .keys
        .iter()
        .filter_map(|keys| keycaps(keymap, keys))
        .collect();
    let first = line.keys.first().map(|keys| match keys {
        Of(action) | ModifiersOf(action, _) => action.id(),
        Typed(id, _) => id,
    });
    let said = combos
        .iter()
        .map(|caps| spoken(keymap, caps))
        .collect::<Vec<_>>()
        .join(" / ");
    let note = line.note.map(|note| note(keymap));
    let key = format!("shortcut.{}", first.unwrap_or_default());
    let keys = keycap::alternatives(
        combos
            .iter()
            .map(|caps| keycap::Keys::raised(caps))
            .collect(),
        t,
    )
    .key(format!("{key}.keys"));
    let mut row = ListRow::new(key, format!("{}, {said}", line.label))
        .still()
        .wrap()
        .title(line.label)
        .aside(keys);
    if let Some(note) = &note {
        row = row.subtitle(note.clone(), t);
    }
    let row = row.build(t);
    match note {
        Some(note) => row.description(note),
        None => row,
    }
}
