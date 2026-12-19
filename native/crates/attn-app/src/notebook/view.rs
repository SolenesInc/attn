use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Disclosure, Inline, Inspector, List, Notice, Sheet, Stack, Surface as UiSurface,
};
use attn_ui::system::{
    Button, DotShape, DotSize, FieldState, IconSize, ListRow, Look, Size, Type, area_box, dot,
    icon, icon_button, keycaps, words,
};
use rune::{Color, El, Tx, col, row};
use rune_kit::{ScrollBar, TextArea};

use super::file_kind::FileKind;
use super::io;
use super::model::{Backlinks, Doc, Draft, Listing, Open, Surface, SurfaceId};
use super::outline::outline;
use crate::State;

fn pane_fill(t: &Tokens) -> Color {
    t.bg_app.alpha(0.58)
}

pub(super) fn key(id: &SurfaceId, part: &str) -> String {
    match id {
        SurfaceId::Fullscreen => format!("notebook.{part}"),
        SurfaceId::Tile(tile) => format!("notebook.tile.{tile}.{part}"),
    }
}

pub(crate) fn fullscreen(state: &State, t: &Tokens) -> El {
    let id = SurfaceId::Fullscreen;
    let pulse = chief(state).map(|active| {
        words(
            if active {
                "chief: active"
            } else {
                "chief: idle"
            },
            Type::Small,
            if active { t.accent } else { t.text_tertiary },
        )
        .key("notebook.chief")
        .role("status")
    });
    let close = Button::new("Close")
        .size(Size::Compact)
        .look(Look::Quiet)
        .trailing(keycaps(["esc"], t))
        .on_press_tx(|state: &mut State, tx: &mut Tx| super::close_fullscreen(state, tx))
        .build(t)
        .key("notebook.close");
    let body = match state.notebook.fullscreen.as_ref() {
        Some(surface) => {
            let bar = Bar {
                keys: super::Keys::of(&state.keymap),
                facts: &state.facts,
                now_ms: state.window.now_ms,
                aside: pulse.into_iter().collect(),
                close: Some(close.into()),
                agent: super::agent::shown_fullscreen(state),
                drafts: &state.drafts,
                glow: None,
            };
            surface_view(&state.notebook, &id, surface, bar, t)
        }
        None => col(),
    };
    let page = col()
        .key("notebook.panel")
        .role("dialog")
        .label("Notebook")
        .w_full()
        .h_full()
        .min_h(0.0)
        .fill(t.bg_app)
        .child(body)
        .modal_tx(true, |state: &mut State, tx: &mut Tx| {
            super::close_fullscreen(state, tx)
        })
        .on_paste_content(crate::keys::on_paste);
    crate::shell::under_title_bar("notebook", page, t)
}

fn chief(state: &State) -> Option<bool> {
    let profile = &state.facts.profiles.selected;
    state
        .facts
        .sessions
        .iter()
        .find(|s| s.chief_of_staff == Some(true) && s.profile_id == *profile)
        .map(|s| s.state == "working")
}

pub(crate) fn tile_body(
    notebook: &super::Notebook,
    facts: &attn_client::Facts,
    (drafts, readings): (&crate::markdown::Drafts, &crate::markdown::Readings),
    tile: &str,
    (keys, agent): (&super::Keys, super::agent::Shown),
    now_ms: i64,
    t: &Tokens,
) -> El {
    let id = SurfaceId::Tile(tile.to_owned());
    let glow = readings
        .tiles
        .get(tile)
        .and_then(|r| r.focus.as_ref())
        .map(|(id, _)| id.as_str());
    match notebook.tiles.get(tile) {
        Some(surface) => {
            let bar = Bar {
                keys: keys.clone(),
                facts,
                now_ms,
                aside: Vec::new(),
                close: None,
                agent,
                drafts,
                glow,
            };
            surface_view(notebook, &id, surface, bar, t)
        }
        None => col()
            .w_full()
            .h_full()
            .fill(t.bg_panel)
            .child(message("Loading…", t)),
    }
}

struct Bar<'a> {
    keys: super::Keys,
    facts: &'a attn_client::Facts,
    now_ms: i64,
    aside: Vec<El>,
    close: Option<El>,
    agent: super::agent::Shown,
    drafts: &'a crate::markdown::Drafts,
    glow: Option<&'a str>,
}

