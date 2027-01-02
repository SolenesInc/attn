use std::collections::{HashMap, HashSet};

use attn_documents::document::{choice_label, validate_number_answer};
use attn_garden::inbox::file_lines;
use attn_protocol::{
    Ask, AskAnswer, AskAnswerArtifact, AskCommand, AskCommandRun, AskPart, AskQuestion,
    AskQuestionKind, AskWhen, Attachment,
};
use attn_rt::golang::text::equal_fold;
use attn_rt::golang::{duration_string, quote};
use attn_transcript::prompts::render_text;
use attn_values::format_number;

use super::plain::plain;
use super::questions;

pub const MAX_ANSWER_BYTES: usize = 16 << 10;

/// What the user sent for an ask.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sent<'a> {
    pub answers: &'a [AskAnswer],
    pub note: &'a str,
    /// The name of the MCP client that answers in its own name, or empty for the user's own answer.
    pub client: &'a str,
    pub files: &'a [Attachment],
    /// The artifacts that the user opened before they answered.
    pub seen: &'a [AskAnswerArtifact],
}

/// The names of artifacts by their ids.
pub type ArtifactNames = HashMap<String, String>;

/// Words the user's answer for the ask's addressee.
pub fn reply(ask: &Ask, sent: Sent, names: &ArtifactNames) -> Result<String, String> {
    let answered = Answered::read(ask, sent, names)?;
    let entries: Vec<String> = answered
        .visible
        .iter()
        .zip(1..)
        .map(|(entry, index)| entry.words(index, names))
        .collect();
    within_limit(render_text(
        "ask",
        "answer",
        &[
            ("client", sent.client),
            ("subject", &quote(&ask.subject)),
            ("ask_id", &ask.id),
            ("entries", &entries.join("\n\n")),
            ("note", &answered.note),
            ("files", &answered.files),
            ("runs", &answered.runs),
            ("artifacts_seen", &answered.artifacts_seen),
        ],
    ))
}

/// Words the user's answer for the bot that asked from its own chat: one line for each question. A client's note on
/// what the bot told without a question is a line too, because the line names the client.
pub fn reply_to_bot(ask: &Ask, sent: Sent, names: &ArtifactNames) -> Result<String, String> {
    let mut answered = Answered::read(ask, sent, names)?;
    let mut lines: Vec<String> = answered
        .visible
        .iter()
        .map(|entry| entry.bot_line(sent.client))
        .collect();
    if lines.is_empty() && !sent.client.is_empty() {
        lines.push(bot_line(sent.client, &ask.subject, sent.note.trim()));
        answered.note.clear();
    }
    within_limit(render_text(
        "ask",
        "answer-bot",
        &[
            ("lines", &lines.join("\n")),
            ("note", &answered.note),
            ("files", &answered.files),
            ("runs", &answered.runs),
            ("artifacts_seen", &answered.artifacts_seen),
        ],
    ))
}

fn within_limit(text: String) -> Result<String, String> {
    if text.len() > MAX_ANSWER_BYTES {
        return Err(format!(
            "an answer holds at most {} KiB",
            MAX_ANSWER_BYTES >> 10
        ));
    }
    Ok(text)
}

/// The parts of a reply, each in the words that both kinds of reply use.
struct Answered<'a> {
    visible: Vec<Entry<'a>>,
    note: String,
    files: String,
    runs: String,
    artifacts_seen: String,
}

impl<'a> Answered<'a> {
    fn read(ask: &'a Ask, sent: Sent, names: &ArtifactNames) -> Result<Answered<'a>, String> {
        let resolved = resolve_answers(&ask.parts, sent.answers)?;
        let note = sent.note.trim();
        let has_answer = resolved.iter().any(|(_, answer)| answer.is_some());
        if !has_answer && note.is_empty() && sent.files.is_empty() {
            return Err("answer at least one question, write a note or attach a file".into());
        }
        let artifacts_seen = artifacts_seen_lines(sent.seen, names)?;
        let (visible, on_note) = entries(resolved, sent.answers, sent.files);
        Ok(Answered {
            visible,
            note: blockquote(note),
            files: file_lines(&on_note),
            runs: run_lines(ask.commands.as_deref().unwrap_or_default()),
            artifacts_seen,
        })
    }
}

/// A question that the user saw, with what they answered.
struct Entry<'a> {
    question: &'a AskQuestion,
    answer: AskAnswer,
    files: Vec<Attachment>,
}

