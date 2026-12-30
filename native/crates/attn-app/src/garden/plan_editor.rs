use std::collections::BTreeMap;

use attn_markdown::attndoc::{export_markdown, import_markdown};
use attn_protocol::{
    DocBlockOpenMessage, DocBlockOpsMessage, DocBlockRefusedMessage, DocBlockSnapshotMessage,
    MarkdownAnnotationAnchor, Seed,
};
use rune::{TextEdit, Tx};

use crate::State;
use crate::attndoc::editor::AttnDocEditor;
use crate::attndoc::leaving::{self, close_remote};
use crate::attndoc::session::{BlockOtSession, OnOpsOutcome};
use crate::attndoc::{Block, Doc, ParseOutcome, Run, SCHEMA_VERSION, parse_tolerant};
use crate::markdown::{anchoring, drafts, marks};
use crate::setting;
use crate::sync_queue::RefusalOutcome;

pub(crate) const ATTN_DOCS_ENABLED: &str = "attn_docs_enabled";

pub(crate) fn editor_key(prefix: &str) -> String {
    format!("{prefix}.plan.editor")
}

pub(crate) fn active_for(facts: &attn_client::Facts, seed: &Seed) -> bool {
    setting::on(&facts.settings, ATTN_DOCS_ENABLED)
        || seed
            .body_doc_json
            .as_deref()
            .is_some_and(|raw| !raw.trim().is_empty())
}

#[derive(Default)]
pub(crate) struct PlanEditors {
    surfaces: BTreeMap<String, PlanSurface>,
    attach_gen: u64,
    opened: u64,
    closed_annotate: TextEdit,
}

pub(super) struct PlanSurface {
    pub(super) seed_id: String,
    profile_id: String,
    opened: u64,
    read_only: bool,
    placeholder: bool,
    pub(super) editor: AttnDocEditor,
    seeded_doc_json: Option<String>,
    session: BlockOtSession,
    attaching: Option<u64>,
    reconnect_wanted: bool,
    attach_failed: bool,
    pub(super) save_error: Option<String>,
    pub(super) annotating: Option<AnnotationDraft>,
}

pub(super) struct AnnotationDraft {
    pub(super) block_id: Option<String>,
    pub(super) quote: String,
    pub(super) prefix: String,
    pub(super) suffix: String,
    pub(super) start_u16: usize,
    pub(super) end_u16: usize,
    pub(super) text: TextEdit,
}

/// The plan a seed tile has open, which can be ahead of the body the daemon last sent.
#[derive(Clone, Copy)]
pub(crate) struct OpenPlan<'a> {
    doc: &'a crate::attndoc::Doc,
    pub(crate) version: (u64, u64),
}

impl OpenPlan<'_> {
    /// The Markdown of the open plan: `body` itself while the two hold the same blocks.
    pub(crate) fn markdown(&self, body: &str) -> String {
        let open = export_markdown(self.doc);
        match export_markdown(&import_markdown(body)) == open {
            true => body.to_owned(),
            false => open,
        }
    }
}

impl PlanEditors {
    pub(crate) fn open_in_tile(&self, seed_id: &str) -> Option<OpenPlan<'_>> {
        (self.surfaces.iter())
            .filter(|(key, _)| key.starts_with("seed-tile."))
            .map(|(_, surface)| surface)
            .find(|surface| surface.seed_id == seed_id && !surface.placeholder)
            .map(|surface| OpenPlan {
                doc: &surface.editor.doc,
                version: (surface.opened, surface.editor.edit_rev),
            })
    }

    pub(super) fn get(&self, editor_key: &str) -> Option<&PlanSurface> {
        self.surfaces.get(editor_key)
    }

    pub(super) fn editor(&self, editor_key: &str) -> Option<&AttnDocEditor> {
        self.surfaces.get(editor_key).map(|s| &s.editor)
    }

    pub(super) fn annotating(&self, editor_key: &str) -> Option<&AnnotationDraft> {
        self.surfaces
            .get(editor_key)
            .and_then(|s| s.annotating.as_ref())
    }
}

fn viewport(state: &State, editor_key: &str) -> String {
    let prefix = editor_key
        .strip_suffix(".plan.editor")
        .unwrap_or(editor_key);
    if prefix == "garden" && super::view::columns(state) {
        super::reading::READER.to_owned()
    } else {
        format!("{prefix}.viewport")
    }
}