fn surface_view(
    notebook: &super::Notebook,
    id: &SurfaceId,
    surface: &Surface,
    bar: Bar<'_>,
    t: &Tokens,
) -> El {
    let files_open = !surface.pinned && surface.folds.tree.unwrap_or(false);
    let has_note_card = surface
        .open()
        .is_some_and(|o| matches!(o.draft, Draft::Note(_) | Draft::AttnDoc(_)));
    let surface_el = row().key(key(id, "surface"));
    let surface_el = match id {
        SurfaceId::Tile(_) if !has_note_card => surface_el.fill(t.bg_panel),
        _ => surface_el,
    };
    let now_ms = bar.now_ms;
    let width_id = id.clone();
    surface_el
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
            let Some(s) = state.notebook.surface(&width_id) else {
                tx.live_only();
                return;
            };
            let prev_pad = s
                .gutter_w
                .map(|pw| crate::markdown::card_fit(Some(pw as u32), f32::INFINITY).0);
            let next_pad = crate::markdown::card_fit(Some(w as u32), f32::INFINITY).0;
            let collab_on = super::collab::active_collab(s).is_some();
            let prev_wide = super::collab::is_wide(s);
            let next_wide = w >= super::collab::WIDE_MIN_W;
            if (s.gutter_w.is_some_and(|prev| (prev - w).abs() <= 0.5)
                || prev_pad == Some(next_pad))
                && (!collab_on || prev_wide == next_wide)
            {
                let slot = match &width_id {
                    SurfaceId::Fullscreen => state.notebook.fullscreen.as_mut(),
                    SurfaceId::Tile(tile) => state.notebook.tiles.get_mut(tile),
                };
                if let Some(s) = slot {
                    s.gutter_w = Some(w);
                }
                tx.live_only();
                return;
            }
            if let Some(s) = state.notebook.surface_mut(&width_id) {
                s.gutter_w = Some(w);
            }
        })
        .children(files_open.then(|| files_pane(id, surface, t)))
        .child(document(notebook, id, surface, files_open, bar, t))
        .children(
            (!surface.pinned)
                .then(|| super::finder::view(notebook, id, now_ms, t))
                .flatten(),
        )
}

fn files_button(id: &SurfaceId, open: bool, keys: Option<&str>, t: &Tokens) -> El {
    let label = if open {
        "Hide file tree"
    } else {
        "Show file tree"
    };
    let help = match keys {
        Some(keys) => format!("{label} ({keys})"),
        None => label.to_owned(),
    };
    let id = id.clone();
    let button = icon_button(
        key(&id, "fold.tree"),
        label,
        &attn_ui::icon::FOLDER,
        IconSize::Small,
    )
    .help(help)
    .on_press(move |state: &mut State| {
        if let Some(surface) = state.notebook.surface_mut(&id) {
            surface.folds.tree = Some(!open);
        }
    })
    .build(t);
    El::from(button).expanded(open)
}

fn files_pane(id: &SurfaceId, surface: &Surface, t: &Tokens) -> El {
    let mut pane = Inspector::side(key(id, "files"), "Notebook files")
        .before()
        .block(files(id, surface, t));
    if let Some(open) = surface.open() {
        if open.kind == FileKind::Markdown {
            pane = pane.block(on_this_page(id, surface, open, t));
        }
        if matches!(open.kind, FileKind::Markdown | FileKind::AttnDoc) && surface.on_notebook() {
            pane = pane.block(backlinks(id, surface, t));
        }
    }
    pane.build(t).fill(pane_fill(t))
}

fn files(id: &SurfaceId, surface: &Surface, t: &Tokens) -> Block {
    let mut list = List::new(key(id, "files.list"), "Files").led();
    match surface.tree.folders.get("") {
        None | Some(Listing::Loading) => {
            list = list.empty(key(id, "files.loading"), "Loading…", None);
        }
        Some(Listing::Failed(error)) => {
            list = list
                .failed(true)
                .empty(key(id, "files.failed"), error.clone(), None);
        }
        Some(Listing::Listed(_)) => {
            let mut rows = Vec::new();
            folder_rows(id, surface, "", 0, &mut rows, t);
            list = list.rows(rows);
        }
    }
    list.build(t)
}

fn folder_rows(
    id: &SurfaceId,
    surface: &Surface,
    folder: &str,
    depth: u8,
    rows: &mut Vec<El>,
    t: &Tokens,
) {
    match surface.tree.folders.get(folder) {
        None | Some(Listing::Loading) => {}
        Some(Listing::Failed(error)) => rows.push(
            ListRow::note(
                key(id, &format!("files.failed.{folder}")),
                error.clone(),
                Type::Small,
                t.error,
                None,
                t,
            )
            .role("listitem"),
        ),
        Some(Listing::Listed(entries)) => {
            for entry in entries {
                let expanded = surface.tree.expanded.contains(&entry.path);
                let open = surface.path() == Some(entry.path.as_str());
                rows.push(tree_row(id, entry, depth, expanded, open, t));
                if entry.is_dir && expanded {
                    folder_rows(id, surface, &entry.path, depth + 1, rows, t);
                }
            }
        }
    }
}

