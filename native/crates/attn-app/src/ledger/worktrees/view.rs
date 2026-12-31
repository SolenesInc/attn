use attn_protocol::{
    SavedWorktree, Worktree, WorktreeSavedLoss, WorktreeSweepEntry, WorktreeUnsavedPreview,
};
use attn_ui::Tokens;
use attn_ui::blocks::inspector::{aside, lines, value};
use attn_ui::blocks::{Block, Facts, Inline, Inspector, List};
use attn_ui::system::{
    Button, IconSize, ListRow, Look, Reveal, Size, Tone, Type, icon_button, tag, words,
};
use rune::{El, Key, KeyEvent, Tx};

use super::super::mark::{Glyph, mark};
use super::super::query::{
    base_name, full_stamp, idle_stamp, name_ids, relative_stamp, tilde_path, until_stamp,
};
use super::super::view::{
    chosen as chosen_button, kicker_line, link, query_field, row_verb, status_link, status_text,
    toolbar_line, value_with, verb_button,
};
use super::super::{LIST, QUERY};
use super::{
    Preview, Row, RowState, Scope, Verb, is_profile_session_here, live_sessions, refreshing,
    row_verbs, saved_key, saved_verbs, verbs,
};
use crate::State;
use crate::notifications::is_leaving;
use crate::settings::machines::bytes_text;
use crate::sidebar::queue::epoch_ms;
use attn_ui::system::DotSize;

pub(crate) fn toolbar(state: &State, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let field = query_field(
        &ledger.query,
        "repo:attn  branch  dirty  merged  deleting  words",
        |state: &mut State| &mut state.window.profile.worktrees.query,
        |state: &mut State, _: &mut Tx| super::query_edited(state),
        query_key,
        t,
    );
    let scopes = Inline::tight()
        .key("ledger.scope")
        .role("radiogroup")
        .label("Which worktrees")
        .children(Scope::ALL.map(|scope| {
            chosen_button(
                format!("ledger.scope.{}", scope.label().to_lowercase()),
                scope.label(),
                scope == ledger.scope,
                attn_ui::system::Size::Compact,
                t,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| super::set_scope(state, scope, tx))
        }));
    let first = match &ledger.machine {
        None => scopes,
        Some(machine) => machine_chip(state, machine, t),
    };
    toolbar_line(vec![first, field], Vec::new(), t)
}

/// Names the outpost whose worktrees show. Pressing it goes back to the home's.
fn machine_chip(state: &State, machine: &str, t: &Tokens) -> El {
    let name = crate::desktop::outpost_name(machine, &state.facts.outposts);
    Button::new(format!("{name} {}", attn_ui::glyph::TIMES))
        .size(Size::Compact)
        .chosen(true)
        .on_press(|state: &mut State, tx: &mut Tx| super::enter(state, None, tx))
        .build(t)
        .key("ledger.machine")
        .into()
}

pub(crate) fn list(state: &State, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let chosen = super::selected_key(state);
    let mut list =
        List::new(LIST, "Rows").chooser(chosen.as_ref().map(|k| format!("ledger.row.{k}")));
    let mut group: Option<&str> = None;
    match ledger.scope {
        Scope::Active => {
            for r in super::active_rows(state) {
                if group != Some(r.main_repo()) {
                    list = list.row(group_heading(state, r.main_repo(), t));
                    group = Some(match r {
                        Row::Live(w) => &w.main_repo,
                        Row::Saved(s) => &s.main_repo,
                    });
                }
                let selected = chosen.as_deref() == Some(r.key().as_str());
                let (row, under) = match r {
                    Row::Live(w) => worktree_row(state, w, selected, t),
                    Row::Saved(s) => saved_row(state, s, selected, t),
                };
                list = list.row_with(row, under);
            }
        }
        Scope::Removed => {
            for e in super::removed_rows(state) {
                if group != Some(e.main_repo.as_str()) {
                    list = list.row(group_heading(state, &e.main_repo, t));
                    group = Some(&e.main_repo);
                }
                list = list.row(swept_row(state, e, chosen.as_deref() == Some(&e.id), t));
            }
        }
    }
    list.empty("ledger.empty", empty_words(state), None)
        .scrolling(t)
}

fn empty_words(state: &State) -> &'static str {
    let ledger = &state.window.profile.worktrees;
    if !ledger.loaded() {
        "Reading the registry…"
    } else if ledger.scope == Scope::Removed {
        if ledger.sweep_log().is_empty() {
            "Nothing removed yet."
        } else {
            "Nothing removed matches the query."
        }
    } else if ledger.all().is_empty() && ledger.saved().is_empty() {
        "No worktrees tracked yet. Refresh once a repository has one."
    } else {
        "Nothing matches the query."
    }
}