pub(super) fn menus(state: &State, t: &attn_ui::Tokens, layers: &mut Vec<rune::El>) {
    for (editor_key, surface) in &state.window.garden.plan_editors.surfaces {
        crate::attndoc::editor::view::menus(
            &surface.editor,
            (editor_key, &viewport(state, editor_key)),
            editor_of_mut,
            edited,
            t,
            layers,
        );
    }
}

pub(crate) fn editor_of<'a>(state: &'a State, editor_key: &str) -> Option<&'a AttnDocEditor> {
    state.window.garden.plan_editors.editor(editor_key)
}

pub(crate) fn editor_of_mut<'a>(
    state: &'a mut State,
    editor_key: &str,
) -> Option<&'a mut AttnDocEditor> {
    state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(editor_key)
        .map(|s| &mut s.editor)
}

pub(crate) fn edited(state: &mut State, editor_key: &str, tx: &mut Tx) {
    let ops = {
        let Some(surface) = state
            .window
            .garden
            .plan_editors
            .surfaces
            .get_mut(editor_key)
        else {
            return;
        };
        surface.editor.drain_ops()
    };
    if ops.is_empty() {
        return;
    }
    state.window.garden.revision += 1;
    let needs_attach = {
        let Some(surface) = state
            .window
            .garden
            .plan_editors
            .surfaces
            .get_mut(editor_key)
        else {
            return;
        };
        surface.session.push_ops(ops);
        !surface.session.attached()
            && surface.attaching.is_none()
            && !surface.attach_failed
            && state.facts.connection == attn_client::Connection::Connected
    };
    if needs_attach {
        attach(state, editor_key, tx);
    } else {
        flush_session(state, editor_key);
    }
}

pub(crate) fn start_annotate(state: &mut State, editor_key: &str, tx: &mut Tx) {
    let draft = {
        let Some(surface) = state.window.garden.plan_editors.surfaces.get(editor_key) else {
            return;
        };
        let active_id = surface
            .editor
            .active_block
            .clone()
            .or_else(|| surface.editor.doc.blocks.first().map(|b| b.id.clone()));
        let (block_id, quote, prefix, suffix, start_u16, end_u16) = match active_id {
            Some(ref id) => {
                let text = surface
                    .editor
                    .doc
                    .block(id)
                    .map(|b| b.plain_text())
                    .unwrap_or_default();
                let (s, e) = surface.editor.selected_range(id).unwrap_or((0, text.len()));
                let q = text.get(s..e).unwrap_or(&text).trim().to_owned();
                if q.is_empty() {
                    (None, String::new(), String::new(), String::new(), 0, 0)
                } else {
                    let before = text.get(..s).unwrap_or_default();
                    let after = text.get(e..).unwrap_or_default();
                    let pfx = take_tail_chars(before, 32);
                    let sfx = take_head_chars(after, 32);
                    let s_u16 = before.encode_utf16().count();
                    let e_u16 = s_u16 + q.encode_utf16().count();
                    (Some(id.clone()), q, pfx, sfx, s_u16, e_u16)
                }
            }
            None => (None, String::new(), String::new(), String::new(), 0, 0),
        };
        AnnotationDraft {
            block_id,
            quote,
            prefix,
            suffix,
            start_u16,
            end_u16,
            text: TextEdit::default(),
        }
    };
    if let Some(surface) = state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(editor_key)
    {
        surface.annotating = Some(draft);
        state.window.garden.revision += 1;
        tx.focus_when_shown_and_reveal(format!("{editor_key}.annotate.input"), false);
    }
}

pub(crate) fn edit_annotate<'a>(state: &'a mut State, editor_key: &str) -> &'a mut TextEdit {
    state.window.garden.revision += 1;
    let pe = &mut state.window.garden.plan_editors;
    if let Some(text) = pe
        .surfaces
        .get_mut(editor_key)
        .and_then(|s| s.annotating.as_mut())
        .map(|a| &mut a.text)
    {
        return text;
    }
    &mut pe.closed_annotate
}

pub(crate) fn cancel_annotate(state: &mut State, editor_key: &str, tx: &mut Tx) {
    if let Some(surface) = state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(editor_key)
    {
        surface.annotating = None;
        state.window.garden.revision += 1;
        tx.blur();
    }
}

