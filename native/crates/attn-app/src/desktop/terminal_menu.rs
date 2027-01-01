use rune::{KeyPlatform, PopupItem, PopupMenu, Shortcut, Tx};

use super::terminal_reference::InTerminal;
use crate::State;
use crate::files::place::From;
use crate::references::{choices, chosen};
use crate::terminal::{MenuAt, Part};

/// Opens the menu of terminal `id`, which first offers what can be done with the reference `on`.
/// A program that reads the mouse keeps the rest of it away.
pub(super) fn open(
    state: &mut State,
    id: &str,
    at: (f32, f32),
    window: [f32; 2],
    on: Option<(InTerminal, From)>,
    tx: &mut Tx,
) {
    let menu = state.terminals.menu_at(id, at);
    let references = on.as_ref().map(|(on, _)| choices(&on.hit));
    let block = menu.as_ref().and_then(|menu| menu.block);
    let popup = match (references, menu) {
        (None, None) => return,
        (Some(references), None) => references,
        (Some(references), Some(menu)) => own_items(references.separator(), &menu),
        (None, Some(menu)) => own_items(PopupMenu::new(), &menu),
    };
    let id = id.to_owned();
    tx.popup_menu(
        popup,
        (window[0], window[1]),
        move |state: &mut State, picked, tx| {
            let Some(picked) = picked else {
                return;
            };
            match (chosen(picked), on) {
                (Some(action), Some((on, from))) => on.does(state, action, from, tx),
                _ => picks(state, &id, picked, block, tx),
            }
        },
    );
}

fn own_items(popup: PopupMenu, menu: &MenuAt) -> PopupMenu {
    let mac = attn_ui::platform() == KeyPlatform::Mac;
    let hint = |mac_chord: &str, chord: &str| {
        Shortcut::parse_on(if mac { mac_chord } else { chord }, attn_ui::platform()).ok()
    };
    let item = |id: &str, title: &str, enabled: bool, shortcut: Option<Shortcut>| {
        let item = PopupItem::new(id, title).enabled(enabled);
        match shortcut {
            Some(shortcut) => item.key_equivalent(shortcut),
            None => item,
        }
    };
    let block = menu.block.is_some();
    popup
        .item(item(
            "copy",
            "Copy",
            menu.copies,
            hint("cmd+c", "ctrl+shift+c"),
        ))
        .item(item(
            "copy-command",
            "Copy command",
            menu.command,
            hint("shift+cmd+c", "ctrl+alt+c"),
        ))
        .item(item("copy-output", "Copy output", block, None))
        .separator()
        .item(item("paste", "Paste", true, hint("cmd+v", "ctrl+shift+v")))
        .separator()
        .item(item("filter-block", "Filter block output", block, None))
        .item(item("find", "Find", true, hint("cmd+f", "ctrl+shift+f")))
        .separator()
        .item(item(
            "scroll-block-top",
            "Scroll to top of block",
            block,
            None,
        ))
        .item(item(
            "scroll-block-bottom",
            "Scroll to bottom of block",
            block,
            None,
        ))
}

fn picks(state: &mut State, id: &str, picked: &str, block: Option<u64>, tx: &mut Tx) {
    let terminals = &mut state.terminals;
    let text = match (picked, block) {
        ("copy", _) => terminals.copy_text(id),
        ("copy-command", Some(block)) => terminals.block_text(id, block, Part::Command),
        ("copy-output", Some(block)) => terminals.block_text(id, block, Part::Output),
        ("paste", _) => {
            tx.read_clipboard(crate::keys::on_paste);
            None
        }
        ("filter-block", Some(block)) => {
            terminals.open_filter(id, block, tx);
            None
        }
        ("find", _) => {
            terminals.open_find(id, tx);
            None
        }
        ("scroll-block-top", Some(block)) => {
            terminals.scroll_to_block(id, block, true);
            None
        }
        ("scroll-block-bottom", Some(block)) => {
            terminals.scroll_to_block(id, block, false);
            None
        }
        _ => None,
    };
    if let Some(text) = text {
        tx.copy(text);
    }
}