fn group_heading(state: &State, main_repo: &str, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let mut meta = Vec::new();
    if let Some(branch) = ledger.integration(main_repo) {
        meta.push(format!("merges into {branch}"));
    }
    if refreshing(state, main_repo) {
        meta.push("refreshing…".into());
    }
    Inline::loose()
        .key(format!("ledger.group.{main_repo}"))
        .role("heading")
        .label(base_name(main_repo).to_owned())
        .w_full()
        .child(words(
            base_name(main_repo).to_owned(),
            Type::Label,
            t.text_secondary,
        ))
        .child(
            words(meta.join("  ·  "), Type::Mono, t.text_tertiary)
                .key(format!("ledger.group.{main_repo}.meta"))
                .single_line()
                .truncate(),
        )
}

fn branch_words(w: &Worktree) -> String {
    if w.detached.unwrap_or_default() {
        let sha = w.head_sha.as_deref().unwrap_or_default();
        format!("detached {}", sha.get(..8).unwrap_or(sha))
    } else if w.branch.is_empty() {
        "—".into()
    } else {
        w.branch.clone()
    }
}

fn state_words(w: &Worktree) -> Vec<String> {
    let mut out = Vec::new();
    if w.prunable.unwrap_or_default() {
        out.push("stale".into());
    }
    if w.dirty.unwrap_or_default() {
        out.push(format!("dirty {}", w.dirty_files.unwrap_or_default()));
    }
    if let Some(n) = w.stashes.filter(|n| *n > 0) {
        out.push(format!("{n} stashed"));
    }
    if let Some(n) = w.unpushed.filter(|n| *n > 0) {
        out.push(format!("{n} ahead"));
    }
    if let Some(signal) = w.merged_signal.as_deref().filter(|s| !s.is_empty()) {
        out.push(format!("merged · {signal}"));
    }
    if let Some(error) = w.refresh_error.as_deref().filter(|e| !e.is_empty()) {
        out.push(error.to_owned());
    }
    out
}

const LEAVING: &str = "about to be deleted";

fn sweep_word(w: &Worktree, now_ms: i64) -> String {
    if w.pinned.unwrap_or_default() {
        return "kept".into();
    }
    if is_leaving(w) {
        return LEAVING.into();
    }
    match w.sweep_status.as_deref().unwrap_or_default() {
        "" => "not decided".into(),
        "scheduled" => match w.sweep_at.as_deref().and_then(epoch_ms) {
            Some(at) => format!("removing in {}", until_stamp(at, now_ms)),
            None => "scheduled".into(),
        },
        status => status.replace('_', " "),
    }
}

fn row_meta(state: &State, w: &Worktree) -> Vec<String> {
    let mut meta = vec![branch_words(w)];
    meta.extend(state_words(w));
    let live = live_sessions(state, &w.path).len();
    if live > 0 {
        meta.push(format!(
            "{live} live {}",
            if live == 1 { "session" } else { "sessions" }
        ));
    }
    if !is_leaving(w) {
        meta.push(sweep_word(w, state.window.now_ms));
    }
    if refreshing(state, &w.path) {
        meta.push("refreshing…".into());
    }
    if let Some(at) = w.last_activity_at.as_deref().and_then(epoch_ms) {
        meta.push(format!("idle {}", idle_stamp(at, state.window.now_ms)));
    }
    if let Some(decision) = state.window.profile.worktrees.decision(&w.path) {
        meta.push(cleanup_words(decision));
    }
    meta
}

fn cleanup_words(decision: &attn_protocol::WorktreeRemovalDecision) -> String {
    let freed = decision
        .reclaimable_bytes
        .map(|b| format!(", frees {}", bytes_text(b)))
        .unwrap_or_default();
    match decision.action {
        attn_protocol::WorktreeRemovalAction::Idle => format!("cleanup removes it: idle{freed}"),
        attn_protocol::WorktreeRemovalAction::LowSpace => {
            format!("cleanup removes it: low space{freed}")
        }
        attn_protocol::WorktreeRemovalAction::Keep
        | attn_protocol::WorktreeRemovalAction::Unrecognized(_) => "cleanup keeps it".into(),
    }
}

fn saved_meta(state: &State, s: &SavedWorktree) -> Vec<String> {
    let mut meta = vec![s.branch.clone()];
    meta.push(match epoch_ms(&s.saved_at) {
        Some(at) => format!("saved {}", relative_stamp(at, state.window.now_ms)),
        None => "saved".into(),
    });
    if s.phase != attn_protocol::SavedWorktreePhase::Saved {
        meta.push(format!("{}…", s.phase));
    }
    if let Some(recovery) = &s.recovery {
        meta.extend(recovery.problem.iter().cloned());
        meta.extend(recovery.failure.iter().map(|f| format!("last try: {f}")));
    }
    meta
}