pub(crate) fn submit_annotate(state: &mut State, editor_key: &str, tx: &mut Tx) {
    let extracted = {
        let Some(surface) = state
            .window
            .garden
            .plan_editors
            .surfaces
            .get_mut(editor_key)
        else {
            return;
        };
        let Some(draft) = surface.annotating.as_ref() else {
            return;
        };
        let comment = draft.text.text.trim().to_owned();
        if comment.is_empty() {
            return;
        }
        let seed_id = surface.seed_id.clone();
        let block_id = draft.block_id.clone();
        let quote = draft.quote.clone();
        let prefix = draft.prefix.clone();
        let suffix = draft.suffix.clone();
        let start_u16 = draft.start_u16;
        let end_u16 = draft.end_u16;
        surface.annotating = None;
        (
            seed_id, block_id, quote, prefix, suffix, start_u16, end_u16, comment,
        )
    };
    state.window.garden.revision += 1;
    tx.blur();

    let (seed_id, block_id, quote, prefix, suffix, start_u16, end_u16, comment) = extracted;
    let source = drafts::Source::Seed(seed_id.clone());
    let uri = source.uri();
    let now_ms = state.window.now_ms;
    let body = super::shown_seed(&state.window.profile.garden, super::seeds(state), &seed_id)
        .map(|s| s.body.clone())
        .unwrap_or_default();

    let mark = if !quote.is_empty() {
        let exact_anchor = state
            .drafts
            .get(&uri)
            .and_then(|d| d.passages.as_ref())
            .and_then(|(_, passages)| {
                find_passage_anchor(&passages.blocks, &quote, &prefix, &suffix)
            });
        let anchor = exact_anchor.unwrap_or_else(|| MarkdownAnnotationAnchor {
            block_id: block_id.unwrap_or_else(|| "b_01".into()),
            content_hash: anchoring::content_hash(&body),
            start: start_u16 as i64,
            end: end_u16 as i64,
            start_line: 1,
            end_line: 1,
            exact: quote,
            prefix,
            suffix,
            ..MarkdownAnnotationAnchor::default()
        });
        marks::new_mark(anchor, marks::Saying::Comment(comment), now_ms)
    } else {
        marks::overall_note(comment, now_ms)
    };

    drafts::add_mark(state, source, mark, |_, _, _| {}, tx);
}

fn take_tail_chars(s: &str, max_chars: usize) -> String {
    let total = s.chars().count();
    s.chars().skip(total.saturating_sub(max_chars)).collect()
}

fn take_head_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn normalize_smart_punct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201C}' | '\u{201D}' => out.push('"'),
            '\u{2013}' => out.push_str("--"),
            '\u{2014}' => out.push_str("---"),
            '\u{2026}' => out.push_str("..."),
            _ => out.push(ch),
        }
    }
    out
}

fn normalize_u16_with_map(units: &[u16]) -> (String, Vec<usize>) {
    let raw = String::from_utf16_lossy(units);
    let mut out = String::with_capacity(raw.len());
    let mut map = Vec::with_capacity(raw.len() + 1);
    let mut u16_pos = 0usize;
    for ch in raw.chars() {
        let rep = match ch {
            '\u{2018}' | '\u{2019}' => "'",
            '\u{201C}' | '\u{201D}' => "\"",
            '\u{2013}' => "--",
            '\u{2014}' => "---",
            '\u{2026}' => "...",
            _ => {
                let start = out.len();
                out.push(ch);
                for _ in start..out.len() {
                    map.push(u16_pos);
                }
                u16_pos += ch.len_utf16();
                continue;
            }
        };
        for b in rep.bytes() {
            out.push(b as char);
            map.push(u16_pos);
        }
        u16_pos += ch.len_utf16();
    }
    map.push(u16_pos);
    (out, map)
}

fn context_overlap(a: &str, b: &str, from_end: bool) -> usize {
    if a.is_empty() || b.is_empty() {
        return 0;
    }
    if from_end {
        a.chars()
            .rev()
            .zip(b.chars().rev())
            .take_while(|(x, y)| x == y)
            .count()
    } else {
        a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
    }
}