fn tree_row(
    id: &SurfaceId,
    entry: &attn_protocol::FsEntry,
    depth: u8,
    expanded: bool,
    open: bool,
    t: &Tokens,
) -> El {
    let (id, path, folder) = (id.clone(), entry.path.clone(), entry.is_dir);
    let row = ListRow::new(
        format!("{}.{}", key(&id, "file"), entry.path),
        entry.name.clone(),
    )
    .depth(depth)
    .unfocusable()
    .selected(open);
    let row = if folder {
        let chevron = if expanded {
            &attn_ui::icon::DISCLOSE_OPEN
        } else {
            &attn_ui::icon::DISCLOSE_CLOSED
        };
        row.role("treeitem")
            .expanded(expanded)
            .lead(icon(chevron, IconSize::Small, t.text_secondary))
            .title(entry.name.clone())
    } else {
        row.role("link").quiet_title(entry.name.clone())
    };
    let row = row
        .build(t)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            if folder {
                toggle_folder(state, &id, &path, tx);
            } else {
                io::open(state, &id, path.clone(), tx);
            }
        });
    if open { row.a11y_value("open") } else { row }
}

fn toggle_folder(state: &mut State, id: &SurfaceId, path: &str, tx: &mut Tx) {
    let Some(surface) = state.notebook.surface_mut(id) else {
        return;
    };
    if !surface.tree.expanded.remove(path) {
        surface.tree.expanded.insert(path.to_owned());
        if !surface.tree.folders.contains_key(path) {
            io::list(state, id, path, tx);
        }
    }
}

fn document(
    notebook: &super::Notebook,
    id: &SurfaceId,
    surface: &Surface,
    files_open: bool,
    mut bar: Bar<'_>,
    t: &Tokens,
) -> El {
    let open = surface.open();
    let title = open.map_or_else(|| root_name(surface), |o| note_title(&o.path));
    let mut sheet = Sheet::new(key(id, "document.sheet"), title.clone()).manuscript();
    if surface.pinned {
        sheet = sheet.headless();
    } else {
        sheet = sheet.head(path_bar(
            id,
            surface,
            (
                files_open,
                bar.keys.files.as_deref(),
                bar.keys.back.as_deref(),
                bar.keys.forward.as_deref(),
            ),
            t,
        ));
        if open.is_some_and(|o| matches!(o.draft, Draft::Note(_))) {
            sheet = sheet.aside(super::collab::button(notebook, id, t));
        }
        if let Some(open) = open {
            let attn_docs = crate::attndoc::is_enabled(bar.facts);
            for btn in doc_action_buttons(id, surface, open, attn_docs, t) {
                sheet = sheet.aside(btn);
            }
        }
        sheet = sheet.aside(search_button(id, bar.keys.find.clone(), t));
    }
    for aside in std::mem::take(&mut bar.aside) {
        sheet = sheet.aside(aside);
    }
    if let Some(close) = bar.close.take() {
        sheet = sheet.close(close);
    }
    let sheet = match &surface.doc {
        Doc::Empty => sheet.fill(empty(id, bar.keys.find.clone(), t)),
        Doc::Loading { shown: None, .. } => sheet.fill(message("Loading…", t)),
        Doc::Failed { error, .. } => sheet.fill(notice("File unavailable", error, None, t)),
        Doc::Binary { path } => sheet.fill(notice(
            "Preview not available",
            &format!("{} can't be opened here yet.", basename(path)),
            Some(path),
            t,
        )),
        Doc::Loading {
            shown: Some(open), ..
        } => page(sheet, notebook, id, open, surface, &bar, t),
        Doc::Open(open) => page(sheet, notebook, id, open, surface, &bar, t),
    };
    col()
        .key(key(id, "document"))
        .role("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .child(sheet.build(t))
}

fn history_button(
    id: &SurfaceId,
    back: bool,
    target: Option<&str>,
    chord: Option<&str>,
    t: &Tokens,
) -> El {
    let (part, verb, glyph) = if back {
        ("history.back", "Back", &attn_ui::icon::COLLAPSE)
    } else {
        ("history.forward", "Forward", &attn_ui::icon::EXPAND)
    };
    let label = match target {
        Some(path) => format!("{verb} to {}", note_title(path)),
        None => verb.to_owned(),
    };
    let help = match chord {
        Some(chord) => format!("{label} ({chord})"),
        None => label.clone(),
    };
    let id = id.clone();
    let delta = if back { -1 } else { 1 };
    icon_button(key(&id, part), label, glyph, IconSize::Small)
        .disabled(target.is_none())
        .help(help)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            super::walk_history_in(state, &id, delta, tx);
        })
        .build(t)
        .into()
}