fn note_line(key: &str, row_state: Option<&RowState>, t: &Tokens) -> Option<El> {
    let said = row_state.and_then(RowState::reason)?;
    Some(
        words(said.to_owned(), Type::Small, t.warning)
            .key(key.to_owned())
            .role("status")
            .label(said.to_owned())
            .wrap(),
    )
}

fn glyph(state: &State, w: &Worktree) -> Glyph {
    if refreshing(state, &w.path) {
        Glyph::Refreshing
    } else if w.refresh_error.as_deref().is_some_and(|e| !e.is_empty())
        || w.prunable.unwrap_or_default()
    {
        Glyph::Error
    } else if w.pinned.unwrap_or_default() {
        Glyph::Pinned
    } else if is_leaving(w) || w.sweep_status.as_deref() == Some("scheduled") {
        Glyph::Scheduled
    } else if w.dirty.unwrap_or_default()
        || w.unpushed.is_some_and(|n| n > 0)
        || w.stashes.is_some_and(|n| n > 0)
    {
        Glyph::Dirty
    } else {
        Glyph::Clean
    }
}

fn worktree_row(state: &State, w: &Worktree, selected: bool, t: &Tokens) -> (ListRow, Vec<Block>) {
    let ledger = &state.window.profile.worktrees;
    let path = w.path.clone();
    let row_state = ledger.row_state(&path);
    let running = row_state.and_then(RowState::busy_verb);
    let busy = running.is_some();
    let verbs = verbs(state, w);
    let menu_open = ledger.menu.as_deref() == Some(path.as_str());
    let name = base_name(&path).to_owned();
    let primary = verbs.first().map(|verb| {
        let (p, verb) = (path.clone(), verb.clone());
        let said = match running {
            Some(running) if running.matches(&verb) => running.label().to_owned(),
            _ => verb.label(),
        };
        let button = row_verb(format!("ledger.row.{path}.verb"), said, t);
        if busy {
            button.a11y_value("disabled").opacity(0.5)
        } else {
            button.on_press(move |state: &mut State, tx: &mut Tx| {
                super::run(state, &p, verb.clone(), tx)
            })
        }
    });
    let more = (verbs.len() > 1 && !busy).then(|| {
        let p = path.clone();
        icon_button(
            format!("ledger.row.{path}.more"),
            format!("More for {name}"),
            "···",
            IconSize::Small,
        )
        .expanded(menu_open)
        .on_press(move |state: &mut State, _: &mut Tx| open_menu(state, &p))
    });
    let chosen = path.clone();
    let mut row = ListRow::new(format!("ledger.row.{path}"), name.clone());
    if is_leaving(w) {
        row = row.kept_aside(tag(
            format!("ledger.row.{path}.leaving"),
            LEAVING,
            Tone::Warn,
            t,
        ));
    }
    let row = row
        .lead(mark(glyph(state, w), DotSize::Regular, t))
        .title(name)
        .subtitle_keyed(
            format!("ledger.row.{path}.meta"),
            row_meta(state, w).join("  ·  "),
            t,
        )
        .controls(primary, Reveal::Quiet)
        .hover_controls(more)
        .in_view(selected)
        .role("option")
        .unfocusable()
        .value(if selected { "selected" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::select(state, &chosen);
            tx.focus_and_reveal(LIST, false);
        });
    let under = note_line(&format!("ledger.row.{path}.note"), row_state, t)
        .map(|line| Block::custom(format!("ledger.row.{path}.note.block"), line))
        .into_iter()
        .collect();
    (row, under)
}

fn saved_row(
    state: &State,
    s: &SavedWorktree,
    selected: bool,
    t: &Tokens,
) -> (ListRow, Vec<Block>) {
    let ledger = &state.window.profile.worktrees;
    let key = saved_key(s);
    let row_state = ledger.row_state(&key);
    let running = row_state.and_then(RowState::busy_verb);
    let busy = running.is_some();
    let verbs = saved_verbs(ledger, s);
    let menu_open = ledger.menu.as_deref() == Some(key.as_str());
    let name = base_name(&s.path).to_owned();
    let primary = verbs.first().map(|verb| {
        let (k, verb) = (key.clone(), verb.clone());
        let said = match running {
            Some(running) if running.matches(&verb) => running.label().to_owned(),
            _ => verb.label(),
        };
        let button = row_verb(format!("ledger.row.{key}.verb"), said, t);
        if busy {
            button.a11y_value("disabled").opacity(0.5)
        } else {
            button.on_press(move |state: &mut State, tx: &mut Tx| {
                super::run(state, &k, verb.clone(), tx)
            })
        }
    });
    let more = (verbs.len() > 1 && !busy).then(|| {
        let k = key.clone();
        icon_button(
            format!("ledger.row.{key}.more"),
            format!("More for {name}"),
            "···",
            IconSize::Small,
        )
        .expanded(menu_open)
        .on_press(move |state: &mut State, _: &mut Tx| open_menu(state, &k))
    });
    let chosen = key.clone();
    let row = ListRow::new(format!("ledger.row.{key}"), name.clone())
        .lead(mark(Glyph::Removed, DotSize::Regular, t))
        .title(name)
        .subtitle_keyed(
            format!("ledger.row.{key}.meta"),
            saved_meta(state, s).join("  ·  "),
            t,
        )
        .dimmed(true)
        .controls(primary, Reveal::Quiet)
        .hover_controls(more)
        .in_view(selected)
        .role("option")
        .unfocusable()
        .value(if selected { "selected" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::select(state, &chosen);
            tx.focus_and_reveal(LIST, false);
        });
    let under = note_line(&format!("ledger.row.{key}.note"), row_state, t)
        .map(|line| Block::custom(format!("ledger.row.{key}.note.block"), line))
        .into_iter()
        .collect();
    (row, under)
}