fn find_passage_anchor(
    blocks: &anchoring::Blocks,
    quote: &str,
    prefix: &str,
    suffix: &str,
) -> Option<MarkdownAnnotationAnchor> {
    let norm_quote = normalize_smart_punct(quote);
    if norm_quote.is_empty() {
        return None;
    }
    let norm_prefix = normalize_smart_punct(prefix);
    let norm_suffix = normalize_smart_punct(suffix);
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for (idx, blk) in blocks.blocks.iter().enumerate() {
        let (norm_blk, byte_to_u16) = normalize_u16_with_map(&blk.text);
        let mut search_from = 0usize;
        while let Some(rel) = norm_blk[search_from..].find(&norm_quote) {
            let start_b = search_from + rel;
            let end_b = start_b + norm_quote.len();
            let start_u16 = byte_to_u16[start_b];
            let end_u16 = byte_to_u16[end_b];
            let score = context_overlap(&norm_blk[..start_b], &norm_prefix, true)
                + context_overlap(&norm_blk[end_b..], &norm_suffix, false);
            if best.is_none_or(|(best_score, _, _, _)| score > best_score) {
                best = Some((score, idx, start_u16, end_u16));
            }
            search_from = start_b + 1;
            while search_from < norm_blk.len() && !norm_blk.is_char_boundary(search_from) {
                search_from += 1;
            }
        }
    }
    let (_, idx, start_u16, end_u16) = best?;
    blocks.anchor(idx, start_u16, end_u16)
}

pub(crate) fn escape_garden(state: &mut State, tx: &mut Tx) -> bool {
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return false;
    };
    if focused.starts_with("garden.plan.editor.") {
        tx.focus_and_reveal(super::BODY, false);
        return true;
    }
    let _ = state;
    false
}

pub(crate) fn escape_tile(state: &mut State, tx: &mut Tx) -> bool {
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return false;
    };
    if let Some(prefix) = focused.strip_suffix(".annotate.input")
        && prefix.starts_with("seed-tile.")
    {
        cancel_annotate(state, prefix, tx);
        return true;
    }
    if focused.starts_with("seed-tile.") && focused.contains(".plan.editor.") {
        tx.blur();
        return true;
    }
    false
}

struct WantedSurface {
    editor_key: String,
    seed_id: String,
    read_only: bool,
}

fn wanted_surfaces(state: &State) -> Vec<WantedSurface> {
    let mut out = Vec::new();
    let a1_flag = setting::on(&state.facts.settings, ATTN_DOCS_ENABLED);
    let garden = &state.window.profile.garden;
    let seeds = super::seeds(state);

    let mut consider = |editor_key: String, seed_id: String, read_only: bool| {
        if seed_id.is_empty() {
            return;
        }
        let shown = super::shown_seed(garden, seeds, &seed_id);
        let has_a1 = shown
            .and_then(|s| s.body_doc_json.as_deref())
            .is_some_and(|raw| !raw.trim().is_empty());
        if !a1_flag && !has_a1 {
            return;
        }
        if read_only && shown.is_some_and(|s| s.body.trim().is_empty()) && !has_a1 {
            return;
        }
        if !out
            .iter()
            .any(|w: &WantedSurface| w.editor_key == editor_key)
        {
            out.push(WantedSurface {
                editor_key,
                seed_id,
                read_only,
            });
        }
    };

    if let Some(tile) = &state.window.tile {
        if let Some(desktop) = state.facts.desktops.iter().find(|d| d.id == tile.desktop)
            && let Some(leaf) = desktop.leaves().into_iter().find(|l| l.id == tile.leaf)
            && let Some(("seed", params)) = leaf.tile()
        {
            consider(
                editor_key(&format!("seed-tile.{}", leaf.id)),
                params.to_owned(),
                false,
            );
        }
        return out;
    }

    for leaf in state.facts.desktops.iter().flat_map(|d| d.leaves()) {
        if let Some(("seed", params)) = leaf.tile() {
            consider(
                editor_key(&format!("seed-tile.{}", leaf.id)),
                params.to_owned(),
                false,
            );
        }
    }
    if super::mode(state) != super::Mode::Closed
        && !super::shows_board(state)
        && let Some(seed_id) = state.window.profile.garden.trail.last()
    {
        consider(editor_key("garden"), seed_id.clone(), false);
    }
    if let Some(seed_id) = crate::asks::panel::shown_seed(state) {
        consider(editor_key("asks.panel.seed"), seed_id, true);
    }
    out
}

