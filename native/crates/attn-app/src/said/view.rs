use attn_ui::Tokens;
use attn_ui::system::{GroupHead, ListRow, Type, shimmer_words, words};
use rune::El;

use super::Search;

const NAME: &str = "Said in conversations";

fn counted(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The heading over the conversations, keyed `key`, with how the search goes at its end.
pub(crate) fn heading(key: &str, status: Option<El>, first: bool, t: &Tokens) -> El {
    let head = GroupHead::new(key, NAME).name(NAME).heading();
    let head = match status {
        Some(status) => head.aside(status.role("status")),
        None => head,
    };
    ListRow::group(format!("{key}.head"), first).child(head.build(t))
}

pub(crate) fn status(search: &Search, key: &str, t: &Tokens) -> Option<El> {
    if search.is_slow() {
        return Some(shimmer_words(
            format!("{key}.searching"),
            "Searching…".into(),
            Type::Small,
            t.text_secondary,
            t.bg_panel,
        ));
    }
    let result = search.found()?.result.as_ref().ok()?;
    (result.total_conversations > 0).then(|| {
        let said = format!(
            "{}, {}",
            counted(result.total_conversations, "conversation", "conversations"),
            counted(result.total_messages, "message", "messages")
        );
        words(said, Type::Small, t.text_tertiary).key(format!("{key}.count"))
    })
}

/// What stands under the heading when there are no conversations, or when they miss a word.
pub(crate) fn told(search: &Search, key: &str, t: &Tokens) -> Option<El> {
    match &search.found()?.result {
        Err(why) => Some(
            ListRow::wrapped_note(
                format!("{key}.failed"),
                format!("Search failed: {why}"),
                Type::Small,
                t.error,
                t,
            )
            .role("alert"),
        ),
        Ok(result) if result.total_conversations == 0 => (!search.is_slow()).then(|| {
            note(
                format!("{key}.none"),
                "Nobody said that in these conversations.",
                t,
            )
        }),
        Ok(result) => (!result.has_every_word).then(|| {
            note(
                format!("{key}.partial"),
                "No message has every word. These have the most.",
                t,
            )
        }),
    }
}

pub(crate) fn note(key: String, said: &str, t: &Tokens) -> El {
    ListRow::wrapped_note(key, said.to_owned(), Type::Small, t.text_secondary, t)
}