fn swept_row(state: &State, e: &WorktreeSweepEntry, selected: bool, t: &Tokens) -> El {
    let mut meta: Vec<String> = e.branch.iter().cloned().collect();
    meta.push(e.action.clone());
    meta.extend(e.reason.iter().cloned());
    let id = e.id.clone();
    let name = base_name(&e.path).to_owned();
    let mut row = ListRow::new(format!("ledger.row.{}", e.id), name.clone())
        .lead(mark(Glyph::Removed, DotSize::Regular, t))
        .title(name)
        .subtitle_keyed(format!("ledger.row.{}.meta", e.id), meta.join("  ·  "), t)
        .dimmed(true)
        .in_view(selected)
        .role("option")
        .unfocusable();
    if let Some(at) = epoch_ms(&e.at) {
        row = row.aside(words(
            relative_stamp(at, state.window.now_ms),
            Type::Mono,
            t.text_dimmed,
        ));
    }
    row.build(t)
        .a11y_value(if selected { "selected" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::select(state, &id);
            tx.focus_and_reveal(LIST, false);
        })
}

fn copy_path(path: &str, copied: bool, t: &Tokens) -> El {
    let p = path.to_owned();
    super::super::view::copy_path(
        "ledger.inspector.path.copy",
        &tilde_path(path),
        copied,
        t,
        move |state: &mut State, tx: &mut Tx| super::super::copy(state, p.clone(), tx),
    )
}

fn session_label(state: &State, id: &str) -> Option<String> {
    state
        .facts
        .sessions
        .iter()
        .find(|s| is_profile_session_here(state, s) && s.id.as_str() == id)
        .map(|s| crate::sidebar::model::display_name(s, &state.facts.harnesses))
}

pub(crate) fn row_menu(state: &State, t: &Tokens) -> Vec<El> {
    let ledger = &state.window.profile.worktrees;
    let Some(key) = ledger.menu.as_deref() else {
        return Vec::new();
    };
    let Some(row) = super::active_rows(state)
        .into_iter()
        .find(|r| r.key() == key)
    else {
        return Vec::new();
    };
    let verbs = row_verbs(state, row)
        .into_iter()
        .map(|v| (v.label(), v))
        .collect();
    super::super::view::verb_menu(
        key,
        base_name(key),
        verbs,
        super::run,
        |state| state.window.profile.worktrees.menu = None,
        t,
    )
}

pub(crate) fn inspector(state: &State, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let chosen = super::selected_key(state);
    let copied = state.window.ledger.copied.as_deref();
    match ledger.scope {
        Scope::Active => {
            let row =
                chosen.and_then(|k| super::active_rows(state).into_iter().find(|r| r.key() == k));
            match row {
                Some(Row::Live(w)) => return worktree_inspector(state, w, copied, t),
                Some(Row::Saved(s)) => return saved_inspector(state, s, copied, t),
                None => {}
            }
        }
        Scope::Removed => {
            if let Some(e) = chosen.and_then(|k| ledger.sweep_log().iter().find(|e| e.id == k)) {
                let mut facts = Facts::new("ledger.inspector.facts")
                    .control(
                        "ledger.inspector.path",
                        "Path",
                        copy_path(&e.path, copied == Some(&e.path), t),
                    )
                    .fact(
                        "ledger.inspector.repository",
                        "Repository",
                        tilde_path(&e.main_repo),
                    );
                if let Some(branch) = &e.branch {
                    facts = facts.fact("ledger.inspector.branch", "Branch", branch);
                }
                if let Some(at) = epoch_ms(&e.at) {
                    facts = facts.fact("ledger.inspector.when", "When", full_stamp(at));
                }
                if let Some(reason) = &e.reason {
                    facts = facts.fact("ledger.inspector.why", "Why", reason);
                }
                return Inspector::new("ledger.inspector", base_name(&e.path).to_owned())
                    .kicker(kicker_line(Glyph::Removed, &e.action, t))
                    .block(facts.build(t))
                    .build(t);
            }
        }
    }
    super::super::view::nothing_selected("Pick a row to read it here.", t)
}