fn make_editor(seed: Option<&Seed>, read_only: bool) -> (AttnDocEditor, Option<String>, bool) {
    if let Some(raw) = seed
        .and_then(|s| s.body_doc_json.as_deref())
        .filter(|raw| !raw.trim().is_empty())
        && let ParseOutcome::Parsed { doc, .. } = parse_tolerant(raw)
    {
        let mut ed = AttnDocEditor::from_doc(doc);
        ed.read_only = read_only;
        return (ed, Some(raw.to_owned()), false);
    }
    let body = seed.map(|s| s.body.as_str()).unwrap_or_default();
    let runs = if body.trim().is_empty() {
        Vec::new()
    } else {
        vec![Run {
            text: body.to_owned(),
            marks: Vec::new(),
        }]
    };
    let doc = Doc {
        v: SCHEMA_VERSION,
        page: None,
        blocks: vec![Block {
            c: runs,
            ..Block::new("b_01", "p")
        }],
        extra: Default::default(),
    };
    let mut ed = AttnDocEditor::from_doc(doc);
    ed.read_only = true;
    (ed, None, true)
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let wanted = wanted_surfaces(state);
    let selected_profile = state.facts.profiles.selected.clone();
    let connected = state.facts.connection == attn_client::Connection::Connected;

    let stale_keys: Vec<String> = state
        .window
        .garden
        .plan_editors
        .surfaces
        .keys()
        .filter(|k| !wanted.iter().any(|w| &w.editor_key == *k))
        .cloned()
        .collect();
    let mut changed = false;
    for key in stale_keys {
        detach_and_remove(state, &key);
        changed = true;
    }

    let mut to_attach = Vec::new();
    for w in wanted {
        let (seed_profile, needs_replace, next_raw_doc) = {
            let shown = super::shown_seed(
                &state.window.profile.garden,
                super::seeds(state),
                &w.seed_id,
            );
            let prof = shown
                .map(|s| s.profile_id.as_str())
                .filter(|p| !p.is_empty())
                .unwrap_or(selected_profile.as_str());
            let existing = state.window.garden.plan_editors.surfaces.get(&w.editor_key);
            let replace = existing.is_none_or(|s| {
                s.seed_id != w.seed_id || s.read_only != w.read_only || s.profile_id != prof
            });
            let next_raw = if !replace
                && let Some(surface) = existing
                && !surface.session.attached()
                && surface.editor.edit_rev == 0
                && let Some(raw) = shown
                    .and_then(|s| s.body_doc_json.as_deref())
                    .filter(|r| !r.trim().is_empty())
                && surface.seeded_doc_json.as_deref() != Some(raw)
            {
                Some(raw.to_owned())
            } else {
                None
            };
            (prof.to_owned(), replace, next_raw)
        };

        if needs_replace {
            let built = {
                let shown = super::shown_seed(
                    &state.window.profile.garden,
                    super::seeds(state),
                    &w.seed_id,
                );
                make_editor(shown, w.read_only)
            };
            detach_and_remove(state, &w.editor_key);
            let (editor, seeded_doc_json, placeholder) = built;
            let session = BlockOtSession::detached(editor.doc.clone());
            let opened = state.window.garden.plan_editors.opened + 1;
            state.window.garden.plan_editors.opened = opened;
            state.window.garden.plan_editors.surfaces.insert(
                w.editor_key.clone(),
                PlanSurface {
                    seed_id: w.seed_id.clone(),
                    profile_id: seed_profile,
                    opened,
                    read_only: w.read_only,
                    placeholder,
                    editor,
                    seeded_doc_json,
                    session,
                    attaching: None,
                    reconnect_wanted: !connected,
                    attach_failed: false,
                    save_error: None,
                    annotating: None,
                },
            );
            changed = true;
            if connected {
                to_attach.push(w.editor_key);
            }
            continue;
        }

        let Some(surface) = state
            .window
            .garden
            .plan_editors
            .surfaces
            .get_mut(&w.editor_key)
        else {
            continue;
        };

        if let Some(raw) = next_raw_doc
            && let ParseOutcome::Parsed { doc, .. } = parse_tolerant(&raw)
        {
            surface.session.set_confirmed(doc.clone());
            surface.editor.follow_doc(doc);
            surface.placeholder = false;
            surface.editor.read_only = surface.read_only;
            surface.seeded_doc_json = Some(raw);
            surface.attach_failed = false;
            changed = true;
        }

        if connected
            && !surface.session.attached()
            && surface.attaching.is_none()
            && (!surface.attach_failed || surface.reconnect_wanted)
        {
            surface.reconnect_wanted = false;
            surface.attach_failed = false;
            to_attach.push(w.editor_key);
        }
    }

    if changed {
        state.window.garden.revision += 1;
    }

    for key in to_attach {
        attach(state, &key, tx);
    }
}

