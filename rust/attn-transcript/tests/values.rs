#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::BTreeMap;
use std::fmt::Display;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::{Fs, here};
use attn_rt::golang::{self, quote};
use attn_transcript::prompts::{self, Catalog, Files, Recipient};
use attn_transcript::sessioncost::{self, Checkpoint, Ledger, LedgerKey, Price, Settings, Usage};
use attn_transcript::transcript::{
    self, AssistantTurn, AssistantWindow, AssistantWindowLimits, Event, EventKind, EventPage,
    Follower, Format, PageOptions, SliceOptions, TokenUsage, TurnAbort,
};
use attn_transcript::{activity, classifier, hooks};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

type Answers = BTreeMap<String, String>;

struct Go {
    values: BTreeMap<String, Answers>,
    wrong: Vec<String>,
}

impl Go {
    fn read() -> Go {
        let values = include_str!("../testdata/values.json");
        let mut values: BTreeMap<_, _> = serde_json::from_str(values).unwrap();
        values.remove("homes");
        Go {
            values,
            wrong: Vec::new(),
        }
    }

    fn questions(&mut self, name: &str) -> Answers {
        let questions = self.values.remove(name);
        questions.unwrap_or_else(|| panic!("Go prints no {name}"))
    }

    fn agrees(&mut self, name: &str, answer: impl Fn(&str) -> String) {
        for (question, want) in self.questions(name) {
            self.compare(name, &question, answer(&question), want);
        }
    }

    fn compare(&mut self, name: &str, question: &str, got: String, want: String) {
        if got != want {
            let wrong = format!("{name} of {question}\nRust: {got}\nGo:   {want}");
            self.wrong.push(wrong);
        }
    }
}

