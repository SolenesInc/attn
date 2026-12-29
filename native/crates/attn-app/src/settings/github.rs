use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem};
use attn_ui::system::{Part, Said, Type, words};

use crate::State;

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let github = &state.facts.github;
    let group = SettingGroup::new("settings.block.github", "Authenticated hosts");
    if let Some(reason) = github.polling_off_reason.as_deref() {
        return vec![
            group
                .row(SettingItem::block(
                    "settings.github.polling-off.row",
                    Notice::warn("settings.github.polling-off", reason.to_owned())
                        .bare()
                        .build(t),
                ))
                .build(t),
        ];
    }
    let hint = Said::parts([
        Part::Text("Add with ".into()),
        Part::Code("gh auth login --hostname <host>".into()),
        Part::Text(".".into()),
    ]);
    let group = group.description(hint);
    if github.hosts.is_empty() {
        return vec![
            group
                .row(SettingItem::empty(
                    "settings.github.none",
                    "No authenticated hosts.",
                ))
                .build(t),
        ];
    }
    vec![
        group
            .list_keyed("settings.github.hosts", "GitHub hosts")
            .rows(github.hosts.iter().map(|host| {
                SettingItem::item(format!("settings.github.host.{host}"), host.clone())
                    .title_el(words(host.clone(), Type::Mono, t.text_primary).wrap_anywhere())
            }))
            .build(t),
    ]
}