fn worktree_inspector(state: &State, w: &Worktree, copied: Option<&str>, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let now = state.window.now_ms;
    let path = w.path.clone();
    let row_state = ledger.row_state(&path);
    let sweep = sweep_word(w, now);
    let mut kicker: Vec<String> = (!is_leaving(w))
        .then(|| sweep.clone())
        .into_iter()
        .collect();
    if refreshing(state, &path) {
        kicker.push("refreshing…".into());
    }
    let mut inspector = Inspector::new("ledger.inspector", base_name(&path).to_owned());
    if !kicker.is_empty() {
        inspector = inspector.kicker(kicker_line(glyph(state, w), &kicker.join(" · "), t));
    }
    let repository = lines(
        std::iter::once(value(tilde_path(&w.main_repo), t)).chain(
            ledger
                .integration(&w.main_repo)
                .map(|branch| aside(format!("merges into {branch}"), t)),
        ),
    );
    let sha = w.head_sha.as_deref().unwrap_or_default();
    let short = sha.get(..12).unwrap_or(sha);
    let detached = w.detached.unwrap_or_default();
    let branch = lines(
        std::iter::once(value(
            &if detached {
                format!("detached at {short}")
            } else if w.branch.is_empty() {
                "—".into()
            } else {
                w.branch.clone()
            },
            t,
        ))
        .chain((!detached && !sha.is_empty()).then(|| aside(short.to_owned(), t))),
    );
    let words = state_words(w);
    let observed = match w.observed_at.as_deref().and_then(epoch_ms) {
        Some(at) => format!("observed {}", relative_stamp(at, now)),
        None => "not refreshed yet".into(),
    };
    let state_lines = lines([
        value(
            &if words.is_empty() {
                "clean".into()
            } else {
                words.join("  ·  ")
            },
            t,
        ),
        aside(&observed, t),
    ]);
    let activity = w.last_activity_at.as_deref().and_then(epoch_ms).map(|at| {
        value_with(
            &full_stamp(at),
            &format!("({})", relative_stamp(at, now)),
            t,
        )
    });
    let leaving = is_leaving(w).then_some(w.sweep_at.as_deref());
    let deleted_at = leaving.flatten().and_then(epoch_ms).map(full_stamp);
    let reason = match deleted_at {
        Some(at) => Some(format!("will be deleted after {at}")),
        None => (w.sweep_reason.as_deref().filter(|r| !r.is_empty()))
            .map(|r| name_ids(r, |id| session_label(state, id))),
    }
    .map(|reason| aside(reason, t).key("ledger.inspector.sweep-reason"));
    let kept_since = w
        .pinned
        .unwrap_or_default()
        .then(|| w.pinned_at.as_deref().and_then(epoch_ms))
        .flatten()
        .map(|at| aside(format!("kept since {}", full_stamp(at)), t));
    let next_check = w
        .next_check_at
        .as_deref()
        .filter(|_| leaving.is_none())
        .and_then(epoch_ms)
        .map(|at| aside(format!("next check {}", until_or_due(at, now)), t));
    let sweep_lines = lines(
        std::iter::once(match leaving {
            Some(_) => {
                El::from(tag("ledger.inspector.leaving", LEAVING, Tone::Warn, t)).self_start()
            }
            None => value(&sweep, t),
        })
        .chain(reason)
        .chain(kept_since)
        .chain(next_check),
    );
    let cleanup = ledger.decision(&path).map(|decision| {
        lines(
            std::iter::once(value(cleanup_words(decision), t)).chain(
                decision
                    .reasons
                    .iter()
                    .map(|r| aside(name_ids(r, |id| session_label(state, id)), t)),
            ),
        )
    });
    let live = live_sessions(state, &path);
    let none_live = live.is_empty().then(|| aside("none live here", t));
    let led_by_link = none_live.is_none();
    let away = ledger.machine.is_some();
    let sessions = lines(
        none_live
            .into_iter()
            .chain(live.into_iter().map(|s| {
                let (p, id, name) = (path.clone(), s.id.clone(), s.name.clone());
                link(
                    &format!("ledger.inspector.session.{}", s.id),
                    &s.name,
                    t,
                    move |state: &mut State, tx: &mut Tx| {
                        super::run(
                            state,
                            &p,
                            Verb::GoTo {
                                id: id.clone(),
                                name: name.clone(),
                            },
                            tx,
                        )
                    },
                )
            }))
            .chain((!away).then(|| {
                let p = path.clone();
                link(
                    "ledger.inspector.sessions-here",
                    "every session that ran here →",
                    t,
                    move |state: &mut State, tx: &mut Tx| {
                        super::run(state, &p, Verb::SessionsHere, tx)
                    },
                )
            })),
    );
    let delete = if row_state.and_then(RowState::unsaved).is_some() {
        Verb::SaveAndDelete
    } else if ledger.in_use(&path) {
        Verb::CloseAndDelete
    } else {
        Verb::Delete
    };
    let keep = Verb::Keep(!w.pinned.unwrap_or_default());
    let actions = action_buttons(
        &path,
        std::iter::once(keep)
            .chain((!away).then_some(delete))
            .collect(),
        row_state,
        t,
    );
    let mut facts = Facts::new("ledger.inspector.facts")
        .control(
            "ledger.inspector.path",
            "Path",
            copy_path(&path, copied == Some(path.as_str()), t),
        )
        .item("ledger.inspector.repository", "Repository", repository)
        .item("ledger.inspector.branch", "Branch", branch)
        .item("ledger.inspector.state", "State", state_lines);
    if let Some(activity) = activity {
        facts = facts.item("ledger.inspector.last-activity", "Last activity", activity);
    }
    facts = facts.item("ledger.inspector.sweep", "Sweep", sweep_lines);
    if let Some(cleanup) = cleanup {
        facts = facts.item("ledger.inspector.cleanup", "Cleanup", cleanup);
    }
    facts = if led_by_link {
        facts.control("ledger.inspector.sessions", "Sessions", sessions)
    } else {
        facts.item("ledger.inspector.sessions", "Sessions", sessions)
    };
    note_line("ledger.inspector.note", row_state, t)
        .into_iter()
        .chain(
            row_state
                .and_then(RowState::unsaved)
                .map(|u| unsaved_lines(u, t)),
        )
        .chain([actions])
        .fold(inspector.block(facts.build(t)), Inspector::push)
        .build(t)
}