fn told(answer: Result<impl Display, impl Display>) -> String {
    match answer {
        Ok(answer) => answer.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

fn two(question: &str) -> (&str, &str) {
    question.split_once('|').unwrap()
}

fn read<'a, T: Deserialize<'a>>(question: &'a str) -> T {
    serde_json::from_str(question).unwrap()
}

fn json(value: &impl Serialize) -> String {
    golang::json(value).unwrap()
}

fn sha256(text: &str) -> String {
    let sum = Sha256::digest(text);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A float as Go's encoding/json writes it.
fn dollars(value: f64) -> String {
    let value: f64 = format!("{value:.11e}").parse().unwrap();
    if value == 0.0 || (1e-6..1e21).contains(&value.abs()) {
        return value.to_string();
    }
    if value.is_infinite() {
        return "error: json: unsupported value: +Inf".into();
    }
    let text = format!("{value:e}");
    match text.contains("e-") {
        true => text,
        false => text.replace('e', "e+"),
    }
}

fn cost(value: Option<f64>) -> String {
    value.map_or("null".into(), dollars)
}

#[test]
fn the_transcripts_answer_as_go_does() {
    let mut go = Go::read();
    costs(&mut go);
    catalogs(&mut go);
    lines(&mut go);
    transcripts(&mut go);
    activities(&mut go);
    verdicts(&mut go);
    launch_hooks(&mut go);
    let left: Vec<_> = go.values.keys().collect();
    assert!(left.is_empty(), "nothing compares {left:?}");
    assert!(go.wrong.is_empty(), "{}", go.wrong.join("\n\n"));
}

fn costs(go: &mut Go) {
    go.agrees("sessioncost.usage", |question| {
        let (a, b) = two(question);
        let (a, b): (Usage, Usage) = (read(a), read(b));
        let (sum, rest) = (json(&a.add(&b)), json(&a.subtract(&b)));
        format!("{sum}{rest}{}", a.has_usage())
    });
    go.agrees("sessioncost.key", |question| {
        let key = LedgerKey::parse(question);
        let (model, purpose) = (quote(&key.model), quote(&key.purpose));
        let (long, fast) = (key.long_context, key.fast_mode);
        format!("{model} {purpose} {long} {fast} {key}")
    });
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Summed {
        ledger: Option<Ledger>,
        settings: Option<Settings>,
    }
    go.agrees("sessioncost.summary", |question| {
        let of: Summed = read(question);
        let (ledger, settings) = (
            of.ledger.unwrap_or_default(),
            of.settings.unwrap_or_default(),
        );
        let summary = sessioncost::summarize(&ledger, &settings);
        let price = match sessioncost::price(&ledger, &settings) {
            Price::NoUsage => "0 false false".into(),
            Price::Unknown => "0 false true".into(),
            Price::Known(usd) => format!("{} true true", dollars(usd)),
        };
        let mut lines = vec![format!(
            "{} {} {} {} {}; {price}",
            summary.total_tokens,
            cost(summary.cost_usd),
            summary.has_unpriced_usage,
            summary.has_usage,
            summary.valid,
        )];
        lines.extend(summary.models.iter().map(|row| {
            format!(
                "{} {} {} {} {} {}",
                quote(&row.model),
                row.purpose,
                json(&row.usage),
                row.total_tokens,
                cost(row.cost_usd),
                quote(row.unpriced_reason.unwrap_or_default()),
            )
        }));
        lines.join("\n")
    });
    go.agrees("sessioncost.request_key", |question| {
        let (model, usage) = two(question);
        LedgerKey::for_request(model, "", &read(usage)).to_string()
    });
    go.agrees("sessioncost.overrides", |question| {
        let overrides = sessioncost::parse_overrides(&read(question));
        told(overrides.map(|overrides| json(&overrides)))
    });
    go.agrees("sessioncost.billed_as", |question| {
        let (key, value) = two(question);
        told(sessioncost::validate_billed_as(key, value).map(|()| "ok"))
    });
    go.agrees("sessioncost.checkpoint", |question| {
        let state: Checkpoint = read(question);
        let totals = state.source_totals();
        let usage = state.usage();
        let restored = Checkpoint::from_source_totals(state.initialized, totals.clone());
        let ledger = json(&usage.ledger);
        [
            json(&state),
            json(&totals),
            json(&restored),
            format!(
                "{} {}{ledger}",
                usage.usage_unavailable, usage.measurement_incomplete
            ),
            state.main_loop_model(),
        ]
        .join("\n")
    });
    go.agrees("sessioncost.since", |question| {
        let (now, earlier) = two(question);
        let (now, earlier): (Ledger, Ledger) = (read(now), read(earlier));
        match now.since(&earlier) {
            Some(spent) => format!("{}{}true", spent.len(), json(&spent)),
            None => "0nullfalse".into(),
        }
    });
    go.agrees("sessioncost.refused", |question| {
        serde_json::from_str::<Checkpoint>(question)
            .is_err()
            .to_string()
    });
    go.agrees("sessioncost.ledger", |question| {
        json(&read::<Ledger>(question))
    });
    go.agrees("sessioncost.record", |question| {
        let mut ledger = Ledger::default();
        let usages = question.split('|').map(read);
        let added = usages.map(|usage| ledger.record(&LedgerKey::agent(" m "), &usage));
        let added: Vec<_> = added.map(|added| added.to_string()).collect();
        format!("[{}]{}", added.join(" "), json(&ledger))
    });
}

fn catalogs(go: &mut Go) {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase", default)]
    #[derive(Default)]
    struct Given {
        files: BTreeMap<String, String>,
        recipients: Vec<Recipient>,
        values: BTreeMap<String, String>,
    }
    go.agrees("prompts.catalog", |question| {
        let of: Given = read(question);
        let files = of.files.into_iter().map(|(name, content)| {
            let (name, content): (&str, &str) = (name.leak(), content.leak());
            (name, content.as_bytes())
        });
        let catalog = match Catalog::new(&Files::new(files.collect()), of.recipients) {
            Ok(catalog) => catalog,
            Err(err) => return format!("error: {err}"),
        };
        let values = of
            .values
            .iter()
            .map(|(name, value)| (&name[..], &value[..]));
        let rendered = catalog.render("r", "e", &values.collect::<Vec<_>>());
        told(rendered.map(|rendered| json(&rendered)))
    });
    go.agrees("prompts.placeholders", |template| {
        json(&prompts::split_placeholders(template))
    });
    go.agrees("prompts.cut", |question| {
        let (text, limit) = two(question);
        prompts::cut_at_rune(text, read(limit)).into()
    });
}

fn unmarked(text: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (at, part) in text.split("«ff»").enumerate() {
        if at > 0 {
            bytes.push(0xff);
        }
        bytes.extend(part.as_bytes());
    }
    bytes
}

fn dated(at: Option<SystemTime>) -> String {
    let since = at.map(|at| at.duration_since(UNIX_EPOCH).unwrap().as_nanos());
    since.map_or("none".into(), |nanos| nanos.to_string())
}

fn lines(go: &mut Go) {
    let aborted = |abort: Option<TurnAbort>| {
        let halted = abort.is_some();
        let abort = abort.unwrap_or_default();
        let (reason, turn) = (quote(&abort.reason), quote(&abort.turn));
        let (halt, at) = (abort.user_halt, dated(abort.at));
        format!("{reason} {turn} {halt} {at} {halted}")
    };
    go.agrees("transcript.line", |question| {
        let line = unmarked(question);
        let line = line.trim_ascii();
        let title = transcript::claude_custom_title(line);
        [
            transcript::extract_assistant_content(line),
            format!(
                "{} {}",
                quote(title.as_deref().unwrap_or_default()),
                title.is_some()
            ),
            aborted(transcript::claude_turn_aborted(line)),
            aborted(transcript::codex_turn_aborted(line)),
        ]
        .join("\n")
    });
    go.agrees("transcript.redact", transcript::redact_text);
    go.agrees("transcript.render_json", transcript::render_json);
}

fn transcripts(go: &mut Go) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("transcript.jsonl");
    let path = path.to_str().unwrap();
    go.agrees("transcript.follow", |content| {
        let told = here(|fs| follow_growing(fs, path, &unmarked(content)));
        told.replace(path, "PATH")
    });
    let kinds = [
        ("transcript.recorded", true),
        ("transcript.made", false),
        ("transcript.long", false),
    ];
    for (name, whole) in kinds {
        for (question, want) in go.questions(name) {
            let content = match name {
                "transcript.long" => long_lines(&read::<Vec<usize>>(&question)).into(),
                _ => unmarked(&question),
            };
            std::fs::write(path, content).unwrap();
            let mut want: Answers = read(&want);
            let report = here(|fs| report(fs, path));
            for (part, text) in report {
                let want = want.remove(&part).unwrap_or_default();
                if whole {
                    go.compare(name, &format!("{part} of {question}"), text, want);
                } else {
                    let hash = sha256(&text)[..16].to_string();
                    let what = format!("{part} of {question}\n{text}");
                    go.compare(name, &what, hash, want);
                }
            }
            assert!(want.is_empty(), "nothing compares {:?}", want.keys());
        }
    }
}

fn long_lines(sizes: &[usize]) -> String {
    let line = |(at, size): (usize, &usize)| {
        let role = ["user", "assistant"][at % 2];
        let text = "é-".repeat(*size);
        format!(
            "{{\"type\":\"{role}\",\"message\":{{\"role\":\"{role}\",\"content\":\"{at} {text}\"}}}}\n"
        )
    };
    sizes.iter().enumerate().map(line).collect()
}

const GROWN_BY: usize = 97;

fn follow_growing(fs: &Fs, path: &str, content: &[u8]) -> String {
    let write = |content: &[u8]| std::fs::write(path, content).unwrap();
    let mut told = Vec::new();
    for format in [Format::Claude, Format::Codex] {
        write(b"");
        let mut follower = Follower::new(fs, path, format, 0).unwrap();
        let mut read = || {
            let batch = follower.read(fs).map(|batch| {
                let events: Vec<_> = batch.events().collect();
                let mut text = vec![batch.records.len().to_string(), json(&events)];
                text.extend(batch.usage().map(|usage| usage_text(&Some(usage.clone()))));
                text.join(" ")
            });
            told.extend([self::told(batch), follower.cursor()]);
        };
        for end in 0..=content.len() / GROWN_BY {
            write(&content[..end * GROWN_BY]);
            read();
        }
        write(content);
        read();
        write(b"{}\n");
        read();
        write(&[b"a different first line\n", content, b"\nand more\n"].concat());
        read();
    }
    told.join("\n")
}

fn report(fs: &Fs, path: &str) -> Answers {
    let mut parts = Answers::from([
        ("codex version".into(), transcript::codex_version(fs, path)),
        (
            "claude version".into(),
            transcript::claude_version(fs, path),
        ),
        ("turns".into(), turns(fs, path)),
        ("slices".into(), slices(fs, path)),
    ]);
    let formats = [
        ("claude", Format::Claude),
        ("codex", Format::Codex),
        ("none", Format::None),
    ];
    for (name, format) in formats {
        let events = events(fs, path, format).into_iter();
        parts.extend(events.map(|(part, text)| (format!("{name} {part}"), text)));
    }
    parts
}

fn page_text(page: &Result<EventPage, transcript::Error>) -> String {
    match page {
        Ok(page) => json(&(
            &page.events,
            &page.next_cursor,
            page.at_end,
            &page.before_cursor,
            page.at_start,
        )),
        Err(err) => format!("error: {err} {}", err.kind()),
    }
}

fn usage_text(usage: &Option<TokenUsage>) -> String {
    let Some(usage) = usage else {
        return "none".into();
    };
    format!(
        "{} {} {} {} {} {} {} {} {} {} {}",
        usage.key,
        usage.is_final,
        quote(&usage.model),
        usage.fast_mode,
        usage.has_tokens(),
        usage.input_tokens,
        usage.output_tokens,
        usage.cache_write_5m_tokens,
        usage.cache_write_1h_tokens,
        usage.cache_write_unclassified_tokens,
        usage.cache_read_tokens,
    )
}

fn follow_text(fs: &Fs, follower: Result<Follower, transcript::Error>) -> String {
    let followed = follower.and_then(|mut follower| {
        let started = follower.cursor();
        let batch = follower.read(fs)?;
        let mut lines = vec![started, follower.cursor()];
        lines.extend(batch.records.iter().map(|record| {
            let raw = json(&String::from_utf8_lossy(&record.raw));
            let (events, usage) = (json(&record.events), usage_text(&record.usage));
            format!("{raw} {events} {usage}")
        }));
        Ok(lines.join("\n"))
    });
    told(followed)
}

fn events(fs: &Fs, path: &str, format: Format) -> Answers {
    let mut parts = Answers::new();
    parts.insert("head".into(), told(transcript::head_cursor(fs, path)));
    let zeros = "0".repeat(32);
    let mut cursors = vec![
        String::new(),
        " ".into(),
        "x".into(),
        format!("v1:{zeros}:0:0"),
        format!("v1:{}:0:0", "g".repeat(32)),
        format!("v2:{zeros}:0:0"),
        format!("v1:{zeros}:-1:0"),
    ];
    for limit in [0, 1, 3] {
        let (mut pages, mut at) = (Vec::new(), String::new());
        loop {
            let page = transcript::read_event_page(fs, path, format, &at, limit);
            pages.push(page_text(&page));
            let Ok(page) = page else {
                cursors.push(String::new());
                break;
            };
            cursors.extend(page.events.into_iter().map(|event| event.cursor));
            cursors.push(page.next_cursor.clone());
            if page.at_end {
                break;
            }
            at = page.next_cursor;
        }
        parts.insert(format!("forward {limit}"), pages.join("\n"));
        let (mut pages, mut at) = (Vec::new(), String::new());
        loop {
            let opts = PageOptions {
                cursor: &at,
                limit,
                ..PageOptions::default()
            };
            let page = transcript::read_page(fs, path, format, opts);
            pages.push(page_text(&page));
            match page {
                Ok(page) if !page.at_start => at = page.before_cursor,
                _ => break,
            }
        }
        parts.insert(format!("backward {limit}"), pages.join("\n"));
    }
    for query in ["THE", "É日", "zzz"] {
        for forward in [false, true] {
            let opts = PageOptions {
                forward,
                query,
                limit: 2,
                ..PageOptions::default()
            };
            let page = transcript::read_page(fs, path, format, opts);
            parts.insert(format!("query {query} {forward}"), page_text(&page));
        }
    }
    for cursor in cursors.clone() {
        if let Some((line, _)) = cursor.rsplit_once(':') {
            let (file, _) = line.rsplit_once(':').unwrap();
            cursors.extend([
                format!("{line}:0"),
                format!("{line}:9"),
                format!("{file}:3:0"),
                format!("{file}:99999999:0"),
            ]);
        }
    }
    cursors.sort();
    cursors.dedup();
    let mut read = Vec::new();
    for cursor in &cursors {
        for forward in [false, true] {
            let opts = PageOptions {
                forward,
                cursor,
                limit: 2,
                ..PageOptions::default()
            };
            read.push(cursor.clone());
            read.push(page_text(&transcript::read_page(fs, path, format, opts)));
        }
        let follower = Follower::after_cursor(fs, path, format, cursor);
        read.push(follow_text(fs, follower));
    }
    let hash = sha256(&read.join("\n"));
    parts.insert("cursors".into(), format!("{} {hash}", read.len()));
    let follower = Follower::new(fs, path, format, 0);
    parts.insert("follow".into(), follow_text(fs, follower));

    let window = activity::read(fs, path, format, "");
    let events = window.as_ref().map_or(&[][..], |window| &window.events);
    parts.insert("annotatable".into(), annotatable(events));
    let window = window.map(|window| {
        let (count, cursor, report) = (window.events.len(), &window.next_cursor, &window.report);
        format!("{count} {cursor} {report}\n{}", window.render())
    });
    parts.insert("window".into(), told(window));
    parts
}

fn annotatable(events: &[Event]) -> String {
    let mut window = AssistantWindow::new(AssistantWindowLimits {
        max_messages: 2,
        max_message_chars: 14,
        max_total_chars: 20,
    });
    let changed = [
        window.apply(events),
        window.apply(&[]),
        window.apply(events),
    ];
    let changed = changed.map(|changed| changed.to_string()).join(" ");
    let (messages, dropped) = window.snapshot();
    let mut told = vec![format!(
        "[{changed}] {} {} {} {}",
        dropped.dropped_oversize,
        dropped.largest_dropped,
        dropped.dropped_old,
        dropped.truncated()
    )];
    let messages = messages.iter();
    told.extend(messages.map(|message| format!("{} {}", message.key, json(&message.content))));
    told.join("\n")
}

fn turns(fs: &Fs, path: &str) -> String {
    let turn = |turn: AssistantTurn| {
        format!(
            "{} {} {} {}",
            json(&turn.content),
            dated(turn.timestamp),
            dated(turn.user_timestamp),
            quote(&turn.uuid)
        )
    };
    let mut lines = Vec::new();
    for most in [0, 5, 13, 1 << 20] {
        let last = transcript::extract_last_assistant_turn(fs, path, most);
        let answer = transcript::extract_last_assistant_turn_after_last_user(fs, path, most);
        lines.extend([told(last.map(turn)), told(answer.map(turn))]);
    }
    let start = golang::parse_rfc3339("2026-07-19T10:00:00Z").unwrap();
    let second = |n| start + Duration::from_secs(n);
    for from in 0..5 {
        for to in 0..5 {
            lines.push(told(transcript::extract_last_assistant_message_between(
                fs,
                path,
                1 << 20,
                second(from),
                second(to),
            )));
        }
    }
    lines.join("\n")
}

fn slices(fs: &Fs, path: &str) -> String {
    let small = SliceOptions {
        max_rescoping_turns: 1,
        max_agent_turns: 2,
        turn_char_cap: 9,
        summary_char_cap: 6,
    };
    let slices = [SliceOptions::default(), small].map(|opts| {
        let slice = transcript::extract_conversation_slice(fs, path, opts);
        told(slice.map(|slice| {
            let (human, agent) = (slice.human_count, slice.agent_count);
            format!("{human} {agent} {}\n{}", slice.is_empty(), slice.render())
        }))
    });
    slices.join("\n")
}

fn activities(go: &mut Go) {
    go.agrees("activity.sanitize", |raw| {
        let line = activity::sanitize(raw);
        format!(
            "{} {}",
            quote(line.as_deref().unwrap_or_default()),
            line.is_some()
        )
    });
    #[derive(Default, Deserialize)]
    #[serde(rename_all = "PascalCase", default)]
    struct Sized {
        kind: String,
        error: bool,
        size: usize,
        pages: usize,
        per_page: usize,
    }
    go.agrees("activity.window", |question| {
        let of: Sized = read(question);
        let kinds = [
            EventKind::Assistant,
            EventKind::User,
            EventKind::Thinking,
            EventKind::ToolCall,
            EventKind::ToolResult,
        ];
        let kind = kinds
            .into_iter()
            .find(|kind| kind.as_str() == of.kind)
            .unwrap();
        let mut page = 0;
        let window = activity::read_pages("start", |at, limit| {
            page += 1;
            let event = |i| Event {
                is_error: of.error,
                tool_name: "Bash".into(),
                text: format!("{at} {page}\n {i} {}", "é ".repeat(of.size)),
                kind,
                ..Event::default()
            };
            Ok::<_, String>(EventPage {
                events: (0..of.per_page).map(event).collect(),
                next_cursor: format!("{limit}-{page}"),
                at_end: page == of.pages,
                ..EventPage::default()
            })
        });
        told(window.map(|window| {
            let (count, cursor) = (window.events.len(), &window.next_cursor);
            format!(
                "{count} {cursor} {} {}",
                window.report,
                sha256(&window.render())
            )
        }))
    });
}

fn verdicts(go: &mut Go) {
    let verdict = |verdict: Option<&str>| {
        format!(
            "{} {}",
            quote(verdict.unwrap_or_default()),
            verdict.is_some()
        )
    };
    go.agrees("classifier.structured", |reply| {
        verdict(classifier::parse_verdict(reply))
    });
    go.agrees("classifier.text", |reply| {
        verdict(classifier::parse_verdict_text(reply))
    });
    go.agrees("classifier.yield_input", |question| {
        let (last, tasks) = two(question);
        let tasks: Vec<_> = tasks.split(',').map(String::from).collect();
        classifier::compose_yield_input(last, &tasks)
    });
    go.agrees("classifier.log", classifier::truncate_for_log);
    go.agrees("classifier.schema", |_| classifier::VERDICT_SCHEMA.into());
}

fn launch_hooks(go: &mut Go) {
    #[derive(Default, Deserialize)]
    #[serde(rename_all = "PascalCase", default)]
    struct Given {
        session: String,
        socket: String,
        wrapper: String,
        map: String,
        env: BTreeMap<String, String>,
        allow: Vec<String>,
    }
    go.agrees("hooks.generate", |question| {
        let of: Given = read(question);
        hooks::generate(
            &of.session,
            &of.socket,
            &of.wrapper,
            &of.map,
            &of.env,
            &of.allow,
        )
    });
    go.agrees("hooks.subagents", |map| json(&hooks::for_subagents(map)));
}