/// Each question that the user saw, and the files that are on none.
fn entries<'a>(
    resolved: Vec<(&'a AskQuestion, Option<AskAnswer>)>,
    answers: &[AskAnswer],
    files: &[Attachment],
) -> (Vec<Entry<'a>>, Vec<Attachment>) {
    let (on_question, on_note) = files_by_question(answers, files);
    let entries = resolved.into_iter().map(|(question, answer)| Entry {
        question,
        answer: answer.unwrap_or_default(),
        files: on_question.get(&question.key).cloned().unwrap_or_default(),
    });
    (entries.collect(), on_note)
}

impl Entry<'_> {
    fn words(&self, index: usize, names: &ArtifactNames) -> String {
        let artifact = self.answer.artifact.as_ref();
        let name = artifact.map(|seen| artifact_name(seen, names));
        let version = artifact.map(|seen| seen.version.to_string());
        let (index, files) = (index.to_string(), file_lines(&self.files));
        self.render(
            "entry",
            &files,
            &[
                ("index", &index),
                ("prompt", &self.question.prompt),
                ("artifact", name.unwrap_or_default()),
                ("artifact_version", &version.unwrap_or_default()),
            ],
        )
    }

    fn render(&self, event: &str, files: &str, more: &[(&str, &str)]) -> String {
        let (question, answer) = (self.question, &self.answer);
        let text = answer.text.as_deref().unwrap_or_default();
        let (picked, text) = match question.kind {
            AskQuestionKind::Number => (text.to_string(), String::new()),
            _ => (picked_labels(question, &answer.picked), blockquote(text)),
        };
        let mut values = vec![
            ("question_files", files),
            ("picked", &picked),
            ("recommended", truth(recommended_pick(question, answer))),
            ("condition", answer.condition.as_deref().unwrap_or_default()),
            ("other", answer.other.as_deref().unwrap_or_default()),
            ("text", &text),
            ("unanswered", truth(!says_something(answer))),
        ];
        values.extend(more);
        render_text("ask", event, &values)
    }

    fn bot_line(&self, client: &str) -> String {
        let mut said = in_words(&self.answer);
        if !self.files.is_empty() {
            said.push(file_lines(&self.files).trim().into());
        }
        bot_line(client, &self.question.prompt, &said.join(", "))
    }
}

fn in_words(answer: &AskAnswer) -> Vec<String> {
    let mut said = answer.picked.clone();
    let words = [&answer.other, &answer.text, &answer.condition];
    let words = words
        .into_iter()
        .flatten()
        .filter(|words| !words.is_empty());
    said.extend(words.cloned());
    said
}

/// What was asked and answered, each as one line. The ask's subject stands for no question or for several. None for an ask
/// that has no answer in words.
pub fn question_and_answer(ask: &Ask) -> Option<(String, String)> {
    let reply = ask.reply.as_ref()?;
    let mut said: Vec<String> = reply.answers.iter().flat_map(in_words).collect();
    let note = reply.note.as_deref().unwrap_or_default().trim();
    said.extend(Some(note.into()).filter(|note: &String| !note.is_empty()));
    let mut asked = questions(&ask.parts);
    let question = match (asked.next(), asked.next()) {
        (Some(only), None) => &only.prompt,
        _ => &ask.subject,
    };
    (!said.is_empty()).then(|| (plain(question), said.join(", ")))
}

fn bot_line(client: &str, question: &str, answer: &str) -> String {
    let question = plain(question);
    let values = [
        ("client", client),
        ("question", &question),
        ("answer", answer),
    ];
    render_text("ask", "answer-bot-line", &values)
}

