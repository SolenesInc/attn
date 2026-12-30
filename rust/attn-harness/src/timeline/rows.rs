use serde_json::value::to_raw_value;

use super::project::{
    Hiding, MetaEntry, PlanOptions, PlannedRow, RunStart, TextsMeta, call_row, materialize_rows,
    plan_rows,
};
use super::{Options, PAGE_ROWS, Page, Row, rows};
use crate::Error;
use crate::chatlog::{Chat, Data, EntryMeta, Kind, NEWEST, Outcome, PageView, Speech};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub from: i64,
    pub to: i64,
    pub limit: i64,
    pub work: String,
    /// Asks only for the calls that wait on the person's answer.
    pub waiting: bool,
}

pub async fn read_rows(chat: &Chat, query: Query) -> Result<Page, Error> {
    if query.waiting {
        return waiting_rows(chat).await;
    }
    if query.from != 0 {
        return read_span(chat, query).await;
    }
    let limit = usize::try_from(query.limit).unwrap_or(0);
    let limit = if limit == 0 { PAGE_ROWS } else { limit };
    let to = query.to;
    let ((chunks, before), entries) = chat
        .load_selected(move |page| {
            let bots_own = page.head().desired.bot;
            let (mut over, mut hides, mut tail) = run_at_meta(page, to, bots_own);
            over |= page.is_branch();

            let mut chunks: Vec<Vec<PlannedRow>> = Vec::new();
            let mut total_rows = 0usize;
            let mut needed = Vec::new();
            let mut run: Vec<MetaEntry<'_>> = Vec::new();
            let mut project = |run: &mut Vec<MetaEntry<'_>>| -> usize {
                run.reverse();
                let options = PlanOptions {
                    over,
                    bots_own,
                    hides,
                    tail: std::mem::take(&mut tail),
                };
                let planned = plan_rows(run, &options, &mut needed);
                total_rows += planned.len();
                chunks.push(planned);
                run.clear();
                (over, hides) = (false, Hiding::Nothing);
                total_rows
            };

            let start_before = after(to);
            let mut before = 0i64;
            for (seq, id, kind, meta) in page.before(start_before) {
                if kind == Kind::End && !run.is_empty() && project(&mut run) >= limit {
                    before = seq;
                    break;
                }
                run.push(MetaEntry {
                    seq,
                    id,
                    kind,
                    meta,
                    strip_card_run: false,
                });
            }
            if before == 0 {
                project(&mut run);
            }
            ((chunks, before), needed)
        })
        .await?;

    let mut rows = Vec::new();
    for chunk in chunks.into_iter().rev() {
        rows.extend(materialize_rows(chunk, &entries));
    }
    Ok(Page { rows, before })
}

struct SpanPlan {
    over: bool,
    bots_own: bool,
    hides: Hiding,
    tail: TextsMeta,
    run_entry: i64,
    run_at: i64,
    run_speech: Speech,
    run_texts: TextsMeta,
    span_seqs: Vec<i64>,
}

async fn read_span(chat: &Chat, query: Query) -> Result<Page, Error> {
    let from = query.from;
    let to = query.to;
    let work = query.work;
    let has_work = !work.is_empty();
    let (plan, entries) = chat
        .load_selected(move |page| {
            let bots_own = page.head().desired.bot;
            let (mut over, mut hides, tail) = run_at_meta(page, to, bots_own);
            over |= page.is_branch();
            if has_work && hides == Hiding::All {
                hides = Hiding::Nothing;
            }
            let (run_entry, run_at) = match page.run_start(from) {
                Some((seq, _, _, meta)) => (seq, meta.started_at()),
                None => (0, 0),
            };
            let run_speech = page.speech_before(from);
            let run_texts = texts_before_meta(page, from, bots_own);

            let mut span_seqs: Vec<i64> = page
                .before(after(to))
                .take_while(|(seq, _, _, _)| *seq >= from)
                .map(|(seq, _, _, _)| seq)
                .collect();
            span_seqs.reverse();

            let mut needed = span_seqs.clone();
            tail.needed_seqs(&mut needed);
            run_texts.needed_seqs(&mut needed);
            let plan = SpanPlan {
                over,
                bots_own,
                hides,
                tail,
                run_entry,
                run_at,
                run_speech,
                run_texts,
                span_seqs,
            };
            (plan, needed)
        })
        .await?;

    let span_entries: Vec<_> = plan
        .span_seqs
        .into_iter()
        .filter_map(|seq| entries.get(&seq).cloned())
        .collect();
    let options = Options {
        over: plan.over,
        live: false,
        run: RunStart {
            entry: plan.run_entry,
            at: plan.run_at,
            speech: plan.run_speech,
            texts: plan.run_texts.into_texts(&entries),
        },
        bots_own: plan.bots_own,
        hides: plan.hides,
        tail: plan.tail.into_texts(&entries),
        work,
    };
    Ok(Page {
        rows: rows(&span_entries, &options),
        before: 0,
    })
}

/// What a page is read before so that it ends with the entry at that place, or with the newest for 0.
fn after(to: i64) -> i64 {
    if to <= 0 {
        NEWEST
    } else {
        to.saturating_add(1)
    }
}

fn texts_before_meta(page: &PageView<'_>, before: i64, bots_own: bool) -> TextsMeta {
    let mut texts = TextsMeta::of(bots_own);
    if !bots_own {
        return texts;
    }
    for (seq, _, kind, meta) in page.run(before) {
        if matches!(kind, Kind::Assistant | Kind::Card | Kind::User) {
            texts.hear(seq, meta, false);
        }
    }
    texts
}

/// Whether the run that holds the entry at that place has ended, what of it a person does not see, and which of its texts
/// are messages.
fn run_at_meta(page: &PageView<'_>, to: i64, bots_own: bool) -> (bool, Hiding, TextsMeta) {
    if to != 0
        && let Some((seq, _, _, meta)) = page.after(to).find(|(_, _, kind, _)| *kind == Kind::End)
        && let EntryMeta::End { outcome, .. } = meta
    {
        let hides = match *outcome == Outcome::NO_REPLY {
            true => Hiding::All,
            false => Hiding::Nothing,
        };
        let mut texts = texts_before_meta(page, seq, bots_own);
        texts.hear(seq, meta, false);
        return (true, hides, texts);
    }
    let hides = Hiding::of(&page.speech_before(NEWEST));
    (false, hides, texts_before_meta(page, NEWEST, bots_own))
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