fn path_bar(
    id: &SurfaceId,
    surface: &Surface,
    (files_open, keys, back_key, forward_key): (bool, Option<&str>, Option<&str>, Option<&str>),
    t: &Tokens,
) -> El {
    let quiet = |said: String| words(said, Type::Small, t.text_tertiary).truncate();
    let slash = || words("/", Type::Small, t.text_dimmed);
    let mut path = Inline::tight()
        .min_w(0.0)
        .child(files_button(id, files_open, keys, t))
        .child(history_button(
            id,
            true,
            surface.history.back_target(),
            back_key,
            t,
        ))
        .child(history_button(
            id,
            false,
            surface.history.forward_target(),
            forward_key,
            t,
        ))
        .child(quiet(root_name(surface)).key(key(id, "title")));
    if let Some(note) = surface.path() {
        let mut folders: Vec<&str> = note.split('/').collect();
        folders.pop();
        for folder in folders {
            path = path.child(slash()).child(quiet(folder.to_owned()));
        }
        path = path.child(slash()).child(
            words(note_title(note), Type::Name, t.text_primary)
                .key(key(id, "document.title"))
                .role("heading")
                .level(2)
                .truncate(),
        );
    }
    path
}

fn search_button(id: &SurfaceId, find: Option<String>, t: &Tokens) -> El {
    let label = match find {
        Some(keys) => format!("Find a note ({keys})"),
        None => "Find a note".to_owned(),
    };
    let id = id.clone();
    let button = icon_button(
        key(&id, "search"),
        "Find a note",
        &attn_ui::icon::SEARCH,
        IconSize::Small,
    )
    .help(label)
    .on_press_tx(move |state: &mut State, tx: &mut Tx| super::finder::open(state, id.clone(), tx))
    .build(t);
    El::from(button)
}

fn root_name(surface: &Surface) -> String {
    match surface.root.as_deref() {
        None => "Notebook".to_owned(),
        Some(folder) => basename(folder.trim_end_matches('/')).to_owned(),
    }
}

fn note_title(path: &str) -> String {
    let name = basename(path);
    name.strip_suffix(".md")
        .or_else(|| name.strip_suffix(".attndoc"))
        .unwrap_or(name)
        .to_owned()
}

fn state_view(title: &str, t: &Tokens) -> El {
    Stack::tight()
        .w_full()
        .h_full()
        .min_h(0.0)
        .center()
        .child(icon(
            &attn_ui::icon::NOTEBOOK,
            IconSize::Large,
            t.text_tertiary,
        ))
        .child(
            words(title.to_owned(), Type::Heading, t.text_secondary)
                .role("heading")
                .level(2),
        )
}

fn empty(id: &SurfaceId, find: Option<String>, t: &Tokens) -> El {
    let find_key = key(id, "find");
    let id = id.clone();
    let button = Button::new("Find a note")
        .size(Size::Compact)
        .look(Look::Plain);
    let button = match find {
        Some(keys) => button.trailing(keycaps([keys], t)),
        None => button,
    };
    state_view("Nothing selected", t)
        .child(words(
            "Find a note, or pick one from the tree.",
            Type::Small,
            t.text_tertiary,
        ))
        .child(El::from(
            button
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    super::finder::open(state, id.clone(), tx)
                })
                .build(t)
                .key(find_key),
        ))
}

fn notice(title: &str, detail: &str, path: Option<&str>, t: &Tokens) -> El {
    state_view(title, t)
        .child(
            words(detail.to_owned(), Type::Small, t.text_tertiary)
                .wrap()
                .max_w(360.0),
        )
        .children(path.map(|p| words(p.to_owned(), Type::Mono, t.text_tertiary)))
}

fn message(said: &str, t: &Tokens) -> El {
    col()
        .w_full()
        .h_full()
        .center()
        .child(words(said.to_owned(), Type::Body, t.text_tertiary))
}

