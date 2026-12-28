use attn_harness::Error;
use attn_harness::chatlog::{Chat as Log, Data, Entry, Kind, NEWEST, Outcome};
use attn_rt::golang::quote;

use super::{PAGE_SIZE, written};

/// Bounds what a harness that a chat switches to is told it missed. It keeps the first message the person sent since then,
/// or else attn's first, and the newest entries that fit, and says how many it left out. 65% of 800 real Claude Code
/// transcripts fit whole, rendered so with outputs cut at CATCH_UP_OUTPUT_CHARS (p50 39,559 characters).
const CATCH_UP_CHARS: usize = 100_000;

/// Bounds one call's output in a catch-up. 90% of 197,746 real Claude Code tool outputs fit (p90 1,943 characters, p99
/// 14,411).
const CATCH_UP_OUTPUT_CHARS: usize = 2_000;

const TOLD_KINDS: [Kind; 5] = [
    Kind::User,
    Kind::Attn,
    Kind::Assistant,
    Kind::Call,
    Kind::Card,
];

/// The messages and calls of the chat after that entry, oldest first, with no reasoning. A harness that takes attn's tools
/// is told where the whole chat is.
pub async fn catch_up(log: &Log, owed: i64, tools: bool) -> Result<String, Error> {
    render_catch_up(log, owed, CATCH_UP_CHARS, tools).await
}

/// Texts of entries, collected from the newest to the oldest.
#[derive(Default)]
struct Told {
    texts: Vec<String>,
    oldest: Option<i64>,
}

impl Told {
    fn add(&mut self, seq: i64, text: String) {
        self.texts.push(text);
        self.oldest = Some(seq);
    }

    fn oldest_first(self) -> impl Iterator<Item = String> {
        self.texts.into_iter().rev()
    }
}

async fn render_catch_up(
    log: &Log,
    owed: i64,
    budget: usize,
    tools: bool,
) -> Result<String, Error> {
    let mut first = log.first(owed, Kind::User).await?;
    if first.is_none() {
        first = log.first(owed, Kind::Attn).await?;
    }
    let first = first.map(|entry| (entry.seq, told(log, &entry.data)));
    let first_text = first.as_ref().map_or(0, |(_, text)| text.len());
    // Go lets the budget go below zero, where no other text fits either.
    let mut budget = budget.checked_sub(first_text);
    let (mut before_first, mut after_first) = (Told::default(), Told::default());
    let mut silent = false;
    let mut before = 0;
    let whole = 'pages: loop {
        let page = log.page(before, PAGE_SIZE).await?;
        for entry in page.entries.iter().rev() {
            if entry.seq <= owed {
                break 'pages true;
            }
            if first.as_ref().is_some_and(|(seq, _)| *seq == entry.seq) {
                continue;
            }
            match &*entry.data {
                Data::End(end) => silent = end.outcome == Outcome::NO_REPLY,
                Data::Assistant(_) if silent => continue,
                _ => {}
            }
            let text = told(log, &entry.data);
            if text.is_empty() {
                continue;
            }
            budget = budget.and_then(|left| left.checked_sub(text.len()));
            if budget.is_none() {
                break 'pages false;
            }
            match &first {
                Some((seq, _)) if entry.seq < *seq => before_first.add(entry.seq, text),
                _ => after_first.add(entry.seq, text),
            }
        }
        if (page.entries.len() as i64) < PAGE_SIZE {
            break true;
        }
        before = page
            .entries
            .first()
            .map_or(before, |entry: &Entry| entry.seq);
    };

    let left_out = async |after: i64, before: i64| -> Result<Option<String>, Error> {
        if whole {
            return Ok(None);
        }
        let count = log.count(after, before, &TOLD_KINDS).await?;
        Ok((count > 0).then(|| format!("[{count} entries left out here]")))
    };
    let until_after_first = after_first.oldest.unwrap_or(NEWEST);
    let mut kept = Vec::new();
    match first {
        Some((seq, text)) => {
            let until = before_first.oldest.unwrap_or(seq);
            kept.extend(left_out(owed, until).await?);
            let gap = before_first.oldest.is_none();
            kept.extend(before_first.oldest_first());
            kept.push(text);
            if gap {
                kept.extend(left_out(seq, until_after_first).await?);
            }
        }
        None => kept.extend(left_out(owed, until_after_first).await?),
    }
    kept.extend(after_first.oldest_first());
    if kept.is_empty() {
        return Ok(String::new());
    }
    let mut header = String::from(
        "This chat switched to you from another harness. These are the messages and calls since you last took part in it, oldest first, without reasoning. They are context, not a request.",
    );
    if tools {
        header += " attn's session_transcript reads the whole chat.";
    }
    Ok([header, kept.join("\n\n")].join("\n\n"))
}

fn told(log: &Log, data: &Data) -> String {
    match data {
        Data::User(user) => {
            let text = written(log, &user.text, &user.pictures);
            let said = format!("<user>\n{text}\n</user>");
            let start = user.branch.as_ref().filter(|start| !start.note.is_empty());
            match start {
                Some(start) => [told_note(&start.note, true), said].join("\n\n"),
                None => said,
            }
        }
        Data::Attn(attn) => {
            let (from, text) = (quote(&attn.from.name), &attn.text);
            format!("<attn from={from}>\n{text}\n</attn>")
        }
        Data::End(end) if end.outcome == Outcome::NO_REPLY => {
            "<assistant replied=\"nothing\"/>".into()
        }
        Data::Assistant(said) if !said.text.trim().is_empty() => {
            format!("<assistant>\n{}\n</assistant>", said.text)
        }
        Data::Call(call) => {
            let (name, status) = (quote(&call.name), quote(call.status.as_str()));
            let mut lines = vec![format!("<call name={name} status={status}>")];
            if !call.subject.is_empty() {
                lines.push(call.subject.clone());
            }
            let others = call.paths.iter().filter(|path| **path != call.subject);
            lines.extend(others.cloned());
            if !call.output.text.is_empty() {
                let output = cut_output(&call.output.text);
                lines.push(format!("<output>\n{output}\n</output>"));
            }
            lines.push("</call>".into());
            lines.join("\n")
        }
        Data::Card(card) => {
            let screen = quote(&[&card.module[..], &card.screen].join("/"));
            format!("<card screen={screen}>\n{}\n</card>", card.text)
        }
        Data::Notice(notice) => match &notice.went_back {
            Some(went) if !went.note.is_empty() => told_note(&went.note, false),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// What an agent is told where the chat went back with a note, or where a branch goes on with one.
pub(super) fn told_note(note: &str, on_branch: bool) -> String {
    let why = match on_branch {
        true => "The user left other turns of this chat to go on from here, so those turns",
        false => {
            "The user went back to an earlier message in this chat, so the turns that followed it"
        }
    };
    format!(
        "{why} are not in your context. This is a summary of them. It is context, not a request.\n\n<summary>\n{note}\n</summary>"
    )
}

pub(super) fn cut_output(text: &str) -> String {
    if text.len() <= CATCH_UP_OUTPUT_CHARS {
        return text.into();
    }
    let kept = &text[..text.floor_char_boundary(CATCH_UP_OUTPUT_CHARS)];
    let cut = text.len() - kept.len();
    format!("{kept}\n[{cut} more characters cut]")
}