fn until_or_due(at: i64, now: i64) -> String {
    if at > now {
        format!("in {}", until_stamp(at, now))
    } else {
        "due".into()
    }
}

fn action_buttons(key: &str, verbs: Vec<Verb>, row_state: Option<&RowState>, t: &Tokens) -> El {
    let running = row_state.and_then(RowState::busy_verb);
    let busy = running.is_some();
    Inline::tight().children(verbs.into_iter().enumerate().map(|(at, verb)| {
        let words = match running {
            Some(running) if running.matches(&verb) => running.label().to_owned(),
            _ => verb.label(),
        };
        let look = match verb {
            Verb::Delete
            | Verb::CloseAndDelete
            | Verb::SaveAndDelete
            | Verb::FinishRemoval
            | Verb::Discard
            | Verb::DiscardNow => Look::Danger,
            Verb::Keep(_) | Verb::Restore => Look::Primary,
            _ => Look::Quiet,
        };
        let el = verb_button(&format!("ledger.inspector.action.{at}"), words, look, t);
        if busy {
            el.a11y_value("disabled").opacity(0.5)
        } else {
            let k = key.to_owned();
            el.on_press(move |state: &mut State, tx: &mut Tx| {
                super::run(state, &k, verb.clone(), tx)
            })
        }
    }))
}

fn porcelain_status(status: &str) -> String {
    status.replace(' ', "·")
}

fn unsaved_lines(unsaved: &WorktreeUnsavedPreview, t: &Tokens) -> El {
    let count = unsaved.files.len() as i64 + unsaved.omitted;
    let these = if count == 1 {
        "this file".to_owned()
    } else {
        format!("these {count} files")
    };
    let cost = format!(
        "Save changes and delete writes {these} ({}) into this repository's local Git, where anyone who can read the repository can read them. Nothing is pushed, and Restore puts them back.",
        bytes_text(unsaved.bytes)
    );
    let files = unsaved.files.iter().map(|f| {
        value_with(
            &format!("{}  {}", porcelain_status(&f.status), f.path),
            &bytes_text(f.bytes),
            t,
        )
    });
    let omitted = (unsaved.omitted > 0).then(|| aside(format!("and {} more", unsaved.omitted), t));
    lines(
        std::iter::once(
            words(cost.clone(), Type::Small, t.text_secondary)
                .key("ledger.inspector.unsaved.cost")
                .label(cost)
                .wrap(),
        )
        .chain(files)
        .chain(omitted),
    )
    .key("ledger.inspector.unsaved")
}