fn page(
    sheet: Sheet,
    notebook: &super::Notebook,
    id: &SurfaceId,
    open: &Open,
    surface: &Surface,
    bar: &Bar<'_>,
    t: &Tokens,
) -> Sheet {
    let (keys, now_ms) = (&bar.keys, bar.now_ms);
    let collab_ui = notebook.collab.get(id);
    let rail_shown = super::collab::rail_shown(surface, collab_ui);
    let collab_label = super::collab::active_summary(surface);
    let collab_active = collab_label.is_some();
    let file_uri = (!collab_active)
        .then_some(bar.agent.uri.as_deref())
        .flatten();
    let file_draft = file_uri.and_then(|u| bar.drafts.get(u));
    let talk = &bar.agent;
    let comment_target = collab_label.as_deref().or(talk.name.as_deref());
    let comment_range = match &open.draft {
        Draft::Note(editor) => editor.margin.comment_range.clone(),
        Draft::Field(_) | Draft::AttnDoc(_) => None,
    };
    let comment_popover = talk.comment.as_ref().map(|c| {
        (
            comment_range.unwrap_or_else(|| c.range.clone()),
            super::agent::popover(id, c, comment_target, t),
        )
    });
    let (editor, find, words_written) = match &open.draft {
        Draft::Note(editor) => (
            super::editor::view(
                editor,
                (&key(id, "editor"), &key(id, "scroll")),
                "Note",
                (super::editor_of, super::editor_of_mut),
                (file_uri, file_draft, bar.glow, comment_popover, rail_shown),
                now_ms,
                t,
            ),
            super::editor::find::bar(editor, &key(id, "editor"), super::editor_of_mut, t),
            editor
                .doc
                .lines()
                .iter()
                .map(|l| l.split_whitespace().count())
                .sum::<usize>(),
        ),
        Draft::AttnDoc(editor) => {
            let profile_id = bar.facts.profiles.selected.as_str();
            let mut nb_paths = Vec::new();
            if editor.has_chips() {
                let nb_root = bar
                    .facts
                    .settings
                    .get(crate::opener::NOTEBOOK_ROOT)
                    .map(|r| r.trim_end_matches('/'))
                    .filter(|r| !r.is_empty());
                if surface.on_notebook()
                    && surface.notebook.as_deref().map(|r| r.trim_end_matches('/')) == nb_root
                {
                    for listing in surface.tree.folders.values() {
                        if let Listing::Listed(entries) = listing {
                            for entry in entries {
                                if !entry.is_dir {
                                    nb_paths.push(entry.path.clone());
                                }
                            }
                        }
                    }
                }
                if let Some(root) = nb_root {
                    for (abs, _) in notebook.visited_for(profile_id) {
                        if let Some(rel) = abs.strip_prefix(root).and_then(|s| s.strip_prefix('/'))
                        {
                            nb_paths.push(rel.to_owned());
                        }
                    }
                }
            }
            let lookup = crate::attndoc::editor::chips::ChipLookup {
                profile_id,
                seeds: bar.facts.garden.of(profile_id),
                sessions: &bar.facts.sessions,
                crew: &bar.facts.crew,
                notebook_paths: &nb_paths,
                linked_source_path: open.linked_source_path.as_deref(),
            };
            (
                crate::attndoc::editor::view::view(
                    editor,
                    &key(id, "editor"),
                    "Attn doc",
                    &lookup,
                    (super::attndoc_editor_of, super::attndoc_editor_of_mut),
                    super::edited_attndoc,
                    t,
                ),
                None,
                editor.word_count(),
            )
        }
        Draft::Field(field) => {
            let (field_id, changed_id) = (id.clone(), id.clone());
            let area = TextArea::new(field)
                .key(key(id, "editor"))
                .label("File contents")
                .auto_grow(3, usize::MAX)
                .on_edit(move |state: &mut State| draft_of(state, &field_id))
                .on_change(move |state: &mut State, tx: &mut Tx| {
                    super::edited(state, &changed_id, tx)
                });
            (
                area_box(area, FieldState::Ready, t).into(),
                None,
                field.text.split_whitespace().count(),
            )
        }
    };
    let counted = match words_written {
        1 => "1 word".to_owned(),
        n => format!("{n} words"),
    };
    let chip = (!surface.pinned && !collab_active).then(|| {
        super::agent::chip(
            id,
            talk,
            (keys.choose_agent.as_deref(), keys.send_marks.as_deref()),
            t,
        )
    });
    let line = Inline::loose()
        .children(chip)
        .child(words(counted, Type::Small, t.text_tertiary).key(key(id, "words")))
        .children(status(open).map(|s| {
            words(s, Type::Small, t.text_tertiary)
                .key(key(id, "status"))
                .role("status")
        }));
    let authorship = match &open.draft {
        Draft::Note(editor) => super::editor::attribution::status(
            editor,
            &key(id, "editor"),
            keys.next_review.as_deref(),
            super::editor_of_mut,
            t,
        ),
        Draft::Field(_) | Draft::AttnDoc(_) => None,
    };
    let pinned_actions = if surface.pinned {
        let buttons =
            doc_action_buttons(id, surface, open, crate::attndoc::is_enabled(bar.facts), t);
        (!buttons.is_empty()).then(|| {
            let mut strip = Inline::loose();
            for btn in buttons {
                strip = strip.child(btn);
            }
            row()
                .key(key(id, "doc.actions"))
                .w_full()
                .justify_end()
                .child(strip)
        })
    } else {
        None
    };
    let sheet = match (pinned_actions, find) {
        (Some(actions), Some(find)) => sheet.top(col().w_full().child(actions).child(find)),
        (Some(actions), None) => sheet.top(actions),
        (None, Some(find)) => sheet.top(find),
        (None, None) => sheet,
    };
    let sheet = sheet
        .keeps_room(super::editor::room_for_whole_lines(3.0))
        .keeps_at_least(super::editor::room_for_whole_lines(1.0))
        .notices(conflict(id, open, surface.notice_actions, t))
        .notices(save_error(open))
        .notices(attndoc_notice(id, open))
        .notices(sync_conflict_notice(id, open, t))
        .notices(doc_action_notice(id, open, t));
    let sheet = match &open.draft {
        Draft::Note(note_editor) => {
            let avail_w = surface.gutter_w.map(|w| {
                let w = if rail_shown {
                    (w - super::collab::RAIL_W).max(0.0)
                } else {
                    w
                };
                w as u32
            });
            let (padding, _) = crate::markdown::card_fit(avail_w, f32::INFINITY);
            let card = UiSurface::document(editor, padding, t);
            let scroll_y = surface.scroll_y.clone();
            let outside_key = key(id, "editor");
            let scroll = col()
                .key(key(id, "scroll"))
                .role("article")
                .label(note_title(&open.path))
                .grow_from(1.0, 0.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |at: rune::ScrollPos| scroll_y.set(at.offset[1]))
                .on_press_outside(move |state: &mut State, tx: &mut Tx| {
                    super::editor::press_outside(state, &outside_key, super::editor_of_mut, tx);
                })
                .items_center()
                .child(card)
                .scroll_bar_styled(attn_ui::document_scroll_bar(t));
            let rail = super::collab::rail(id, surface, note_editor, collab_ui, now_ms, t);
            let framed =
                UiSurface::gutter(row().key(key(id, "gutter")).w_full().grow(1.0).min_h(0.0))
                    .child(scroll)
                    .children(rail);
            sheet.fill(framed)
        }
        Draft::AttnDoc(_) => {
            let avail_w = surface.gutter_w.map(|w| w as u32);
            let (padding, _) = crate::markdown::card_fit(avail_w, f32::INFINITY);
            let card = UiSurface::document(editor, padding, t);
            let scroll_y = surface.scroll_y.clone();
            let scroll = col()
                .key(key(id, "scroll"))
                .role("article")
                .label(note_title(&open.path))
                .grow_from(1.0, 0.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |at: rune::ScrollPos| scroll_y.set(at.offset[1]))
                .items_center()
                .child(card)
                .scroll_bar_styled(attn_ui::document_scroll_bar(t));
            let framed =
                UiSurface::gutter(row().key(key(id, "gutter")).w_full().grow(1.0).min_h(0.0))
                    .child(scroll);
            sheet.fill(framed)
        }
        Draft::Field(_) => sheet
            .article(key(id, "scroll"), note_title(&open.path))
            .push(Block::custom(key(id, "editor.block"), editor).wide()),
    };
    sheet.footer(Block::custom(
        key(id, "status.line"),
        row()
            .w_full()
            .items_center()
            .justify_between()
            .child(authorship.unwrap_or_else(row))
            .child(line),
    ))
}