pub(crate) fn detach_all(state: &mut State) {
    let keys: Vec<String> = state
        .window
        .garden
        .plan_editors
        .surfaces
        .keys()
        .cloned()
        .collect();
    for key in keys {
        detach_and_remove(state, &key);
    }
}

pub(crate) fn detach_key(state: &mut State, editor_key: &str) {
    detach_and_remove(state, editor_key);
}

fn detach_and_remove(state: &mut State, editor_key: &str) {
    if let Some(surface) = state.window.garden.plan_editors.surfaces.remove(editor_key) {
        let _ = leaving::close_once_answered(state, surface.seed_id, surface.session);
    }
}

fn attach(state: &mut State, editor_key: &str, tx: &mut Tx) {
    let (seed_id, attach_gen, since_rev, pending_op_id) = {
        let pe = &mut state.window.garden.plan_editors;
        let Some(surface) = pe.surfaces.get_mut(editor_key) else {
            return;
        };
        let stale = surface.session.mark_detached();
        let since_rev = surface.session.since_rev();
        let pending_op_id = surface.session.pending_op_id().map(str::to_owned);
        if let Some((doc_id, client_id)) = stale {
            close_remote(state, doc_id, client_id);
        }
        let pe = &mut state.window.garden.plan_editors;
        pe.attach_gen += 1;
        let gen_id = pe.attach_gen;
        let Some(surface) = pe.surfaces.get_mut(editor_key) else {
            return;
        };
        surface.attaching = Some(gen_id);
        surface.attach_failed = false;
        (surface.seed_id.clone(), gen_id, since_rev, pending_op_id)
    };

    let ek = editor_key.to_owned();
    let expected_seed = seed_id.clone();
    state.ask(
        move |request_id| DocBlockOpenMessage {
            path: format!("seed:{seed_id}"),
            seed_id: Some(seed_id),
            request_id: Some(request_id),
            since_rev,
            pending_op_id,
            ..DocBlockOpenMessage::new()
        },
        move |state, answer, _| {
            let Ok(reply) = answer.outcome() else {
                mark_attach_failed(state, &ek, attach_gen);
                return;
            };
            let Some(snap) = reply.parse::<DocBlockSnapshotMessage>() else {
                mark_attach_failed(state, &ek, attach_gen);
                return;
            };
            if !snap.success {
                mark_attach_failed(state, &ek, attach_gen);
                return;
            }
            let (Some(doc_id), Some(client_id)) = (snap.doc, snap.client) else {
                mark_attach_failed(state, &ek, attach_gen);
                return;
            };
            let still_matches = state
                .window
                .garden
                .plan_editors
                .surfaces
                .get(&ek)
                .is_some_and(|s| s.attaching == Some(attach_gen) && s.seed_id == expected_seed);
            if snap.raw_fallback == Some(true) || !still_matches {
                mark_attach_failed(state, &ek, attach_gen);
                close_remote(state, doc_id, client_id);
                return;
            }
            let parsed_doc = match snap.doc_json.as_deref() {
                Some(raw) => match parse_tolerant(raw) {
                    ParseOutcome::Parsed { doc, .. } => Some((doc, raw.to_owned())),
                    ParseOutcome::RawFallback { .. } => {
                        mark_attach_failed(state, &ek, attach_gen);
                        close_remote(state, doc_id, client_id);
                        return;
                    }
                },
                None => None,
            };
            {
                let Some(surface) = state.window.garden.plan_editors.surfaces.get_mut(&ek) else {
                    close_remote(state, doc_id, client_id);
                    return;
                };
                surface.attaching = None;
                surface.attach_failed = false;
                surface.placeholder = false;
                let (snapshot, raw) = match parsed_doc {
                    Some((doc, raw)) => (doc, Some(raw)),
                    None => (surface.session.confirmed().clone(), None),
                };
                let doc = surface.session.adopt_snapshot(
                    doc_id,
                    client_id,
                    snap.rev.unwrap_or(0),
                    snapshot,
                    snap.pending_op_applied,
                    snap.since_ops.as_deref(),
                );
                if surface.editor.doc != doc {
                    surface.editor.follow_doc(doc);
                }
                if surface.session.is_synced() {
                    surface.save_error = None;
                }
                surface.editor.read_only = surface.read_only;
                if raw.is_some() {
                    surface.seeded_doc_json = raw;
                }
            }
            state.window.garden.revision += 1;
            flush_session(state, &ek);
        },
        tx,
    );
}