fn loss_lines(loss: &WorktreeSavedLoss, t: &Tokens) -> El {
    let commits = loss.commits.len() as i64 + loss.commits_omitted;
    let files = loss.files.len() as i64 + loss.files_omitted;
    let said = if commits == 0 && files == 0 {
        "Discarding it loses nothing: no commit is only in the save, and it holds no changes."
            .to_owned()
    } else {
        format!(
            "Discard for good loses {commits} {} no branch, remote or tag reaches and {files} saved {} ({}). The branch and whatever is at the path stay.",
            if commits == 1 { "commit" } else { "commits" },
            if files == 1 { "file" } else { "files" },
            bytes_text(loss.bytes)
        )
    };
    let commit_lines = loss
        .commits
        .iter()
        .map(|c| value_with(&c.subject, c.commit.get(..12).unwrap_or(&c.commit), t));
    let file_lines = loss.files.iter().map(|f| {
        value_with(
            &format!("{}  {}", porcelain_status(&f.status), f.path),
            &bytes_text(f.bytes),
            t,
        )
    });
    let more = (loss.commits_omitted + loss.files_omitted > 0).then(|| {
        aside(
            format!("and {} more", loss.commits_omitted + loss.files_omitted),
            t,
        )
    });
    lines(
        std::iter::once(
            words(said.clone(), Type::Small, t.text_secondary)
                .key("ledger.inspector.loss.cost")
                .label(said)
                .wrap(),
        )
        .chain(commit_lines)
        .chain(file_lines)
        .chain(more),
    )
    .key("ledger.inspector.loss")
}

fn saved_inspector(state: &State, s: &SavedWorktree, copied: Option<&str>, t: &Tokens) -> El {
    let ledger = &state.window.profile.worktrees;
    let key = saved_key(s);
    let row_state = ledger.row_state(&key);
    let mut facts = Facts::new("ledger.inspector.facts")
        .control(
            "ledger.inspector.path",
            "Path",
            copy_path(&s.path, copied == Some(s.path.as_str()), t),
        )
        .fact(
            "ledger.inspector.repository",
            "Repository",
            tilde_path(&s.main_repo),
        )
        .fact("ledger.inspector.branch", "Branch", &s.branch);
    if let Some(at) = epoch_ms(&s.saved_at) {
        facts = facts.fact("ledger.inspector.when", "Saved", full_stamp(at));
    }
    match &s.recovery {
        Some(recovery) => {
            if let Some(problem) = &recovery.problem {
                facts = facts.fact("ledger.inspector.problem", "Waiting on", problem);
            }
            if let Some(failure) = &recovery.failure {
                facts = facts.fact("ledger.inspector.failure", "Last try", failure);
            }
        }
        None => {
            facts = facts.fact(
                "ledger.inspector.owner",
                "Restore",
                "only the profile it was saved for",
            );
        }
    }
    let actions = action_buttons(&key, saved_verbs(ledger, s), row_state, t);
    note_line("ledger.inspector.note", row_state, t)
        .into_iter()
        .chain(row_state.and_then(RowState::loss).map(|l| loss_lines(l, t)))
        .chain([actions])
        .fold(
            Inspector::new("ledger.inspector", base_name(&s.path).to_owned())
                .kicker(kicker_line(Glyph::Removed, s.phase.as_str(), t))
                .block(facts.build(t)),
            Inspector::push,
        )
        .build(t)
}

/// What the home can do about its own worktrees: read them again, and preview their cleanup.
fn upkeep(state: &State, t: &Tokens) -> [El; 2] {
    let ledger = &state.window.profile.worktrees;
    let asked = match ledger.refresh_asked_at() {
        Some(at) => {
            format!(
                "refresh · asked {}",
                relative_stamp(at, state.window.now_ms)
            )
        }
        None => "refresh".into(),
    };
    let refresh = status_link("ledger.refresh", asked, t)
        .on_press(|state: &mut State, tx: &mut Tx| super::refresh(state, tx));
    let preview = match ledger.preview() {
        Some(Preview::Reading { progress, .. }) => {
            let said = match progress {
                Some(p) => format!(
                    "previewing · reading {} of {} · {}",
                    p.done + 1,
                    p.total,
                    base_name(&p.path)
                ),
                None => "previewing…".into(),
            };
            status_text(said.clone(), t.text_tertiary)
                .key("ledger.preview")
                .role("status")
                .label(said)
        }
        other => {
            let said = match other {
                Some(Preview::Read(read)) => {
                    let going = read
                        .decisions
                        .iter()
                        .filter(|d| d.action != attn_protocol::WorktreeRemovalAction::Keep)
                        .count();
                    format!("preview cleanup · {going} would go")
                }
                _ => "preview cleanup".into(),
            };
            status_link("ledger.preview", said, t)
                .on_press(|state: &mut State, tx: &mut Tx| super::preview(state, tx))
        }
    };
    [refresh, preview]
}