fn status(open: &Open) -> Option<&'static str> {
    if open.save.error.is_some() {
        None
    } else if open.save.writing.is_some() {
        Some("Saving…")
    } else if open.dirty() {
        Some("Unsaved…")
    } else if open.save.saved_at.is_some() {
        Some("Saved")
    } else {
        None
    }
}

fn save_error(open: &Open) -> Option<Notice> {
    let error = open.save.error.as_ref()?;
    Some(Notice::error("notebook.save-error", error.clone()))
}

fn attndoc_notice(id: &SurfaceId, open: &Open) -> Option<Notice> {
    let message = open.attndoc.as_ref()?.notice()?;
    Some(Notice::warn(key(id, "attndoc.notice"), message))
}

fn sync_conflict_notice(id: &SurfaceId, open: &Open, t: &Tokens) -> Option<Notice> {
    if !open.has_sync_conflict() {
        return None;
    }
    let resolve_id = id.clone();
    let actions = Inline::loose().child(El::from(
        Button::new("Mark resolved")
            .size(Size::Compact)
            .look(Look::Plain)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                super::convert::resolve_sync_conflicts(state, &resolve_id, tx);
            })
            .build(t)
            .key(key(id, "attndoc.resolve-sync-conflict")),
    ));
    Some(
        Notice::warn(
            key(id, "attndoc.sync-conflict"),
            "Syncthing conflict merged: conflicting block copies were kept for review.",
        )
        .action(actions),
    )
}

fn doc_action_notice(id: &SurfaceId, open: &Open, t: &Tokens) -> Option<Notice> {
    let notice = open.action_notice.as_ref()?;
    let body = match notice.diff.as_deref() {
        Some(diff) if !diff.is_empty() => format!("{}\n{}", notice.message, diff),
        _ => notice.message.clone(),
    };
    let base = if notice.is_error {
        Notice::error(key(id, "doc.action-notice"), body)
    } else {
        Notice::warn(key(id, "doc.action-notice"), body)
    };
    let mut actions = Inline::loose();
    if notice.confirm_full_export {
        let confirm_id = id.clone();
        actions = actions.child(El::from(
            Button::new("Confirm full export")
                .size(Size::Compact)
                .look(Look::Plain)
                .disabled(open.action_busy)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    super::convert::copy_back(state, &confirm_id, true, tx);
                })
                .build(t)
                .key(key(id, "doc.confirm-full-export")),
        ));
    }
    let dismiss_id = id.clone();
    actions = actions.child(El::from(
        Button::new("Dismiss")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State| {
                super::convert::dismiss_notice(state, &dismiss_id);
            })
            .build(t)
            .key(key(id, "doc.dismiss-notice")),
    ));
    Some(base.action(actions))
}

