use attn_protocol::{Ask, AskPart};
use attn_rt::golang::quote;
use attn_transcript::prompts::render_text;

use super::answer::{ArtifactNames, Sent, reply_to_bot};
use super::subject;

/// Words a worker's question for its bot. The routine is the one that handed it over, or empty.
pub fn question_to_bot(ask: &Ask, worker: &str, routine: &str) -> String {
    let subject = (ask.subject != subject("", &ask.parts)).then(|| ask.subject.clone());
    let parts = ask.parts.iter().map(part_in_words);
    let question: Vec<String> = subject.into_iter().chain(parts).collect();
    render_text(
        "ask",
        "worker-question",
        &[
            ("ask_id", &ask.id),
            ("worker", worker),
            ("routine", routine),
            ("question", &question.join("\n\n")),
        ],
    )
}

fn part_in_words(part: &AskPart) -> String {
    let Some(question) = &part.question else {
        return part.markdown.as_deref().unwrap_or_default().trim().into();
    };
    let context = question.context.as_deref().unwrap_or_default().trim();
    let asked = [context, question.prompt.trim()].into_iter();
    let choices = question.choices.iter().map(|choice| {
        match choice.description.as_deref().unwrap_or_default().trim() {
            "" => format!("- {}", choice.label),
            why => format!("- {}: {why}", choice.label),
        }
    });
    let lines = asked.filter(|line| !line.is_empty()).map(String::from);
    lines.chain(choices).collect::<Vec<_>>().join("\n")
}

/// Words for a worker's bot what the user answered the worker.
pub fn users_answer_to_bot(ask: &Ask, worker: &str) -> Result<String, String> {
    let reply = ask.reply.clone().unwrap_or_default();
    let sent = Sent {
        answers: &reply.answers,
        note: reply.note.as_deref().unwrap_or_default(),
        client: reply.answered_by.as_deref().unwrap_or_default(),
        files: reply.attachments.as_deref().unwrap_or_default(),
        seen: &[],
    };
    let answer = reply_to_bot(ask, sent, &ArtifactNames::new())?;
    let values = [
        ("ask_id", &ask.id[..]),
        ("worker", worker),
        ("answer", &answer),
    ];
    Ok(render_text("ask", "worker-answer", &values))
}

/// Words a bot's answer for its worker.
pub fn answer_from_bot(ask: &Ask, bot: &str, answer: &str) -> String {
    let values = [
        ("bot", bot),
        ("subject", &quote(&ask.subject)),
        ("ask_id", &ask.id),
        ("answer", answer),
    ];
    render_text("ask", "answer-from-bot", &values)
}
