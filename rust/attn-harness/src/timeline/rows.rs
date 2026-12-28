use serde_json::value::to_raw_value;

use super::project::{Hiding, RunStart, call_row};
use super::source::READ_PAGE;
use super::{GoesBack, Options, PAGE_ROWS, Page, Row, rows};
use crate::Error;
use crate::chatlog::{Chat, Data, Entry, Kind, Outcome, Texts};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub from: i64,
    pub to: i64,
    pub limit: i64,
    pub work: String,
    /// Asks only for the calls that wait on the person's answer.
    pub waiting: bool,
    pub goes_back: Option<GoesBack>,
    pub branches: bool,
}

pub async fn read_rows(chat: &Chat, query: Query) -> Result<Page, Error> {
    if query.waiting {
        return waiting_rows(chat).await;
    }
    let (mut over, mut hides, mut tail) = run_at(chat, query.to).await?;
    over |= chat.set_aside();
    let bots_own = tail.bots_own;
    let (goes_back, branches) = (query.goes_back, query.branches);
    if query.from != 0 {
        let entries = span(chat, query.from, query.to).await?;
        if !query.work.is_empty() && hides == Hiding::All {
            hides = Hiding::Nothing;
        }
        let options = Options {
            over,
            live: false,
            run: run_before(chat, query.from).await?,
            bots_own,
            hides,
            tail,
            work: query.work,
            goes_back,
            branches,
        };
        return Ok(Page {
            rows: rows(&entries, &options),
            before: 0,
        });
    }
    let limit = usize::try_from(query.limit).unwrap_or(0);
    let limit = if limit == 0 { PAGE_ROWS } else { limit };
    let mut found: Vec<Row> = Vec::new();
    let mut run: Vec<Entry> = Vec::new();
    let mut project = |run: &mut Vec<Entry>, found: &mut Vec<Row>| {
        run.reverse();
        let options = Options {
            over,
            bots_own,
            hides,
            tail: std::mem::take(&mut tail),
            goes_back: goes_back.clone(),
            branches,
            ..Options::default()
        };
        found.splice(0..0, rows(run, &options));
        run.clear();
        (over, hides) = (false, Hiding::Nothing);
    };
    let mut next = after(query.to);
    loop {
        let page = chat.page(next, READ_PAGE).await?;
        let Some(oldest) = page.entries.first() else {
            break;
        };
        next = oldest.seq;
        for entry in page.entries.into_iter().rev() {
            if entry.data.kind() == Kind::End && !run.is_empty() {
                project(&mut run, &mut found);
                if found.len() >= limit {
                    return Ok(Page {
                        rows: found,
                        before: entry.seq,
                    });
                }
            }
            run.push(entry);
        }
    }
    project(&mut run, &mut found);
    Ok(Page {
        rows: found,
        before: 0,
    })
}

/// What a page is read before so that it ends with the entry at that place, or with the newest for 0.
fn after(to: i64) -> i64 {
    if to == 0 { 0 } else { to.wrapping_add(1) }
}

async fn span(chat: &Chat, from: i64, to: i64) -> Result<Vec<Entry>, Error> {
    let mut span = Vec::new();
    let mut next = after(to);
    loop {
        let page = chat.page(next, READ_PAGE).await?.entries;
        let more = page.len() as i64 == READ_PAGE && page[0].seq > from;
        next = page.first().map_or(0, |oldest| oldest.seq);
        let wanted = page.into_iter().rev();
        span.extend(wanted.take_while(|entry| entry.seq >= from));
        if !more {
            break;
        }
    }
    span.reverse();
    Ok(span)
}

pub(super) async fn run_before(chat: &Chat, before: i64) -> Result<RunStart, Error> {
    let mut run = RunStart::default();
    if let Some(entry) = chat.run_before(before).await? {
        run.learn(&entry);
    }
    run.speech = chat.speech_before(before).await?;
    run.texts = chat.texts_before(before).await?;
    Ok(run)
}

/// Whether the run that holds the entry at that place has ended, what of it a person does not see, and which of its texts
/// are messages.
async fn run_at(chat: &Chat, to: i64) -> Result<(bool, Hiding, Texts), Error> {
    if to != 0
        && let Some(entry) = chat.first(to, Kind::End).await?
        && let Data::End(end) = &*entry.data
    {
        let hides = match end.outcome == Outcome::NO_REPLY {
            true => Hiding::All,
            false => Hiding::Nothing,
        };
        return Ok((true, hides, chat.texts_until(&entry).await?));
    }
    let hides = Hiding::of(&chat.speech().await?);
    Ok((false, hides, chat.open_texts().await?))
}

async fn waiting_rows(chat: &Chat) -> Result<Page, Error> {
    let mut rows = Vec::new();
    for held in chat.held().await? {
        if !held.answer.choice.is_empty() {
            continue;
        }
        let Some(entry) = chat.entry(&held.call).await? else {
            continue;
        };
        if let Data::Call(call) = &*entry.data
            && call.waits()
        {
            rows.push(Row {
                json: to_raw_value(&call_row(&entry, call, false))?,
                id: entry.id,
            });
        }
    }
    Ok(Page { rows, before: 0 })
}