fn doc_action_buttons(
    id: &SurfaceId,
    surface: &Surface,
    open: &Open,
    attn_docs: bool,
    t: &Tokens,
) -> Vec<El> {
    let mut out = Vec::new();
    let busy = open.action_busy;
    match open.kind {
        FileKind::Markdown if attn_docs => {
            if surface.on_notebook() {
                let cid = id.clone();
                out.push(
                    Button::new("Convert to attn doc")
                        .size(Size::Compact)
                        .look(Look::Quiet)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            super::convert::convert(state, &cid, "attndoc", tx);
                        })
                        .build(t)
                        .key(key(id, "doc.convert-to-attndoc"))
                        .into(),
                );
            } else {
                let copy_id = id.clone();
                out.push(
                    Button::new("Copy to Notebook as attn doc")
                        .size(Size::Compact)
                        .look(Look::Plain)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            super::convert::copy_to_notebook(state, &copy_id, tx);
                        })
                        .build(t)
                        .key(key(id, "doc.copy-to-notebook"))
                        .into(),
                );
                let conv_id = id.clone();
                out.push(
                    Button::new("Convert in place")
                        .size(Size::Compact)
                        .look(Look::Quiet)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            super::convert::convert(state, &conv_id, "attndoc", tx);
                        })
                        .build(t)
                        .key(key(id, "doc.convert-in-place"))
                        .into(),
                );
            }
        }
        FileKind::AttnDoc => {
            if surface.on_notebook()
                && let Some(source_path) = open.linked_source_path.as_deref()
            {
                let cb_id = id.clone();
                let label = format!("Copy back to {}", basename(source_path));
                out.push(
                    Button::new(label)
                        .size(Size::Compact)
                        .look(Look::Plain)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            super::convert::copy_back(state, &cb_id, false, tx);
                        })
                        .build(t)
                        .key(key(id, "doc.copy-back"))
                        .into(),
                );
            }
            if attn_docs {
                if surface.on_notebook() {
                    let exp_id = id.clone();
                    out.push(
                        Button::new("Export Markdown")
                            .size(Size::Compact)
                            .look(Look::Quiet)
                            .disabled(busy)
                            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                                super::convert::export_markdown(state, &exp_id, tx);
                            })
                            .build(t)
                            .key(key(id, "doc.export-markdown"))
                            .into(),
                    );
                }
                let conv_id = id.clone();
                out.push(
                    Button::new("Convert to Markdown")
                        .size(Size::Compact)
                        .look(Look::Quiet)
                        .disabled(busy)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            super::convert::convert(state, &conv_id, "markdown", tx);
                        })
                        .build(t)
                        .key(key(id, "doc.convert-to-markdown"))
                        .into(),
                );
            }
        }
        _ => {}
    }
    out
}

fn conflict(id: &SurfaceId, open: &Open, laid_out: f32, t: &Tokens) -> Option<Notice> {
    let current = open.save.conflict.as_ref()?;
    let said = if current.is_some() {
        "This file changed on disk since you opened it."
    } else {
        "This file was deleted on disk since you opened it."
    };
    let saving = open.save.writing.is_some();
    let (reload_id, over_id) = (id.clone(), id.clone());
    let actions = Inline::loose()
        .child(El::from(
            Button::new("Reload from disk")
                .size(Size::Compact)
                .look(Look::Plain)
                .disabled(saving)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    super::reload(state, &reload_id, tx)
                })
                .build(t)
                .key(key(id, "document.reload")),
        ))
        .child(El::from(
            Button::new("Overwrite anyway")
                .size(Size::Compact)
                .look(Look::Plain)
                .disabled(saving)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    super::overwrite(state, &over_id, tx)
                })
                .build(t)
                .key(key(id, "document.overwrite")),
        ));
    let measured = id.clone();
    let actions = actions.on_measure(move |state: &mut State, r: [f32; 4]| {
        if let Some(surface) = state.notebook.surface_mut(&measured)
            && (surface.notice_actions - r[3]).abs() > 0.5
        {
            surface.notice_actions = r[3];
        }
    });
    Some(
        Notice::warn(key(id, "document.conflict"), said)
            .action(actions)
            .action_height(laid_out),
    )
}

fn draft_of<'a>(state: &'a mut State, id: &SurfaceId) -> &'a mut rune::TextEdit {
    let notebook = &mut state.notebook;
    let open = match id {
        SurfaceId::Fullscreen => notebook.fullscreen.as_mut(),
        SurfaceId::Tile(tile) => notebook.tiles.get_mut(tile),
    }
    .and_then(|s| match &mut s.doc {
        Doc::Open(open) => match &mut open.draft {
            Draft::Field(field) => Some(field),
            Draft::Note(_) | Draft::AttnDoc(_) => None,
        },
        _ => None,
    });
    open.expect("the draft field shows only while its file is open as one")
}