fn truth(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

pub fn awaits_answer(parts: &[AskPart]) -> bool {
    questions(parts).next().is_some()
}

pub fn dismissed(ask: &Ask) -> String {
    let values = [("subject", &quote(&ask.subject)[..]), ("ask_id", &ask.id)];
    render_text("ask", "dismissed", &values)
}

/// How the ask ended, in words.
pub fn outcome(ask: &Ask) -> Result<String, String> {
    let reply = ask.reply.as_ref();
    if reply.is_some_and(|reply| reply.dismissed == Some(true)) {
        return Ok(dismissed(ask));
    }
    let answer = answered(ask)?;
    let Some(by) = reply.and_then(|reply| reply.answered_by.as_deref()) else {
        return Ok(answer);
    };
    let by = match reply.and_then(|reply| reply.reason.as_deref()) {
        Some(_) => render_text("ask", "answered-by-bot", &[("bot", by)]),
        None => render_text("ask", "answered-by", &[("client", by)]),
    };
    Ok(format!("{by}\n\n{answer}"))
}

/// The questions with their answers, in markdown. Empty without a reply.
pub fn answered(ask: &Ask) -> Result<String, String> {
    let Some(reply) = &ask.reply else {
        return Ok(String::new());
    };
    let resolved = resolve_answers(&ask.parts, &reply.answers)?;
    let files = reply.attachments.as_deref().unwrap_or_default();
    let (visible, on_note) = entries(resolved, &reply.answers, files);
    let mut sections = Vec::with_capacity(visible.len() + 2);
    for (entry, index) in visible.iter().zip(1..) {
        let answer = entry.render("entry-answer", &attached_names(&entry.files), &[]);
        sections.push(format!(
            "**{index}. {}**\n\n{answer}",
            entry.question.prompt
        ));
    }
    let note = reply.note.as_deref().unwrap_or_default().trim();
    let closing = [blockquote(note), attached_names(&on_note)];
    sections.extend(closing.into_iter().filter(|section| !section.is_empty()));
    Ok(sections.join("\n\n"))
}

/// Words the user's follow-up for the ask's addressee.
pub fn follow_up(ask: &Ask, text: &str) -> Result<String, String> {
    follow_up_as(text, |text| {
        let values = [
            ("subject", &quote(&ask.subject)[..]),
            ("ask_id", &ask.id),
            ("text", &blockquote(text)),
        ];
        render_text("ask", "follow-up", &values)
    })
}

/// Words the user's follow-up for the bot that asked from its own chat.
pub fn follow_up_to_bot(subject: &str, text: &str) -> Result<String, String> {
    follow_up_as(text, |text| {
        let values = [("subject", &plain(subject)[..]), ("text", text)];
        render_text("ask", "follow-up-bot", &values)
    })
}

fn follow_up_as(text: &str, words: impl Fn(&str) -> String) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("write the follow-up".into());
    }
    let follow_up = words(text);
    if follow_up.len() > MAX_ANSWER_BYTES {
        let most = MAX_ANSWER_BYTES >> 10;
        return Err(format!("a follow-up holds at most {most} KiB"));
    }
    Ok(follow_up)
}

/// The questions that the answers so far leave in sight.
#[derive(Default)]
struct Shown {
    active: HashSet<String>,
    answers: HashMap<String, AskAnswer>,
}

impl Shown {
    fn shows(&self, question: &AskQuestion) -> bool {
        let mut conditions = question.when.iter().flatten();
        conditions.all(|condition| self.meets(condition))
    }

    fn meets(&self, condition: &AskWhen) -> bool {
        if !self.active.contains(&condition.key) {
            return false;
        }
        let Some(answer) = self.answers.get(&condition.key) else {
            return false;
        };
        if answer.picked.is_empty() && is_blank(&answer.other) {
            return false;
        }
        let mut picked = answer.picked.iter();
        let hit = picked.any(|label| equal_fold(label, &condition.value));
        match condition.op {
            attn_protocol::AskWhenOp::Eq => hit,
            attn_protocol::AskWhenOp::Neq => !hit,
            attn_protocol::AskWhenOp::Unrecognized(_) => false,
        }
    }
}

fn is_blank(text: &Option<String>) -> bool {
    text.as_deref().unwrap_or_default().trim().is_empty()
}