pub(crate) fn status(state: &State, t: &Tokens) -> Vec<El> {
    let ledger = &state.window.profile.worktrees;
    let mut counts = Vec::new();
    match ledger.scope {
        Scope::Active => {
            let all = super::active_rows(state);
            let saved = all.iter().filter(|r| matches!(r, Row::Saved(_))).count();
            let rows: Vec<&Worktree> = all
                .iter()
                .filter_map(|r| match r {
                    Row::Live(w) => Some(*w),
                    Row::Saved(_) => None,
                })
                .collect();
            let shown = rows.len();
            let kept = rows.iter().filter(|w| w.pinned.unwrap_or_default()).count();
            let dirty = rows.iter().filter(|w| w.dirty.unwrap_or_default()).count();
            let leaving = rows.iter().filter(|w| is_leaving(w)).count();
            let scheduled = rows
                .iter()
                .filter(|w| {
                    w.sweep_status.as_deref() == Some("scheduled") && !w.pinned.unwrap_or_default()
                })
                .count();
            counts.push(format!(
                "{shown} {}",
                if shown == 1 { "worktree" } else { "worktrees" }
            ));
            for (n, words) in [
                (kept, "kept"),
                (dirty, "dirty"),
                (leaving, LEAVING),
                (scheduled, "scheduled"),
                (saved, "saved"),
            ] {
                if n > 0 {
                    counts.push(format!("{n} {words}"));
                }
            }
            let hidden = ledger.all().len() + ledger.saved().len() - all.len();
            if hidden > 0 {
                counts.push(format!("{hidden} hidden by the query"));
            }
        }
        Scope::Removed => counts.push(format!("{} removed", super::removed_rows(state).len())),
    }
    let mut out = vec![status_text(counts.join("  ·  "), t.text_tertiary).key("ledger.counts")];
    if ledger.machine.is_none() {
        out.extend(upkeep(state, t));
    }
    if let Some(error) = ledger.error() {
        out.push(
            status_text(error.to_owned(), t.error)
                .key("ledger.error")
                .role("alert")
                .label(error.to_owned()),
        );
    }
    out
}

fn open_menu(state: &mut State, path: &str) {
    super::select(state, path);
    let ledger = &mut state.window.profile.worktrees;
    ledger.menu = Some(path.to_owned());
}

pub(crate) fn panel_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let chosen = super::selected_key(state);
    let ledger = &state.window.profile.worktrees;
    let row = chosen
        .as_ref()
        .filter(|_| ledger.scope == Scope::Active)
        .and_then(|k| {
            super::active_rows(state)
                .into_iter()
                .find(|r| r.key() == *k)
        });
    let yank = match (ledger.scope, row) {
        (Scope::Active, Some(Row::Live(w))) => Some(w.path.clone()),
        (Scope::Active, Some(Row::Saved(s))) => Some(s.path.clone()),
        (Scope::Active, None) => None,
        (Scope::Removed, _) => chosen
            .as_ref()
            .and_then(|k| ledger.sweep_log().iter().find(|e| e.id == *k))
            .map(|e| e.path.clone()),
    };
    let verb_count = row.map_or(0, |r| row_verbs(state, r).len());
    let path = row.map(|r| r.key());
    match &ev.key {
        Key::Down => super::step(state, 1),
        Key::Up => super::step(state, -1),
        Key::Home => super::step(state, isize::MIN / 2),
        Key::End => super::step(state, isize::MAX / 2),
        Key::Enter => match path {
            Some(p) => super::run_nth(state, &p, 0, tx),
            None => return false,
        },
        Key::Right => match path {
            Some(p) if verb_count > 1 => open_menu(state, &p),
            _ => return false,
        },
        Key::Text(typed) => match (typed.as_str(), path) {
            ("j", _) => super::step(state, 1),
            ("k", _) => super::step(state, -1),
            (".", Some(p)) if verb_count > 1 => open_menu(state, &p),
            ("y", _) if yank.is_some() => super::super::copy(state, yank.unwrap_or_default(), tx),
            (digit, Some(p)) if digit.len() == 1 && ("1"..="9").contains(&digit) => {
                let index = usize::from(digit.as_bytes()[0] - b'1');
                super::run_nth(state, &p, index, tx);
            }
            _ => return false,
        },
        _ => return false,
    }
    true
}

pub(crate) fn back_out(state: &mut State) -> bool {
    let Some(key) = super::selected_key(state) else {
        return false;
    };
    let ledger = &mut state.window.profile.worktrees;
    if ledger.rows.get(&key).is_some_and(RowState::is_confirming) {
        ledger.rows.remove(&key);
        true
    } else {
        false
    }
}

fn query_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.key != Key::Escape {
        return false;
    }
    let ledger = &mut state.window.profile.worktrees;
    if ledger.query.text.is_empty() {
        tx.focus_and_reveal(LIST, false);
    } else {
        ledger.query = rune::TextEdit::default();
        super::query_edited(state);
        tx.focus_and_reveal(QUERY, false);
    }
    true
}