fn mark_attach_failed(state: &mut State, editor_key: &str, expected: u64) {
    if let Some(surface) = state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(editor_key)
        && surface.attaching == Some(expected)
    {
        surface.attaching = None;
        surface.attach_failed = true;
    }
}

pub(crate) fn disconnected(state: &mut State) {
    for surface in state.window.garden.plan_editors.surfaces.values_mut() {
        if surface.session.attached() || surface.attaching.is_some() {
            surface.reconnect_wanted = true;
        }
        let _ = surface.session.mark_detached();
        surface.attaching = None;
        surface.attach_failed = false;
    }
}

fn flush_session(state: &mut State, editor_key: &str) {
    let Some(msg) = state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(editor_key)
        .and_then(|s| s.session.next_message())
    else {
        return;
    };
    let _ = state.daemon.send(&msg);
}

pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.request_id != attn_client::LIVE_DOC_ID {
        return false;
    }
    match reply.event.as_str() {
        "doc_block_ops" => {
            let Some(msg) = reply.parse::<DocBlockOpsMessage>() else {
                return false;
            };
            on_ops(state, msg, tx)
        }
        "doc_block_refused" => {
            let Some(msg) = reply.parse::<DocBlockRefusedMessage>() else {
                return false;
            };
            on_refused(state, msg, tx)
        }
        _ => false,
    }
}

fn attached_surface(state: &State, doc: &str, client: &str) -> Option<String> {
    state
        .window
        .garden
        .plan_editors
        .surfaces
        .iter()
        .find(|(_, s)| s.session.matches(doc, client))
        .map(|(k, _)| k.clone())
}

fn on_ops(state: &mut State, msg: DocBlockOpsMessage, tx: &mut Tx) -> bool {
    let Some(key) = attached_surface(state, &msg.doc, &msg.client) else {
        return false;
    };

    let outcome = match state.window.garden.plan_editors.surfaces.get_mut(&key) {
        Some(surface) => surface.session.on_ops(&msg),
        None => return true,
    };

    let (is_ack, apply_to_view) = match outcome {
        OnOpsOutcome::Ignore => return true,
        OnOpsOutcome::NeedsReattach => {
            attach(state, &key, tx);
            return true;
        }
        OnOpsOutcome::Acked { .. } => (true, Vec::new()),
        OnOpsOutcome::Remote { apply_to_view, .. } => (false, apply_to_view),
    };

    let mut needs_reattach = false;
    if !apply_to_view.is_empty()
        && let Some(surface) = state.window.garden.plan_editors.surfaces.get_mut(&key)
    {
        if surface.editor.apply_remote_ops(&apply_to_view).is_err() {
            needs_reattach = true;
        } else {
            state.window.garden.revision += 1;
        }
    }

    if needs_reattach {
        attach(state, &key, tx);
        return true;
    }

    if is_ack {
        if let Some(surface) = state.window.garden.plan_editors.surfaces.get_mut(&key)
            && surface.save_error.take().is_some()
        {
            state.window.garden.revision += 1;
        }
        flush_session(state, &key);
    }
    true
}

fn on_refused(state: &mut State, msg: DocBlockRefusedMessage, tx: &mut Tx) -> bool {
    let Some(key) = attached_surface(state, &msg.doc, &msg.client) else {
        return false;
    };
    let outcome = state
        .window
        .garden
        .plan_editors
        .surfaces
        .get_mut(&key)
        .and_then(|s| s.session.on_refused(&msg));
    match outcome {
        Some(RefusalOutcome::Retry) => attach(state, &key, tx),
        Some(RefusalOutcome::Halted) => {
            if let Some(surface) = state.window.garden.plan_editors.surfaces.get_mut(&key) {
                surface.save_error = Some(format!("Could not keep your edit: {}", msg.error));
            }
            state.window.garden.revision += 1;
        }
        None => {}
    }
    true
}