/// Each question that the user saw, with its answer when it has one.
fn resolve_answers<'a>(
    parts: &'a [AskPart],
    answers: &[AskAnswer],
) -> Result<Vec<(&'a AskQuestion, Option<AskAnswer>)>, String> {
    let mut given: HashMap<&str, &AskAnswer> = HashMap::new();
    for answer in answers {
        if !questions(parts).any(|question| question.key == answer.key) {
            return Err(format!("the ask has no question {}", quote(&answer.key)));
        }
        if given.insert(&answer.key, answer).is_some() {
            return Err(format!("question {} is answered twice", answer.key));
        }
    }
    let mut shown = Shown::default();
    let mut visible = Vec::new();
    for question in questions(parts) {
        let given = given.get(question.key.as_str());
        if !shown.shows(question) {
            shown.active.remove(&question.key);
            if given.is_some_and(|answer| has_content(answer)) {
                return Err(format!("question {} is not active", question.key));
            }
            continue;
        }
        shown.active.insert(question.key.clone());
        visible.push(question);
        if let Some(answer) = given {
            let answer = normalize_answer(question, answer)?;
            if says_something(&answer) {
                shown.answers.insert(question.key.clone(), answer);
            }
        }
    }
    visible.retain(|question| shown.active.contains(&question.key));
    let answered = visible.into_iter().map(|question| {
        let answer = shown.answers.get(&question.key).cloned();
        (question, answer)
    });
    Ok(answered.collect())
}

fn has_content(answer: &AskAnswer) -> bool {
    !answer.picked.is_empty()
        || !is_blank(&answer.other)
        || !is_blank(&answer.text)
        || !is_blank(&answer.condition)
        || has_files(answer)
}

fn has_files(answer: &AskAnswer) -> bool {
    answer
        .attachments
        .as_ref()
        .is_some_and(|files| !files.is_empty())
}

fn normalize_answer(question: &AskQuestion, answer: &AskAnswer) -> Result<AskAnswer, String> {
    let refused = |why: &str| Err(format!("question {} {why}", question.key));
    let mut picked = Vec::with_capacity(answer.picked.len());
    for label in &answer.picked {
        match choice_label(&question.choices, label) {
            Some(label) => picked.push(label.to_string()),
            None => return refused(&format!("has no choice {}", quote(label))),
        }
    }
    let trimmed = |text: &Option<String>| text.as_deref().unwrap_or_default().trim().to_string();
    let other = trimmed(&answer.other);
    let mut text = trimmed(&answer.text);
    let condition = trimmed(&answer.condition);
    if has_files(answer) && question.kind != AskQuestionKind::File {
        return refused("takes no files");
    }
    if !condition.is_empty() && picked.is_empty() {
        return refused("takes a condition only on a pick");
    }
    if answer
        .artifact
        .as_ref()
        .is_some_and(|seen| !names_version(seen))
    {
        return refused("names no artifact version its answer came from");
    }
    let chooses = !picked.is_empty() || !other.is_empty();
    match question.kind {
        AskQuestionKind::Text if chooses => return refused("takes a written answer"),
        AskQuestionKind::Text => {}
        AskQuestionKind::Number if chooses => return refused("takes a number"),
        AskQuestionKind::Number if text.is_empty() => {}
        AskQuestionKind::Number => match validate_number_answer(question.number.as_ref(), &text) {
            Ok(number) => text = format_number(number),
            Err(err) => return refused(&err),
        },
        AskQuestionKind::File if chooses || !text.is_empty() => return refused("takes files"),
        AskQuestionKind::File => {}
        AskQuestionKind::One if !text.is_empty() => return refused("takes a choice"),
        AskQuestionKind::One if picked.len() + usize::from(!other.is_empty()) > 1 => {
            return refused("takes one choice");
        }
        AskQuestionKind::One => {}
        AskQuestionKind::Any | AskQuestionKind::Unrecognized(_) if !text.is_empty() => {
            return refused("takes choices");
        }
        AskQuestionKind::Any | AskQuestionKind::Unrecognized(_) => {}
    }
    let optional = |text: String| (!text.is_empty()).then_some(text);
    Ok(AskAnswer {
        picked,
        other: optional(other),
        text: optional(text),
        condition: optional(condition),
        ..answer.clone()
    })
}

fn names_version(seen: &AskAnswerArtifact) -> bool {
    !seen.artifact_id.trim().is_empty() && seen.version >= 1
}

fn artifact_name<'a>(seen: &'a AskAnswerArtifact, names: &'a ArtifactNames) -> &'a str {
    match names.get(&seen.artifact_id) {
        Some(name) if !name.is_empty() => name,
        _ => &seen.artifact_id,
    }
}