fn on_this_page(id: &SurfaceId, surface: &Surface, open: &Open, t: &Tokens) -> Block {
    let headings = outline(&open.draft.text());
    let count = headings.len();
    let (waiting, suggested) = match &open.draft {
        Draft::Note(editor) => (
            editor.attribution.waiting_lines(),
            editor
                .margin
                .suggestions
                .iter()
                .map(|s| editor.doc.pos(s.start).line)
                .collect(),
        ),
        Draft::Field(_) | Draft::AttnDoc(_) => (Vec::new(), Vec::new()),
    };
    let starts: Vec<usize> = headings.iter().map(|h| h.line - 1).collect();
    let rows = headings.into_iter().enumerate().map(|(i, h)| {
        let id = id.clone();
        let section = starts[i]..starts.get(i + 1).copied().unwrap_or(usize::MAX);
        let review = waiting
            .iter()
            .find(|(line, _)| section.contains(line))
            .map(|(_, author)| super::editor::attribution::author_color(author, t));
        let suggestion = suggested.iter().any(|line| section.contains(line));
        let row = ListRow::new(key(&id, &format!("outline.{i}")), h.text.clone())
            .depth(h.level.saturating_sub(1).min(3) as u8);
        let row = if h.level == 1 {
            row.title(h.text)
        } else {
            row.quiet_title(h.text)
        };
        let row = match (review, suggestion) {
            (Some(ink), _) => row.aside(dot(ink, DotShape::Filled, DotSize::Small)),
            (None, true) => row.aside(dot(t.accent, DotShape::Hollow, DotSize::Small)),
            (None, false) => row,
        };
        let row = row.build(t);
        let row = match (review.is_some(), suggestion) {
            (true, true) => row.description("Holds an edit to review and a suggestion"),
            (true, false) => row.description("Holds an edit to review"),
            (false, true) => row.description("Holds a suggestion"),
            (false, false) => row,
        };
        row.on_press_tx(move |state: &mut State, tx: &mut Tx| {
            super::reveal_heading(state, &id, i, tx)
        })
    });
    let list = List::new(key(id, "outline.headings"), "Headings")
        .roving()
        .rows(rows)
        .empty(key(id, "outline.empty"), "No headings.", None);
    pane_part(
        id,
        Part::Outline,
        !surface.folds.outline_closed,
        count,
        list,
        t,
    )
}

fn backlinks(id: &SurfaceId, surface: &Surface, t: &Tokens) -> Block {
    let (rows, empty) = match &surface.backlinks {
        Backlinks::Loading => (Vec::new(), "Finding backlinks…"),
        Backlinks::Listed(entries) => (
            entries
                .iter()
                .map(|e| {
                    let name = e
                        .title
                        .clone()
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| basename(&e.path).to_owned());
                    let (id, path) = (id.clone(), e.path.clone());
                    ListRow::new(key(&id, &format!("backlink.{path}")), name.clone())
                        .unfocusable()
                        .title(name)
                        .subtitle(e.path.clone(), t)
                        .build(t)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            io::open(state, &id, path.clone(), tx)
                        })
                })
                .collect(),
            "No other note links here.",
        ),
        _ => (Vec::new(), "No other note links here."),
    };
    let count = rows.len();
    let list = List::new(key(id, "backlinks.list"), "Backlinks")
        .rows(rows)
        .empty(key(id, "backlinks.empty"), empty, None);
    pane_part(
        id,
        Part::Backlinks,
        !surface.folds.backlinks_closed,
        count,
        list,
        t,
    )
}

#[derive(Clone, Copy)]
enum Part {
    Outline,
    Backlinks,
}

fn pane_part(
    id: &SurfaceId,
    part: Part,
    open: bool,
    count: usize,
    list: List,
    t: &Tokens,
) -> Block {
    let (title, part_key) = match part {
        Part::Outline => ("On this page", "outline"),
        Part::Backlinks => ("Backlinks", "backlinks"),
    };
    let surface = id.clone();
    let toggle = move |state: &mut State, _: &mut Tx| {
        if let Some(surface) = state.notebook.surface_mut(&surface) {
            let closed = match part {
                Part::Outline => &mut surface.folds.outline_closed,
                Part::Backlinks => &mut surface.folds.backlinks_closed,
            };
            *closed = !*closed;
        }
    };
    let tags = if count > 0 {
        vec![count.to_string()]
    } else {
        Vec::new()
    };
    Disclosure::new(key(id, part_key), title, open, toggle)
        .tags(tags)
        .push(list.build(t))
        .build(t)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