fn artifacts_seen_lines(
    seen: &[AskAnswerArtifact],
    names: &ArtifactNames,
) -> Result<String, String> {
    if !seen.iter().all(names_version) {
        return Err(
            "the answer names an artifact the user opened without the version it showed".into(),
        );
    }
    let lines = seen.iter().map(|artifact| {
        let name = artifact_name(artifact, names);
        format!("- {name}: version {}", artifact.version)
    });
    Ok(lines.collect::<Vec<_>>().join("\n"))
}

fn picked_labels(question: &AskQuestion, picked: &[String]) -> String {
    if question.kind != AskQuestionKind::Any {
        return picked.join(", ");
    }
    let quoted: Vec<String> = picked.iter().map(|label| quote(label)).collect();
    quoted.join(", ")
}

fn recommended_pick(question: &AskQuestion, answer: &AskAnswer) -> bool {
    let recommended = question.recommended.as_deref().unwrap_or_default();
    !recommended.is_empty() && answer.other.is_none() && answer.picked == [recommended]
}

fn says_something(answer: &AskAnswer) -> bool {
    let holds = |text: &Option<String>| text.as_ref().is_some_and(|text| !text.is_empty());
    !answer.picked.is_empty() || holds(&answer.other) || holds(&answer.text) || has_files(answer)
}

/// The files on each question by its key, and those on none.
pub fn files_by_question(
    answers: &[AskAnswer],
    files: &[Attachment],
) -> (HashMap<String, Vec<Attachment>>, Vec<Attachment>) {
    let mut question: HashMap<&str, &str> = HashMap::new();
    for answer in answers {
        for id in answer.attachments.iter().flatten() {
            question.insert(id, &answer.key);
        }
    }
    let mut on_question: HashMap<String, Vec<Attachment>> = HashMap::new();
    let mut on_note = Vec::new();
    for file in files {
        match question.get(file.id.as_str()) {
            Some(key) => {
                let held = on_question.entry(key.to_string()).or_default();
                held.push(file.clone());
            }
            None => on_note.push(file.clone()),
        }
    }
    (on_question, on_note)
}

fn attached_names(files: &[Attachment]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
    format!("Attached: {}", names.join(", "))
}

fn run_lines(commands: &[AskCommand]) -> String {
    let mut lines = Vec::new();
    for AskCommand { index, runs, .. } in commands {
        let runs = runs.as_deref().unwrap_or_default();
        if runs.is_empty() {
            lines.push(format!("- Block {index}: not opened in attn."));
        }
        for run in runs {
            let (number, machine) = (run.run, &run.machine);
            let outcome = run_outcome(run);
            lines.push(format!(
                "- Block {index}, run {number} on {machine}: {outcome}"
            ));
        }
    }
    lines.join("\n")
}

fn run_outcome(run: &AskCommandRun) -> String {
    let why = run.why.as_deref().unwrap_or_default();
    match run.state {
        attn_protocol::AskCommandRunState::Ended => {
            let took = run_duration(run.duration_ms.unwrap_or_default());
            format!("{} after {took}.", run_status(run.exit_code))
        }
        attn_protocol::AskCommandRunState::Refused => format!("refused, so nothing ran: {why}"),
        attn_protocol::AskCommandRunState::Running => {
            "still running when they answered; attn closes its shell.".into()
        }
        attn_protocol::AskCommandRunState::NotEnded
        | attn_protocol::AskCommandRunState::Unrecognized(_) => {
            format!("attn did not see it end: {why}")
        }
    }
}

pub fn run_status(exit_code: Option<i64>) -> String {
    match exit_code {
        Some(code) => format!("exit {code}"),
        None => "no exit status".into(),
    }
}

pub fn run_duration(ms: i64) -> String {
    match u64::try_from(ms) {
        Ok(ms) if ms >= 60_000 => {
            let seconds = (ms + 500) / 1000;
            duration_string(std::time::Duration::from_secs(seconds))
        }
        _ => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

fn blockquote(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    let lines = text.split('\n').map(|line| format!("> {line}"));
    let lines: Vec<String> = lines
        .map(|line| line.trim_end_matches(' ').into())
        .collect();
    lines.join("\n")
}
